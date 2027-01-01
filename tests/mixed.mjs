import { testKey } from "./intent.mjs";
import { patrolBase } from "./hive-fixture.mjs";
// Linux, Node 24. Run against a release server with --features fleet-bench.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { fleet } from "../examples/fleet.mjs";
import { trip } from "../examples/client.mjs";
import { surge } from "./mixed-surge.mjs";
import { battle } from "./mixed-battle.mjs";
import { recovery } from "./mixed-recovery.mjs";
import { server, seed, sample } from "./world.mjs";

const pilots = Number(process.argv[2] ?? 500);
const spread = Number(process.env.SPREAD_MS ?? 0);
assert.ok([500, 10000].includes(pilots));
assert.ok(spread === 0 || spread === 1000);
const fault = process.argv.includes("--restart") ? recovery() : null;
if (fault) assert.equal(spread, 0);
const stress = process.argv.includes("--surge") ? surge() : null;
const maneuvers = process.argv.includes("--maneuvers");
const delayLock = process.argv.includes("--delay-lock");
const combat = stress || maneuvers || delayLock || process.argv.includes("--battle")
  ? battle(maneuvers, delayLock) : null;
if (combat) assert.ok(!fault && (!stress || !spread));
const transit = process.argv.includes("--transit");
if (transit) assert.ok(!combat && !fault);
const orgs = pilots / 100;
const civilianOrgs = orgs - (combat ? 2 : 0);
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const env = { AGENTIC_FIXTURE: JSON.stringify(keys), AGENTIC_BENCH_RATE: "1" };
const dir = mkdtempSync("target/mixed-");
const path = dir + "/world.sqlite";
const clients = [];
let host = server(path, env),
  inbound = 0,
  outbound = 0;
const measure = () => ({
  ...sample(host),
  inbound,
  outbound,
  writes: Number(
    readFileSync("/proc/" + host.pid + "/io", "utf8").match(
      /^write_bytes: (\d+)/m,
    )[1],
  ),
  size: ["", "-wal"].reduce(
    (s, x) => s + (statSync(path + x, { throwIfNoEntry: false })?.size ?? 0),
    0,
  ),
});
const frontier = (Frontier) => ({ Frontier });
const limit = (buy) =>
  frontier({ Limit: { item: "ore", buy, units: 5, price: 1000 } });
const plans = {
  transit: ["Undock", { Fly: "FuelDepot" }, { Fly: "Port" }, "Dock"],
  miner: [
    ...trip.slice(0, -1),
    { Deposit: { storage: "org", items: [{ item: "ore", quantity: "all" }] } },
  ],
  seller: [frontier({ Unload: { item: "ore", units: 5 } }), limit(false)],
  buyer: [
    "Undock",
    "Dock",
    limit(true),
    frontier({ Build: "refine" }),
    frontier("WaitForIndustry"),
    frontier({ Load: { item: "plate", units: 2 } }),
  ],
  patrol: [
    { Fly: "Field" },
    frontier({ Target: "Pirates" }),
    frontier("Salvage"),
  ],
};
const role = (id) =>
  transit ? "transit" : combat && id < 200
    ? "fighter"
    : id % 100 < 79
      ? "miner"
      : id % 100 < 89
        ? "seller"
        : id % 100 < 99
          ? "buyer"
          : "patrol";
const owner = (id) => Math.floor(id / 100);
const market = (id) =>
  (owner(id) + Number(role(id) === "buyer")) % civilianOrgs;
const wild = [];
async function setup() {
  // Read the actual generated chart before placing patrols, then close this session.
  const scout = fleet(await host.ready, keys[0]);
  try {
    await scout.ready;
    for (
      let s = 100;
      wild.length < orgs && s < scout.galaxy.systems.size;
      s++
    ) {
      if (scout.galaxy.systems.get(s).asteroidBelts.length) wild.push(s);
    }
    assert.equal(wild.length, orgs);
  } finally {
    scout.close();
  }
  await host.stop();
  seed(path, pilots);
  const db = new DatabaseSync(path);
  db.exec("BEGIN");
  const update = db.prepare(
    "UPDATE pilots SET data=json_set(data,'$.profile.system',cast(? as integer),'$.credits',5100,'$.docked',json(?),'$.cargo',json(?)) WHERE id=?",
  );
  for (let id = 0; id < pilots; id++) {
    const r = role(id);
    if (r === "patrol") patrolBase(db, wild[owner(id)], 25);
    update.run(
      transit ? id % 8 : r === "fighter"
        ? 100
        : r === "patrol"
          ? wild[owner(id)]
          : r === "miner"
            ? 0
            : market(id),
      r === "patrol" || r === "fighter" ? "false" : "true",
      r === "seller" ? '{"ore":5}' : "{}",
      id,
    );
  }
  db.prepare("UPDATE materials SET field=field-? WHERE item='ore'").run(
    transit ? 0 : 50 * civilianOrgs,
  );
  db.exec("COMMIT");
  db.close();
  host = server(path, env);
  return await host.ready;
}
const actions = Array.from({ length: pilots }, (_, id) =>
  role(id) === "fighter" ? combat.orders(id) : plans[role(id)],
);
const steps = new Uint16Array(pilots);
const shots = new Set(),
  active = new Set();
