// Node 24, release server with fleet-bench. Force a wormhole and short flight times.
import { server } from "./world.mjs";
import { fleet } from "../examples/fleet.mjs";
import { connect } from "../examples/client.mjs";
import { randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, rmSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import assert from "node:assert/strict";

const root = mkdtempSync("target/chart-"),
  path = root + "/world.sqlite";
const keys = Array.from({ length: 101 }, () => randomBytes(12).toString("hex"));
const env = { AGENTIC_FIXTURE: JSON.stringify(keys) };
let host = server(path),
  a,
  b,
  local,
  sent = 0,
  downloads = 0,
  bytes = 0;
async function until(fn) {
  const end = performance.now() + 10000;
  while (!fn()) {
    assert.ok(performance.now() < end, "sensor timeout");
    await sleep(5);
  }
}
function open(url, i) {
  return fleet(url, keys[i], {
    open() {
      const ws = new WebSocket(url),
        send = ws.send.bind(ws);
      ws.send = (data) => {
        sent++;
        send(data);
      };
      return ws;
    },
    onWire(data) {
      if (typeof data !== "string" && new Uint8Array(data)[0] === 4) {
        downloads++;
        bytes += data.byteLength;
      }
    },
  });
}
const cmd = (Frontier) => ({ Frontier });
async function queue(c, pilot, request_id, actions) {
  const [r] = await c.queueMany([{ pilot, request_id, actions }]);
  assert.ok(r.accepted);
}
try {
  await host.ready;
  await host.stop();
  const db = new DatabaseSync(path);
  db.exec(`UPDATE definitions SET catalog=json_set(catalog,
    '$.frontier.geography.wormhole_interval',1,
    '$.ships.kestrel.fuel_capacity',1000,'$.ships.kestrel.speed',5200,'$.ships.kestrel.gather_ms',100);
    UPDATE pilots SET data=json_set(data,'$.org',id,'$.fuel',1000,'$.profile.system',100,'$.docked',json('false'),'$.profile.fitted','scanner');`);
  db.close();
  host = server(path, env);
  let url = await host.ready;
  a = open(url, 0);
  await a.ready;
  b = open(url, 1);
  await b.ready;
  assert.equal(downloads, 1);
  const start = sent;
  const systems = a.galaxy.systems;
  assert.equal(systems.size, 2500);
  const sol = systems.get("New Sol"),
    home = systems.get(100),
    other = b.galaxy.systems.get(100);
  assert.equal(sol, systems.get(0));
  const heights = Array.from(systems, (s) => s.z);
  assert.equal(sol.z, 0);
  assert.ok(heights.every((z) => Number.isInteger(z) && Math.abs(z) <= 96));
  assert.ok(Math.min(...heights) < 0 && Math.max(...heights) > 0);
  assert.equal(sol.moons[0].parentId, sol.planets[2].id);
  assert.equal(sol.stations[0].market, a.exchange(0, "Port"));
  assert.ok(sol.hasFacility("repair_yard"));
  assert.equal(home.hasFacility("repair_yard"), false);
  assert.equal(home.security, "wild");
  assert.deepEqual(home.structures, []);
  assert.equal(home.pois[0].kind, "gate");
  assert.deepEqual(sol.structures.map(p => p.kind), ["station","fuel_depot","shipyard","outpost"]);
  const outpost = sol.structures.find(p => p.kind === "outpost");
  assert.equal(outpost.parentId, sol.asteroidBelts[0].id);
  assert.deepEqual(outpost.services, ["storage"]);
  assert.equal(outpost.market, undefined);
  assert.deepEqual(sol.travel(sol.asteroidBelts[0], outpost, a.travel("longhaul")),
    { flight_ms: 2000, fuel_cost: 17 });
  const belt = home.asteroidBelts[0];
  assert.ok(belt.densityPercent >= 95);
  assert.equal(Object.values(home.intelligence.stock).reduce((a,b)=>a+b),belt.capacity);
  assert.ok(home.intelligence.live);
  assert.equal(home.discovery, undefined);
  const jumps = a.galaxy.route(0, 2499).length - 1;
  const destination = systems.get(2499);
  assert.ok(systems.withinJumps(0, jumps).includes(destination));
  assert.ok(!systems.withinJumps(0, jumps - 1).includes(destination));
  const near = systems.withinJumps("New Sol", 1);
  assert.deepEqual(
    near.map((s) => s.id),
    [0, ...sol.jumpLanes],
  );
  assert.equal(
    systems.withinJumps("New Sol", 10).filter((s) => s.hasFacility("shipyard"))
      .length > 5,
    true,
  );
  let pois = 0;
  for (const system of systems) {
    pois += system.pois.length;
    assert.equal(system.stations.length, Number(system.core));
    assert.equal(system.structures.length, system.pois.filter(p => p.dockable).length);
    for (const p of system.pois) {
      assert.ok(Number.isInteger(p.position.x) && Number.isInteger(p.position.y));
      if (p.parentId) assert.ok(system.pois.some(q => q.id === p.parentId));
    }
    assert.equal(systems.get(system.name), system);
    for (const dest of system.lanes)
      assert.ok(systems.get(dest).lanes.includes(system.id));
  }
  assert.equal(sent, start);
  await queue(a, 0, "survey", [
    home.planets[0].fly,
    { Fly: "Port" },
    cmd("Survey"),
  ]);
  await until(() => home.discovery);
  assert.equal(home.discovery.wormhole, 2399);
  assert.equal(home.intelligence.live, true);
  assert.equal(other.discovery, undefined);
  assert.ok(other.intelligence.live);
  assert.equal(belt.deposits.length, 2);
  assert.equal(other.asteroidBelts[0].deposits.length, 0);
  const first = belt.deposits[0];
  assert.equal(first.remaining, first.size);
  const reserve = home.intelligence.remaining;
  await queue(a, 0, "vein", [
    { Fly: "Field" },
    first.select,
    { GatherTarget: "ore" },
    { Fly: "Port" },
  ]);
  await until(
    () => belt.deposits[0].remaining < first.size && a.pilot(0).pending === 0,
  );
  assert.equal(home.intelligence.remaining, reserve);
  assert.equal(belt.deposits[1].remaining, belt.deposits[1].size);
  await queue(b, 1, "approach", [{ Fly: "Field" }]);
  await until(() => home.intelligence.count === 2);
  assert.equal(other.discovery, undefined);
  await queue(a, 0, "leave", [cmd("Traverse")]);
  await until(
    () => systems.get(2399).intelligence?.live && !home.intelligence.live,
  );
  const old = home.asteroidBelts[0].resources;
  await queue(b, 1, "extract", ["Gather"]);
  await until(() => other.intelligence.remaining < old.remaining);
  assert.equal(home.intelligence.remaining, old.remaining);
  assert.equal(home.intelligence.lastObserved, old.lastObserved);
  assert.ok(home.intelligence.age >= old.age);
  assert.equal(b.galaxy.systems.get(2399).intelligence, undefined);
  a.close();
  b.close();
  await host.stop();
  host = server(path, env);
  url = await host.ready;
  a = open(url, 0);
  b = open(url, 1);
  await Promise.all([a.ready, b.ready]);
  assert.equal(downloads, 1);
  assert.equal(a.galaxy.systems.get(100).discovery.wormhole, 2399);
  assert.equal(b.galaxy.systems.get(100).discovery, undefined);
  assert.equal(a.galaxy.systems.get(100).intelligence, undefined);
  a.close();
  b.close();
  await host.stop();
  host = server(path);
  local = await connect(await host.ready, () => {});
  await local.request("subscribe");
  assert.deepEqual(
    Array.from(local.galaxy.systems, (s) => s.z),
    heights,
  );
  assert.equal(local.galaxy.systems.get(2399).intelligence.live, true);
  assert.equal(local.galaxy.systems.get(100).discovery.wormhole, 2399);
  assert.equal((await local.star(4)).remaining, undefined);
  console.log({ downloads, bytes, pois });
  console.log(
    "PASS local chart, travel, survey, contact isolation, stale reading and restart",
  );
} finally {
  local?.close();
  a?.close();
  b?.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
