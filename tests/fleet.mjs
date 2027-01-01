import { testKey } from "./intent.mjs";
import { packets } from "./history.mjs";
import { encode, decode } from "../examples/wire.mjs";
// Linux, Node 24. cargo build --release --features fleet-bench
import { server, seed, sample } from "./world.mjs";
import { fleet } from "../examples/fleet.mjs";
import { trip as baseTrip } from "../examples/client.mjs";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, rmSync, readFileSync, statSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import assert from "node:assert/strict";
import { setTimeout as sleep } from "node:timers/promises";

// Admission only. Keep all requests the same size and vary one nested action.
const planMode = process.env.RECEIPT_PLANS;
if (planMode) {
  assert.ok(["shared","distinct"].includes(planMode));
  assert.ok(process.argv.includes("--admission-only"));
  assert.equal(Number(process.env.SPREAD_MS ?? 0),0);
}
// Force distinct pilot states and a nonempty durable request history.
// Time a second append before the first one-second action becomes due.
const occupied = process.argv.includes("--occupied");
if (occupied) {
  assert.ok(process.argv.includes("--admission-only"));
  assert.equal(Number(process.env.SPREAD_MS ?? 0),0);
}
const storage = process.argv.includes("--storage");
const refuel = process.argv.includes("--refuel");
const route = storage
  ? [
      ...baseTrip.slice(0, -1),
      {
        Deposit: { storage: "org", items: [{ item: "ore", quantity: "all" }] },
      },
      { Withdraw: { storage: "org", items: [{ item: "ore", quantity: 10 }] } },
      "Sell",
    ]
  : baseTrip;
const trip = refuel ? [...route, "Undock", {Fly:"FuelDepot"}, "Dock", "Refuel"] : route;
const controls = process.argv.includes("--controls");
let edited = 0, queued = 0;
const cycles = trip.flatMap((a) => (a === "Gather" ? [a, a] : [a]));
const expected = 10000 * cycles.length;
const steps = new Uint8Array(10000);
const spread = Number(process.env.SPREAD_MS ?? 0);
assert.ok(Number.isFinite(spread) && spread >= 0);
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const dir = mkdtempSync("target/fleet-"),
  path = dir + "/world.sqlite";
let running = server(path),
  control,
  sent = 0,
  bytes = 0,
  results = 0;
const clients = [],
  sockets = [],
  frames = keys.map(() => []),
  totals = {};
