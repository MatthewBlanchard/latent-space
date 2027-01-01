import { testKey } from "./intent.mjs";
// A real socket, short work orders and no follow-up requests after admission.
import assert from "node:assert/strict";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect, trip } from "../examples/client.mjs";
import { server } from "./world.mjs";

const dir = mkdtempSync("target/stations-");
cpSync("data", dir, { recursive: true });
const rules = JSON.parse(readFileSync(dir + "/frontier.json"));
rules.recovery_ms = 1000;
writeFileSync(dir + "/frontier.json", JSON.stringify(rules));
const ships = JSON.parse(readFileSync(dir + "/ships.json"));
for (const ship of ships) {
  ship.speed = 10400;
  ship.gather_ms = 50;
}
writeFileSync(dir + "/ships.json", JSON.stringify(ships));
writeFileSync(dir + "/stations.json", JSON.stringify({
  depot_repair_yard: { ore_per_repair: 10, cycle_ms: 150, funded_repairs: 2 },
}));
const running = server(dir + "/world.sqlite", {
  AGENTIC_BIN: "target/debug/agentic-space",
  AGENTIC_DATA: dir,
});
let client;
const done = Promise.withResolvers();
const returned = Promise.withResolvers();
const timer = setTimeout(() => { done.reject(new Error("missing repair")); returned.resolve(null); }, 15000);
try {
  const changes = [];
  client = await connect(await running.ready, (event) => {
    if (event.job === "Renew" && client.frontier().recovery.paid.ore === 20) returned.resolve(event);
    if (!event.stations) return;
    const { ore, repair_yard: yard } = client.station("NewSol");
    changes.push([event.type, ore.stock, ore.demand, yard.credits_remaining]);
    if (yard.completed === 2) done.resolve(event);
  });
  await client.request("subscribe");
  assert.equal(client.station("NewSol").ore.demand, 10);
  await client.request("queue", {
    batch: { pilot: 0, request_id: testKey("supply"), actions: [...trip, ...trip] },
  });
  const last = await done.promise;
  assert.deepEqual(changes, [
    ["result", 10, 0, 2000],
    ["repair_completed", 0, 10, 2000],
    ["result", 10, 0, 0],
    ["repair_completed", 0, 0, 0],
  ]);
  assert.equal(last.ore_balance.consumed, 20);
  assert.equal(last.ore_balance.circulating, 0);
  const payout = await returned.promise;
  assert.equal(payout.field.ore, 980);
  assert.equal(payout.ore_balance.gathered, 20);
  assert.equal(payout.ore_balance.consumed, 20);
  assert.equal(client.frontier().recovery.bonus.ore, 1);
  assert.deepEqual(client.frontier().recovery.pending, {});
  assert.deepEqual(client.frontier().jobs, {});
  assert.ok(Object.keys(client.frontier().reserves).length);
  console.log("PASS repair demand, delayed recycling and capped surplus over the SDK");
} finally {
  clearTimeout(timer);
  client?.close();
  await running.stop();
  rmSync(dir, { recursive: true, force: true });
}