const timings = new Map(),
  latency = [];
let originUpper = Infinity,
  originLower = -Infinity,
  queued = 0,
  finished = 0;
const done = Promise.withResolvers();
function result(org, frame) {
  if (!frame.key?.startsWith("pilot/")) return;
  const { state, receipt: r } = frame.value;
  assert.equal(state.org, org);
  const keyId = Number(frame.key.slice(6));
  assert.equal(owner(keyId), org);
  const event = combat?.observe(keyId, frame.value);
  if (event === "hit") return;
  if (!r) {
    queued++;
    return;
  }
  const id = r.pilot;
  assert.equal(id, keyId);
  const at = performance.now();
  assert.equal(owner(id), org);
  if (r.outcome.Ok !== null) assert.fail(JSON.stringify(r));
  let activity;
  if (r.motion) activity = "steer";
  else if (event === "shot") activity = "battleShot";
  else if (r.weapon) {
    assert.equal(role(id), "patrol");
    assert.ok(r.weapon.damage > 0 && !shots.has(id));
    shots.add(id);
    activity = "weapon";
  } else {
    const index = steps[id];
    assert.equal(r.action_id, index);
    assert.deepEqual(r.action, actions[id][index]);
    if (!r.continuing) steps[id]++;
    const a = r.action.Frontier ?? r.action;
    activity = typeof a === "string" ? a : Object.keys(a)[0];
    if (activity === "Gather") assert.equal(r.moved.ore, 5);
    if (steps[id] === actions[id].length) {
      assert.equal(state.pending, 0);
      finished++;
      if (finished === pilots) done.resolve();
    }
  }
  active.add(id);
  if (!timings.has(activity)) timings.set(activity, []);
  timings.get(activity).push(at - r.at_ms);
}
function connect(url, i) {
  return fleet(url, keys[i], {
    open() {
      const ws = new WebSocket(url);
      stress?.socket(i, ws);
      if (fault && i === 0) fault.intercept(ws);
      const send = ws.send.bind(ws);
      ws.send = (data) => {
        inbound += data.byteLength;
        send(data);
      };
      return ws;
    },
    onWire(data) {
      outbound += data.byteLength;
    },
    onFrame(frame) {
      stress?.frame(i, frame);
      if (fault) {
        if (frame.key?.startsWith("pilot/"))
          assert.equal(frame.value.state.org, i);
        return fault.observe(frame);
      }
      try {
        result(i, frame);
      } catch (e) {
        done.reject(e);
      }
    },
  });
}
function percentiles(values) {
  values.sort((a, b) => a - b);
  return [0.5, 0.95, 0.99, 1].map(
    (p) => +values[Math.ceil(p * values.length) - 1].toFixed(2),
  );
}
function orders(i) {
  return Array.from({ length: 100 }, (_, j) => {
    const pilot = i * 100 + j;
    return { pilot, request_id: testKey("mixed"), actions: actions[pilot] };
  });
}
async function run() {
  const url = await setup();
  await stress?.prepare(url, keys, orgs);
  const start = measure();
  for (let i = 0; i < orgs; i++) clients.push(connect(url, i));
  await Promise.all(clients.map((c) => c.ready));
  const before = measure();
  let reconnectMs;
  if (fault) {
    reconnectMs = await fault.exercise(
      clients,
      clients.map((_, i) => orders(i)),
      async () => {
        await host.stop("SIGKILL");
        host = server(path, { ...env, AGENTIC_PORT: new URL(url).port });
        assert.equal(await host.ready, url);
      },
    );
    fault.audit(path, owner, result);
  } else {
    const departures = clients.map(async (c, i) => {
      if (spread)
        await sleep(
          Math.max(
            0,
            before.t * 1000 + (spread * i) / orgs - performance.now(),
          ),
        );
      const batches = orders(i);
      const t = performance.now();
      const replies = await c.queueMany(batches);
      const end = performance.now();
      latency.push(end - t);
      assert.equal(replies.length, 100);
      for (const { accepted: r } of replies) {
        assert.equal(owner(r.pilot), i);
        assert.equal(r.request_id, testKey("mixed"));
        assert.equal(r.first_id, 0);
        // Bound the server clock origin between request send and reply arrival.
        originLower = Math.max(originLower, t - r.at_ms);
        originUpper = Math.min(originUpper, end - r.at_ms);
      }
    });
    await Promise.all([...departures, done.promise, stress?.exercise()]);
    assert.ok(originLower <= originUpper + 1);
    assert.equal(queued, pilots);
  }
  const end = measure();
  assert.equal(active.size, pilots);
  assert.equal(shots.size, transit ? 0 : civilianOrgs);
  const battleStats = combat?.check(clients);
  for (let i = 0; i < orgs; i++) {
    const c = clients[i];
    assert.ok(c.fresh);
    assert.equal(c.pilotIds().length, 100);
    if (combat && i < 2) continue;
    if (transit) {
      for (const id of c.pilotIds()) {
        const p = c.pilot(id);
        assert.equal(owner(id), i);
        assert.equal(steps[id], 4);
        assert.equal(p.profile?.system ?? 0, id % 8);
        assert.equal(p.pending, 0);
        assert.ok(p.docked && !p.paused && p.place === "Port");
        assert.ok([1160, 1180].includes(p.fuel));
      }
      continue;
    }
    assert.equal(c.orgStorage("Port").ore, 790);
    assert.equal(c.exchange(i % civilianOrgs, "Port").history.length, 10);
    for (const id of c.pilotIds()) {
      const p = c.pilot(id);
      assert.equal(owner(id), i);
      assert.equal(steps[id], actions[id].length);
      assert.equal(p.ore, 0);
      assert.equal(p.pending, 0);
      assert.equal(p.paused, false);
      const r = role(id);
      assert.equal(p.credits, r === "buyer" ? 0 : 5100);
      assert.equal(p.fuel, r === "miner" ? 1160 : r === "patrol" ? 1180 : 1200);
      assert.equal(p.docked, r !== "patrol");
      assert.equal(p.place, r === "patrol" ? "Field" : "Port");
      assert.deepEqual(
        p.profile?.freight ?? {},
        r === "buyer" ? { plate: 2 } : r === "patrol" ? { plate: 1 } : {},
      );
      if (r === "seller" || r === "buyer") {
        const account = c.account(market(id), "Port", id);
        assert.equal(account.credits, r === "seller" ? 5000 : 0);
        assert.deepEqual(account.orders, []);
      }
    }
  }
  const db = new DatabaseSync(path, { readOnly: true });
  assert.equal(db.prepare("SELECT count(*) n FROM receipts").get().n, pilots);
  const backlog = db.prepare("SELECT count(*) n FROM queue_batches").get().n;
  db.close();
  assert.equal(backlog, 0);
  const wall = end.t - before.t;
  // Each fighter turns nine times before the final salvo. The surviving
  // pilots clear their now-lost maneuver targets on the next sample.
  if (maneuvers) assert.equal(timings.get("steer")?.length, 1900);
  assert.equal(
    Array.from(timings.values()).reduce((n, v) => n + v.length, 0),
    transit ? pilots * 4 : 637 * civilianOrgs + (combat ? 900 : 0) + (maneuvers ? 2100 : delayLock ? 200 : 0),
  );
  if (fault) {
    console.log(
      JSON.stringify({
        pilots,
        orgs,
        reconnectMs,
        backlog,
        replayed: pilots,
        results: 637 * orgs,
      }),
    );
    return;
  }
  const activities = {};
  for (const [name, v] of timings)
    activities[name] = {
      count: v.length,
      perSecond: +(v.length / wall).toFixed(2),
      dueToSdkUpperMs: percentiles(v.map((x) => x - originLower + 1)),
    };
  console.log(
    JSON.stringify(
      {
        pilots,
        orgs,
        subscribers: clients.length,
        transit,
        battleStats,
        surge: stress?.check(clients, percentiles),
        spread,
        backlog,
        wall,
        cpu: end.sys + end.user - before.sys - before.user,
        peakMiB: end.peakMiB,
        written: end.writes - before.writes,
        growth: end.size - before.size,
        warmChartSync: before.outbound - start.outbound,
        inbound: end.inbound - before.inbound,
        outbound: end.outbound - before.outbound,
        receiptMs: percentiles(latency),
        clockUncertaintyMs: originUpper - originLower + 1,
        activities,
      },
      null,
      2,
    ),
  );
}
let timer;
try {
  await Promise.race([
    run(),
    new Promise((_, reject) => {
      timer = setTimeout(
        () => reject(Error("Timed out at " + finished + " completed pilots")),
        90000,
      );
    }),
  ]);
} finally {
  clearTimeout(timer);
  stress?.close();
  for (const c of clients) c.close();
  await host.stop();
  rmSync(dir, { recursive: true, force: true });
}