const done = Promise.withResolvers();
const now = () => performance.now();
const measure = () => ({
  ...sample(running),
  writes: Number(
    readFileSync("/proc/" + running.pid + "/io", "utf8").match(
      /^write_bytes: (\d+)/m,
    )[1],
  ),
  size: ["", "-wal"].reduce(
    (sum, s) =>
      sum + (statSync(path + s, { throwIfNoEntry: false })?.size ?? 0),
    0,
  ),
  bytes,
});
function report(name, a, b) {
  console.log(name, {
    wall: b.t - a.t,
    cpu: b.user - a.user + b.sys - a.sys,
    peakMiB: b.peakMiB,
    written: b.writes - a.writes,
    dbGrowth: b.size - a.size,
    payloadBytes: b.bytes - a.bytes,
  });
}
function percentiles(a) {
  a.sort((x, y) => x - y);
  return [50, 95, 99, 100].map((p) => a[Math.ceil((p * a.length) / 100) - 1]);
}
async function until(ok) {
  const end = now() + 5000;
  while (!ok()) {
    assert.ok(now() < end, "timed out waiting for feed");
    await sleep(1);
  }
}
const timeout = setTimeout(() => {
  console.error("timeout", results);
  running.stop();
  process.exit(1);
}, 90000);
benchmark: try {
  await running.ready;
  await running.stop();
  seed(path, 10000);
  if (occupied) {
    const db = new DatabaseSync(path);
    db.exec("UPDATE pilots SET data=json_set(data,'$.credits',id)");
    db.close();
  }
  running = server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
  const url = await running.ready;
  control = new WebSocket(url);
  await once(control, "open");
  control.send(encode({ token: keys[100] }));
  await once(control, "message");
  const publish = (key, value, org) =>
    control.send(encode({ key, value, org }));
  const bad = fleet(url, "wrong");
  await assert.rejects(bad.ready, /unauthorized/);
  assert.deepEqual(bad.syncStatus(),{mode:"shared",state:"closed",org_id:null,cursor:null});
  const before = measure();
  for (let i = 0; i < 100; i++) {
    clients.push(
      fleet(url, keys[i], {
        open() {
          const ws = (sockets[i] = new WebSocket(url));
          const send = ws.send.bind(ws);
          ws.send = (data) => {
            sent++;
            send(data);
          };
          return ws;
        },
        onWire(data) { bytes += Buffer.byteLength(data); },
        onFrame(m) {
          const at = now();
          if (m.key?.startsWith("pilot/")) {
            if (m.value.edit) {
              assert.equal(Math.floor(m.value.state.org), i);
              edited++;
              return;
            }
            const r = m.value.receipt;
            if (!r) {
              assert.equal(m.value.state.org, i);
              if (occupied) {
                assert.equal(m.value.state.credits,Number(m.key.slice(6)));
                assert.ok([trip.length,2*trip.length].includes(m.value.state.pending));
              } else assert.equal(m.value.state.pending, trip.length);
              queued++;
              return;
            }
            assert.equal(Math.floor(r.pilot / 100), i);
            assert.deepEqual(r.outcome, { Ok: null });
            assert.deepEqual(r.action, cycles[steps[r.pilot]++]);
            if (r.action === "Gather") {
              assert.equal(r.action_id, 2);
              assert.deepEqual(r.moved, { ore: 5 });
              assert.equal(!!r.continuing, steps[r.pilot] === 3);
            }
            const action = JSON.stringify(r.action);
            totals[action] = (totals[action] ?? 0) + 1;
            if (r.action === "Refuel")
              assert.deepEqual(r.refuel, { units: 50, credits: 50 });
            if (refuel && r.action === "Sell")
              assert.deepEqual(clients[i].refuelQuote(m.value.state), {
                units: 40,
                credits: 40,
              });
            if (r.action.Deposit || r.action.Withdraw) {
              assert.deepEqual(r.moved, { ore: 10 });
              assert.equal(m.value.inventory.key, "storage/Port/org/" + i);
            }
            if (++results === expected) done.resolve();
          } else if (m.key === "intel/0") {
            // Paced undocks can publish local sensor changes during the book test.
            assert.equal(m.feed, "org");
          } else if (m.feed) frames[i].push({ ...m, at });
        },
      }),
    );
  }
  await Promise.all(clients.map((c) => c.ready));
  for (const c of clients)
    assert.deepEqual(c.travel("kestrel"), { flight_ms: 5000, fuel_cost: 20, jump_fuel: 100 });
  assert.equal(sent, 100);
  for (const f of frames.slice(0, 100)) {
    assert.equal(f.length, 2);
    f.length = 0;
  }
  await assert.rejects(
    clients[0].queueMany([{ pilot: 100, request_id: testKey("bad"), actions: trip }]),
    /invalid fleet/,
  );
  report("connect + isolation", before, measure());
  if (occupied) {
    await Promise.all(clients.map(async (c,i) => {
      const warm = Array.from({length:100}, (_,j) => ({
        pilot:i*100+j, request_id:testKey("warmup"), actions:trip
      }));
      const replies = await c.queueMany(warm);
      assert.ok(replies.every(r=>r.accepted));
    }));
    await until(()=>queued===10000);
  }
  const prepared = planMode && Array.from({length:10000},(_,pilot)=>({
    pilot, request_id:testKey(pilot.toString(16).padStart(32,"0")),
    actions:[...trip.slice(0,-1),{Frontier:{Cancel:20000+(planMode==="distinct"?pilot:0)}}],
  }));
  const start = measure();
  const admission = await Promise.all(
    clients.map(async (c, i) => {
      if (spread)
        await sleep(Math.max(0, start.t * 1000 + (spread * i) / 100 - now()));
      const batches = prepared ? prepared.slice(i*100,i*100+100) : Array.from({ length: 100 }, (_, j) => ({
        pilot: i * 100 + j,
        request_id: testKey("trip"),
        actions: trip,
      }));
      const t = now();
      const replies = await c.queueMany(batches);
      const elapsed = now() - t;
      assert.equal(replies.filter((r) => r.accepted).length, 100);
      return elapsed;
    }),
  );
  console.log(
    { spread },
    "admission ms p50/95/99/max",
    JSON.stringify(percentiles(admission)),
  );
  report("admission", start, measure());
  if (process.argv.includes("--admission-only")) {
    const expectedRows = occupied ? 20000 : 10000;
    await until(()=>queued===expectedRows);
    if (occupied) assert.equal(results,0,"an action ran during admission");
    const db = new DatabaseSync(path, { readOnly: true });
    assert.equal(db.prepare("SELECT count(*) n FROM receipts").get().n, expectedRows);
    assert.equal(
      db.prepare("SELECT count(*) n FROM queue_batches").get().n,
      expectedRows,
    );
    if (prepared) {
      assert.equal(results,0);
      const pages = Object.fromEntries(db.prepare(
        "SELECT name,sum(pgsize) bytes FROM dbstat GROUP BY name"
      ).all().map(({name,bytes})=>[name,bytes]));
      console.log("retention",JSON.stringify({
        receipts:pages.receipts+(pages.receipt_plans??0),pending:pages.queue_batches
      }));
    }
    db.close();
    break benchmark;
  }
  const latency = [];
  const book = "book/depot";
  const active = frames.slice(0, 100);
  const first = measure();
  for (let price = 1; price <= 100; price++) {
    const t = now();
    publish(book, { price });
    await until(() => active.every((f) => f.length));
    const requests = sent;
    for (const [i, c] of clients.entries()) {
      const f = frames[i];
      assert.equal(f.length, 1, JSON.stringify(f.map((m) => m.key)));
      const event = f.shift();
      assert.equal(event.key, book);
      assert.equal(event.value.price, price);
      latency.push(event.at - t);
      const local = c.book("depot");
      assert.equal(local.price, price);
      for (let j = 0; j < 100; j++) assert.equal(c.book("depot"), local);
    }
    assert.equal(sent, requests);
  }
  report("100 price changes", first, measure());
  console.log("delivery ms p50/95/99/max", percentiles(latency));
  // Fence each private stream with a later message on the same stream.
  publish("order/mine", 7, 0);
  publish("contract/secret", 9, 0);
  publish("contract/open", 8);
  for (let i = 0; i < 100; i++) publish("order/fence", 1, i);
  await until(() =>
    clients.every((c) => c.contract("open") === 8 && c.order("fence") === 1),
  );
  for (const [i, c] of clients.entries()) {
    assert.equal(c.order("mine"), i === 0 ? 7 : undefined);
    assert.equal(c.contract("secret"), i === 0 ? 9 : undefined);
    assert.deepEqual(
      frames[i]
        .splice(0)
        .map((m) => m.key)
        .sort(),
      [
        "contract/open",
        "order/fence",
        ...(i ? [] : ["contract/secret", "order/mine"]),
      ].sort(),
    );
  }
  for (const gap of [1, 17]) {
    const previous = clients[0].syncStatus();
    assert.equal(previous.org_id,0);
    assert.equal(previous.state,"fresh");
    const disconnected = once(sockets[0], "close");
    sockets[0].close();
    await disconnected;
    assert.ok(!clients[0].fresh);
    assert.deepEqual(clients[0].syncStatus(),{mode:"shared",state:"reconnecting",org_id:null,cursor:null});
    for (let j = 1; j <= gap; j++) publish(book, { price: gap * 100 + j });
    await until(() =>
      clients.every((c) => c.fresh && c.book("depot").price === gap * 101),
    );
    assert.notEqual(clients[0].syncStatus().cursor,previous.cursor);
    for (const [i, f] of active.entries()) {
      assert.equal(f.length, i ? gap : 1);
      assert.equal(Boolean(f[0].snapshot), i === 0 && gap > 16);
      f.length = 0;
    }
    assert.equal(clients[0].contract("secret"), 9);
  }
  console.log(
    "PASS public/private isolation, local reads, replay and snapshot",
  );
  if (controls) {
    await until(() => steps.every((n) => n === 1));
    const latencies = [];
    await Promise.all(
      clients.map(async (c, i) => {
        const pilot = i * 100;
        const info = await c.inspectQueue(pilot);
        assert.equal(info.entries[0].id, 1);
        let revision = info.revision;
        for (const change of ["Pause", "Resume"]) {
          const t = now();
          const ack = await c.editQueue({
            pilot,
            request_id: testKey(change),
            revision,
            change,
          });
          latencies.push(now() - t);
          revision = ack.revision;
        }
      }),
    );
    await until(() => edited === 200);
    console.log("200 edits ms p50/95/99/max", percentiles(latencies));
  }
  await done.promise;
  await until(() => clients.every((c) => c.station("NewSol")?.ore.stock === 100000));
  if (refuel)
    await until(() =>
      clients.every((c) => c.galaxy.systems.get(0).fuelDepot.stock === 2500000),
    );
  for (const c of clients) {
    assert.equal(c.facility("repair_yard").status, "running");
    assert.equal(c.facility("repair_yard").inputs.ore, 10);
    assert.equal(c.facility("ice_processor").outputs.coolant, 2);
    assert.equal(c.station("NewSol").credits_remaining, 0);
    assert.equal(c.station("Proxima").market.maintenance_kit.lot_credits, 2400);
    assert.equal(c.station("NewSol").ore.demand, 0);
    assert.equal(c.station("NewSol").repair_yard.completed, 0);
  }
  const end = measure();
  report("trip including feed + admission", start, end);
  console.log(totals);
  for (let i = 0; i < 10000; i++) {
    const p = clients[Math.floor(i / 100)].pilot(i);
    assert.equal(p.fuel, refuel ? 1200 : 1160);
    assert.ok(
      !p.paused &&
        p.pending === 0 &&
        p.credits === (refuel ? 1950 : 2000) &&
        p.ore === 0,
    );
  }
  const db = new DatabaseSync(path, { readOnly: true });
  assert.equal(db.prepare("SELECT count(*) n FROM queue_batches").get().n, 0);
  assert.equal(
    decode(
      [...packets(db.prepare("SELECT span,data FROM events ORDER BY id DESC LIMIT 1").get())].at(-1),
    ).delivered,
    100000,
  );
  assert.equal(db.prepare("SELECT count(*) n FROM storage").get().n, 0);
  db.close();
  if (storage) {
    for (const c of clients) assert.deepEqual(c.orgStorage("Port"), {});
  }
  assert.equal(queued, 10000);
  assert.equal(results, expected);
  assert.ok(steps.every((n) => n === cycles.length));
  console.log("PASS 100000 ore, 10000 pilots, zero backlog");
} finally {
  clearTimeout(timeout);
  control?.close();
  clients.forEach((c) => c.close());
  await running.stop();
  rmSync(dir, { recursive: true, force: true });
}
