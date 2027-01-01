import { testKey } from "./intent.mjs";
// A new production chain, supplied at Port, with no server-side facility IDs.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect, mergeStations } from "../examples/client.mjs";
import { server } from "./world.mjs";

const dir = mkdtempSync("target/industry-");
const bin = "target/debug/agentic-space";
const env = { AGENTIC_BIN: bin, AGENTIC_DATA: dir };
const pack = (facilities) =>
  writeFileSync(dir + "/stations.json", JSON.stringify({ facilities }));
const validate = () => execFileSync(bin, ["validate"], {
  env: { ...process.env, ...env }, encoding: "utf8", stdio: "pipe",
});
const press = {
  id: "press", name: "Press", station: "NewSol", inputs: { ore: 10 },
  outputs: { plate: 2, wire: 1 }, cycle_ms: 100, funded_cycles: 1,
};
const shop = {
  id: "shop", name: "Parts shop", station: "NewSol",
  inputs: { plate: 2, wire: 1 }, cycle_ms: 100, funded_cycles: 1,
};
let running, client, timer;
try {
  cpSync("data", dir, { recursive: true });
  for (const invalid of [
    [press, press], [shop], [press, { ...shop, station: "Proxima" }],
    [{ ...press, cycle_ms: 0 }], [{ ...press, inputs: { ore: 1 } }],
    [{ ...press, inputs: { plate: 1 } }], [{ ...press, outputs: { ore: 10 } }],
    [press, { ...shop, inputs: { plate: 3 } }],
  ]) {
    pack(invalid);
    assert.throws(validate);
  }
  pack([shop, press]);
  assert.match(validate(), /Validated 2 facilities/);
  const ships = JSON.parse(readFileSync(dir + "/ships.json"));
  for (const ship of ships) {
    ship.speed = 10400;
    ship.gather_ms = 50;
  }
  writeFileSync(dir + "/ships.json", JSON.stringify(ships));
  running = server(dir + "/world.sqlite", env);
  const events = [];
  const done = Promise.withResolvers();
  timer = setTimeout(() => done.reject(new Error("chain stalled")), 10000);
  client = await connect(await running.ready, (event) => {
    if (event.type !== "facility_completed") return;
    events.push(event);
    if (event.facility === "shop") done.resolve();
  });
  const snapshot = await client.request("subscribe");
  assert.ok(snapshot.facility_definitions?.shop, JSON.stringify(snapshot.facility_definitions));
  assert.equal(client.station("NewSol").market.ore.demand, 10);
  await client.request("queue", { batch: {
    pilot: 0, request_id: testKey("run"), actions: [
      "Undock", { Fly: "Field" }, "Gather", { Fly: "Port" }, "Dock", "Sell",
    ],
  } });
  await done.promise;
  assert.deepEqual(events.map((e) => e.facility), ["press", "shop"]);
  assert.deepEqual(events[0].stations.NewSol.products, { plate: 2, wire: 1 });
  assert.equal(events[0].stations.NewSol.facilities.shop.status, "running");
  const port = client.station("NewSol");
  assert.equal(port.facilities.shop.status, "finished");
  assert.equal(client.facility("shop").completed, 1);
  assert.deepEqual(client.facility("shop").inputs, shop.inputs);
  assert.equal(client.facility("shop").station, "NewSol");
  assert.equal(client.facility("missing"), undefined);
  assert.equal(port.credits_remaining, 0);
  assert.equal(port.market.ore.demand, 0);
  assert.deepEqual(port.products, { plate: 0, wire: 0 });
  assert.equal(client.station("Proxima").market.ore, undefined);
  const old = { Port: { facilities: { press: { due_ms: 12, completed: 1 } } } };
  const next = mergeStations(old, { Port: { facilities: { press: { due_ms: null } } } });
  assert.deepEqual(next.Port.facilities.press, { due_ms: null, completed: 1 });
  assert.equal(old.Port.facilities.press.due_ms, 12);
  console.log("PASS pack validation, custom Port chain, products, funding, SDK");
} finally {
  clearTimeout(timer);
  client?.close();
  await running?.stop();
  rmSync(dir, { recursive: true, force: true });
}
