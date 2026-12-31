// A real socket, short work orders and no follow-up requests after admission.
import assert from "node:assert/strict";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect, trip } from "../examples/client.mjs";
import { server } from "./world.mjs";

const dir = mkdtempSync("target/stations-");
cpSync("data", dir, { recursive: true });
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
const timer = setTimeout(() => done.reject(new Error("missing repair")), 10000);
try {
  const changes = [];
  client = await connect(await running.ready, (event) => {
    if (!event.stations) return;
    const { ore, repair_yard: yard } = client.station("NewSol");
    changes.push([event.type, ore.stock, ore.demand, yard.credits_remaining]);
    if (yard.completed === 2) done.resolve(event);
  });
  await client.request("subscribe");
  assert.equal(client.station("NewSol").ore.demand, 10);
  await client.request("queue", {
    batch: { pilot: 0, request_id: "supply", actions: [...trip, ...trip] },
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
  console.log("PASS cached demand, automatic repairs, exhausted budget");
} finally {
  clearTimeout(timer);
  client?.close();
  await running.stop();
  rmSync(dir, { recursive: true, force: true });
}
