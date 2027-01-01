// Linux and Node 24, with a release fleet-bench server. Emit one JSON line per wave.
import assert from "node:assert/strict";
import { hash, randomBytes } from "node:crypto";
import { mkdtempSync, rmSync, readFileSync, statSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { fleet } from "../examples/fleet.mjs";
import { server, sample } from "./world.mjs";
import { routes, prepare, verify, verifyHoldings } from "./soak-plans.mjs";
import { bandwidth } from "./bandwidth.mjs";
import { countSlowReplies } from "./soak-latency.mjs";
import { finishCheckpoint } from "./soak-checkpoint.mjs";
import { tlsMeter } from "./tls-meter.mjs";
const meter = bandwidth();
const requestIds = process.env.REQUEST_IDS ?? "shared";
assert.ok(["shared", "unique", "ordered"].includes(requestIds));
const crash = process.argv.includes("--crash");
const timing = process.env.AGENTIC_BENCH_TIMING === "1" ? new Map() : null;
let relay;
let accounted = 0;

const pilots = Number(process.argv[2] ?? 500),
  orgs = pilots / 100;
const waves = Number(process.env.WAVES ?? 2),
  hours = Number(process.env.HOURS ?? 0);
const spread = Number(process.env.SPREAD_MS ?? 0);
let rate = Number(process.env.AGENTIC_BENCH_RATE ?? 1);
const stations = Number(process.env.STORED_AT ?? 0);
assert.ok(Number.isInteger(stations) && stations >= 0 && stations < orgs);
const historyWaves = Number(process.env.HISTORY_WAVES ?? 0);
assert.ok(Number.isInteger(historyWaves) && historyWaves >= 0);
if (historyWaves) assert.ok(!hours && !crash && rate === 1 && historyWaves + waves <= 1500);
assert.ok([500, 5000, 9000, 10000].includes(pilots));
assert.ok(Number.isInteger(spread) && spread >= 0 && spread <= 1000);
assert.ok(Number.isInteger(rate) && rate >= 1 && rate <= 100);
assert.ok(Number.isInteger(waves) && waves >= 1 && waves <= 1500);
assert.ok(hours >= 0 && hours <= 24);
if (hours) assert.ok(rate === 1 && process.env.WAVES === undefined);
if (crash) assert.ok(waves === 1 && !hours && rate === 1);
const reserve = hours ? Math.ceil(hours * 60) + 1 : historyWaves + waves;
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const env = {
  AGENTIC_FIXTURE: JSON.stringify(keys),
  AGENTIC_BENCH_RATE: String(rate),
};
const dir = mkdtempSync("target/soak-"),
  path = dir + "/world.sqlite";
let host = server(path, env),
  clients = [],
  plans,
  inbound = 0,
  outbound = 0,
  current;
const spent = new Float64Array(pilots);
const queued = new Uint16Array(pilots);
const counters = {};
const peak = { pilots: 0, actions: 0 };
const clock = () => performance.now();
function measure() {
  const stat = sample(host);
  const io = readFileSync("/proc/" + host.pid + "/io", "utf8");
  return {
    ...stat,
    controller: process.cpuUsage(),
    inbound,
    outbound,
    rssMiB:
      Number(
        readFileSync("/proc/" + host.pid + "/status", "utf8").match(
          /VmRSS:\s+(\d+)/,
        )[1],
      ) / 1024,
    writes: Number(io.match(/^write_bytes: (\d+)/m)[1]),
    // Includes non-file writes. Useful for comparing write calls on tmpfs
    // where Linux reports no physical writes. Never substitute for write_bytes.
    writeChars: Number(io.match(/^wchar: (\d+)/m)[1]),
    size: ["", "-wal"].reduce(
      (s, x) => s + (statSync(path + x, { throwIfNoEntry: false })?.size ?? 0),
      0,
    ),
  };
}
function connect(url, i) {
  return fleet(url, keys[i], {
    open() {
      const socket = new WebSocket(url);
      const send = socket.send.bind(socket);
      socket.send = (data) => {
        const request = timing?.get(i);
        if (request) request.sent = clock();
        inbound += data.byteLength;
        send(data);
      };
      return socket;
    },
    onWire(data) {
      const request = timing?.get(i);
      if (request) request.received = clock();
      meter.packet(data);
      outbound += data.byteLength;
    },
    onFrame(frame) {
      meter.frame(frame);
      // Report callback failures through the wave so finally can stop its server.
      try {
        if (!crash) observe(i, frame);
      } catch (error) {
        current.done.reject(error);
      }
    },
  });
}
function observe(i, frame) {
  if (!frame.key?.startsWith("pilot/")) return;
  const { state, receipt: r } = frame.value;
  assert.equal(state.org, i);
  const id = Number(frame.key.slice(6));
  const w = current;
  assert.equal(Math.floor(id / 100), i);
  w.pending += state.pending - queued[id];
  queued[id] = state.pending;
  if (!r) {
    assert.equal(state.pending, plans[id].actions.length);
    w.admitted++;
    peak.actions = Math.max(peak.actions, w.pending);
    peak.pilots = Math.max(peak.pilots, w.admitted - w.finished);
    return;
  }
  assert.equal(r.pilot, id);
  if (r.outcome.Ok !== null) assert.fail(JSON.stringify(r));
  const { actions, role } = plans[id];
  let name;
  if (r.weapon) {
    assert.equal(role, "patrol");
    assert.ok(r.weapon.damage > 0 && !w.shots.has(id));
    w.shots.add(id);
    name = "weapon";
  } else {
    const index = w.steps[id];
    assert.equal(r.action_id, (w.wave - 1) * actions.length + index);
    assert.deepEqual(r.action, actions[index]);
    const a = r.action.Frontier ?? r.action;
    name = typeof a === "string" ? a : Object.keys(a)[0];
    if (r.refuel) {
      assert.equal(r.refuel.credits, r.refuel.units);
      spent[id] += r.refuel.credits;
    }
    if (!r.continuing) {
      w.steps[id]++;
      if (w.steps[id] === actions.length) {
        assert.equal(state.pending, 0);
        if (++w.finished === pilots) w.done.resolve();
      }
    }
  }
  (w.activity[name] ??= []).push(clock() - r.at_ms / rate);
}
async function open() {
  let url = await host.ready;
  if (process.env.SOAK_TLS_KEY) {
    relay = await tlsMeter(url, orgs);
    url = relay.url;
  }
  clients = keys.slice(0, orgs).map((_, i) => connect(url, i));
  await Promise.all(clients.map((c) => c.ready));
}
async function close(signal) {
  for (const c of clients) c.close();
  clients = [];
  const closing = relay?.close();
  relay = undefined;
  await host.stop(signal);
  host = undefined;
  await closing;
}
function percentiles(values) {
  values.sort((a, b) => a - b);
  return [0.5, 0.95, 0.99, 1].map(
    (p) => +values[Math.ceil(values.length * p) - 1].toFixed(2),
  );
}
const issued = [];
async function runWave(wave) {
  const w = (current = {
    wave,
    shots: new Set(),
    activity: {},
    pending: 0,
    admitted: 0,
    steps: new Uint16Array(pilots),
    finished: 0,
    done: Promise.withResolvers(),
  });
  // Preserve the creation prefix for retries, including after restart.
  const created = Date.now();
  issued.push(created);
  const stamp = created.toString(16).padStart(12, "0");
  const ids = requestIds === "shared" ? null : Array.from({ length: pilots }, (_, i) => {
    const random = hash("sha256", wave + "/" + i).slice(0, 32);
    return stamp + (requestIds === "unique" ? ":" : "") + random;
  });
  const before = measure(),
    receipt = [],
    stages = [];
  const between = meter.take(before.outbound - accounted);
  let lower = -Infinity,
    upper = Infinity;
  const retry = [];
  const timed = [];
  const admissionStart = process.cpuUsage();
  const sent = clients.map(async (c, org) => {
    if (spread && wave > historyWaves)
      await sleep(
        Math.max(0, before.t * 1000 + (spread * org) / orgs - clock()),
      );
    const batches = Array.from({ length: 100 }, (_, j) => {
      const pilot = 100 * org + j;
      return {
        pilot,
        actions: plans[pilot].actions,
        request_id: ids?.[pilot] ?? stamp + ":wave-" + wave,
      };
    });
    const request = timing && {};
    timing?.set(org, request);
    const t = clock();
    const replies = await c.queueMany(batches);
    const end = clock();
    if (request) {
      timing.delete(org);
      assert.ok(request.sent >= t && request.received >= request.sent && end >= request.received);
      timed.push([100 * org, replies[0].accepted.at_ms, end - t, request.sent - t, end - request.received]);
    }
    receipt.push(end - t);
    const at = replies[0].accepted.at_ms / rate;
    stages.push({ before: at - t, after: end - at, at, sent: t });
    if (crash) retry[org] = { batches, replies };
    assert.equal(replies.length, 100);
    for (const [j, { accepted: r }] of replies.entries()) {
      assert.equal(r.pilot, batches[j].pilot);
      assert.equal(r.request_id, batches[j].request_id);
      lower = Math.max(lower, t - r.at_ms / rate);
      upper = Math.min(upper, end - r.at_ms / rate);
    }
  });
  let admissionCpu;
  const measured = Promise.all(sent).then(() => {
    const { user, system } = process.cpuUsage(admissionStart);
    admissionCpu = (user + system) / 1e6;
  });
  let timer;
  try {
    await Promise.race([
      crash ? measured : Promise.all([measured, w.done.promise]),
      new Promise((_, reject) => {
        timer = setTimeout(
          () => reject(Error("incomplete wave " + wave + " at " + w.finished)),
          180000,
        );
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
  const end = measure(),
    wall = end.t - before.t;
  if (timing) console.error("CLIENT " + JSON.stringify([wave, timed]));
  if (crash) {
    // Kill immediately after all receipts. Indexing may still be in progress.
    await close("SIGKILL");
    const db = new DatabaseSync(path, { readOnly: true });
    const pending = db.prepare("SELECT count(*) n FROM admission_log").get().n;
    db.close();
    host = server(path, env);
    await open();
    await Promise.all(clients.map(async (client, org) => {
      const { batches, replies } = retry[org];
      assert.deepEqual(await client.queueMany(batches), replies);
      for (const [i, { accepted }] of replies.entries()) {
        assert.deepEqual(accepted.actions, batches[i].actions);
        assert.equal(client.pilot(batches[i].pilot).queue_end, batches[i].actions.length);
      }
    }));
    const audit = new DatabaseSync(path, { readOnly: true });
    assert.equal(audit.prepare("SELECT count(*) n FROM receipts").get().n, pilots);
    assert.equal(audit.prepare("SELECT count(*) n FROM admission_log").get().n, 0);
    audit.close();
    // Separate slow client dispatch from a wave split across writer turns.
    // Equal timestamps can coincide, so this is a lower bound on groups.
    const sentAt = stages.map(s => s.sent);
    const acceptedAt = stages.map(s => s.at);
    console.log(JSON.stringify({
      slowReplies: countSlowReplies(receipt),
      receiptMs: percentiles(receipt), pending, retried: pilots,
      dispatchMs: Math.max(...sentAt) - Math.min(...sentAt),
      writerSpanMs: Math.max(...acceptedAt) - Math.min(...acceptedAt),
      writerTimestamps: new Set(acceptedAt).size,
      wall, admissionCpu, cpu: end.user + end.sys - before.user - before.sys,
      peakMiB: end.peakMiB, written: end.writes - before.writes,
      writeChars: end.writeChars - before.writeChars, growth: end.size - before.size,
      inbound: end.inbound - before.inbound, outbound: end.outbound - before.outbound,
    }));
    return;
  }
  const traffic = meter.take(end.outbound - before.outbound);
  accounted = end.outbound;
  assert.ok(lower <= upper + 1 / rate);
  assert.equal(w.pending, 0);
  assert.equal(w.admitted, pilots);
  assert.equal(w.shots.size, plans.filter((p) => p.role === "patrol").length);
  await verify(clients, plans, reserve, wave, spent);
  verifyHoldings(clients, plans, stations);
  const db = new DatabaseSync(path, { readOnly: true });
  const backlog = db.prepare("SELECT count(*) n FROM queue_batches").get().n;
  // Take one sample after settlement, outside the latency measurement.
  // A full-run report still verifies every surviving cohort after restart.
  const retainedReceipts = hours
    ? db.prepare("SELECT count(*) n FROM receipts").get().n : undefined;
  db.close();
  assert.equal(backlog, 0);
  if (wave <= historyWaves) {
    if (wave % 10 === 0 || wave === historyWaves)
      console.error("Verified history wave", wave, "of", historyWaves);
    return;
  }
  const activity = {};
  for (const [k, v] of Object.entries(w.activity)) {
    counters[k] = (counters[k] ?? 0) + v.length;
    activity[k] = {
      count: v.length,
      perSecond: +(v.length / wall).toFixed(2),
      dueToSdkUpperMs: percentiles(v.map((t) => t - lower + 1 / rate)),
    };
  }
  console.log(
    JSON.stringify({
      wave: wave - historyWaves,
      wall,
      cpu: end.user + end.sys - before.user - before.sys,
      peakMiB: end.peakMiB,
      rssMiB: end.rssMiB,
      peak,
      admissionCpu,
      written: end.writes - before.writes,
      writeChars: end.writeChars - before.writeChars,
      growth: end.size - before.size,
      size: end.size,
      inbound: end.inbound - before.inbound,
      outbound: end.outbound - before.outbound,
      traffic,
      between,
      backlog,
      retainedReceipts,
      slowReplies: countSlowReplies(receipt),
      receiptMs: percentiles(receipt),
      // Bound each leg with the same inter-clock interval as action delivery.
      // Before includes transport and batching. After includes catch-up, the
      // durable write and the SDK return path. These percentiles do not add.
      toWriterUpperMs: percentiles(stages.map(s => s.before + upper + 1 / rate)),
      fromWriterUpperMs: percentiles(stages.map(s => s.after - lower + 1 / rate)),
      clockUncertaintyMs: upper - lower + 1 / rate,
      activity,
    }),
  );
}
benchmark: try {
  const scout = fleet(await host.ready, keys[0]);
  try {
    await scout.ready;
    plans = routes(scout.galaxy, orgs);
  } finally {
    scout.close();
  }
  await close();
  prepare(path, plans, reserve, stations);
  if (historyWaves) {
    // Use the normal server to build and verify history. A clean restart
    // keeps accelerated time, traffic and CPU out of the timed interval.
    rate = 50;
    host = server(path, { ...env, AGENTIC_BENCH_RATE: String(rate) });
    await open();
    accounted = outbound;
    meter.take(outbound);
    for (let wave = 1; wave <= historyWaves; wave++) await runWave(wave);
    await close();
    meter.take(outbound - accounted);
    rate = 1;
    inbound = outbound = accounted = peak.pilots = peak.actions = 0;
  }
  const opening = clock();
  host = server(path, env);
  await open();
  const connected = relay?.sample();
  const start = measure();
  console.log(
    JSON.stringify({
      pilots,
      orgs,
      subscribers: clients.length,
      ...(relay && { tlsRelay: process.env.SOAK_TLS_WORKER === "1" ? "worker" : "inline" }),
      spread,
      rate,
      reserve,
      historyWaves,
      requestIds,
      hours,
      storedAt: stations,
      openMs: clock() - opening,
      syncBytes: start.outbound,
      traffic: meter.take(start.outbound),
      initialBytes: start.size,
      roles: plans.reduce((counts, { role }) => {
        counts[role] = (counts[role] ?? 0) + 1;
        return counts;
      }, {}),
    }),
  );
  accounted = start.outbound;
  if (crash) { await runWave(1); break benchmark; }
  let wave = historyWaves;
  do {
    assert.ok(wave < reserve, "opening reserve exhausted");
    await runWave(++wave);
  } while (hours ? clock() / 1000 - start.t < hours * 3600 : wave < reserve);
  const end = measure();
  const tail = meter.take(end.outbound - accounted);
  const network = relay?.sample();
  if (network) {
    network.initialBytes = connected.bytes;
    network.bytes -= connected.bytes;
    network.segments -= connected.segments;
    network.payload = end.outbound - start.outbound;
    network.tlsAndFraming = network.bytes - network.payload;
    network.projectedTcpPayloadGB = network.bytes * 2592000 / (end.t - start.t) / 1e9;
  }
  await close();
  host = server(path, env);
  await open();
  await verify(clients, plans, reserve, wave, spent);
  verifyHoldings(clients, plans, stations);
  const db = new DatabaseSync(path, { readOnly: true });
  // Check every unexpired cohort and bound cleanup lag independently of replay.
  const retained = new Map(db.prepare(
    // The baseline binary stores named keys as text. Both carry the same timestamp.
    "SELECT CASE typeof(request_id) WHEN 'text' THEN substr(request_id,1,12) " +
    "ELSE hex(substr(request_id,1,6)) END stamp, count(*) n FROM receipts GROUP BY stamp",
  ).all().map(({stamp,n}) => [parseInt(stamp,16), n]));
  const receipts = [...retained.values()].reduce((sum,n) => sum+n, 0);
  const cutoff = Date.now() - 900000;
  assert.equal(issued.length, wave);
  for (const t of issued) {
    const count = retained.get(t) ?? 0;
    if (t > cutoff) assert.equal(count, pilots);
    if (t < cutoff - 60000) assert.equal(count, 0, "receipt cleanup lagged over one minute");
    assert.ok(count <= pilots);
    retained.delete(t);
  }
  assert.equal(retained.size, 0);
  const pages = Object.fromEntries(
    db
      .prepare("SELECT name,sum(pgsize) bytes FROM dbstat GROUP BY name")
      .all()
      .map(({ name, bytes }) => [name, bytes]),
  );
  const pilotLayout = db.prepare(
    "SELECT count(*) AS rows, sum(span) AS pilots, max(span) AS maxSpan, " +
    "sum(length(CAST(data AS BLOB))) AS payloadBytes FROM pilots",
  ).get();
  pilotLayout.pageBytes = db.prepare("PRAGMA page_size").get().page_size;
  assert.equal(pilotLayout.pilots, pilots);
  assert.ok(pilotLayout.payloadBytes > 0 && pilotLayout.payloadBytes <= pages.pilots);
  const { cursor } = db.prepare("SELECT cursor FROM clock").get();
  const history = Math.min(100000, cursor);
  const { stored, firstSpan } = db.prepare(
    "SELECT sum(span) stored, (SELECT span FROM events ORDER BY id LIMIT 1) firstSpan FROM events",
  ).get();
  // Only the oldest block can straddle the exact visible cutoff.
  assert.ok(history > 0 && stored >= history && stored - history < firstSpan);
  assert.ok(pages.receipts > 0 && pages.events > 0);
  db.close();
  assert.ok(receipts > 0 && receipts <= pilots * wave);
  const audit = measure();
  await close();
  const finalCheckpoint = finishCheckpoint(path);
  const elapsed = end.t - start.t;
  const perSecond = Object.fromEntries(
    Object.entries(counters).map(([k, n]) => [k, n / elapsed]),
  );
  console.log(
    JSON.stringify({
      verifiedAfterRestart: true,
      restartWrites: { written: audit.writes, writeChars: audit.writeChars },
      finalCheckpoint,
      network,
      tail,
      history,
      pages,
      pilotLayout,
      counters,
      perSecond,
      receipts,
      expiredReceipts: pilots * wave - receipts,
      waves: wave - historyWaves,
      elapsed: end.t - start.t,
      cpu: end.user + end.sys - start.user - start.sys,
      peakMiB: end.peakMiB,
      rssMiB: end.rssMiB,
      peak,
      controllerCpu: (end.controller.user + end.controller.system - start.controller.user - start.controller.system) / 1e6,
      written: end.writes - start.writes,
      writeChars: end.writeChars - start.writeChars,
      growth: end.size - start.size,
      inbound: end.inbound - start.inbound,
      outbound: end.outbound - start.outbound,
    }),
  );
} finally {
  if (host) await close();
  rmSync(dir, { recursive: true, force: true });
}
