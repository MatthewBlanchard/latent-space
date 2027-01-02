// Exercise an ordinary starter with accelerated travel on a disposable save.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { connect } from "../examples/client.mjs";
import { server } from "./world.mjs";

const root = mkdtempSync("target/regional-");
const path = root + "/world.sqlite";
let host = server(path), client;
const f = (Frontier) => ({ Frontier });
try {
  await host.ready;
  await host.stop();
  const db = new DatabaseSync(path);
  db.exec(`UPDATE definitions SET catalog=json_set(catalog,
    '$.ships.kestrel.speed',5200,'$.ships.kestrel.gather_ms',100)`);
  db.close();
  host = server(path);
  client = await connect(await host.ready, () => {});
  await client.request("subscribe");
  const dest = client.galaxy.systems.get(0).lanes[0];
  const system = client.galaxy.systems.get(dest);
  const route = [
    "Undock", f({ Jump: dest }), { Fly: "Field" }, { GatherTarget: "ore" },
    { Fly: "Port" }, "Dock", f({ Unload: { item: "ore", units: 5 } }),
    f({ Limit: { item: "ore", units: 5, buy: false, price: 100 } }),
    f("Collect"), "Undock", { Fly: "FuelDepot" }, "Dock", "Refuel", "Undock", { Fly: "Shipyard" }, "Dock", f("RepairWear"),
  ];
  const ack = await client.queue(0, "regional", route);
  const deadline = Date.now() + 15000;
  while (client.pilot(0).credits !== 1250 || client.pilot(0).pending) {
    assert.ok(Date.now() < deadline, JSON.stringify(client.pilot(0)));
    await sleep(20);
  }
  const supplies = system.stations[0].supplies;
  assert.equal(supplies.fuel, 3200);
  assert.equal(system.fuelDepot.stock, 3050);
  // The healthy station defers refining until local demand uses its buffer.
  assert.equal(supplies.parts, 11);
  assert.equal(supplies.ore, 5);
  assert.equal(client.pilot(0).fuel, 1180);
  assert.equal(client.pilot(0).used_volume, 5);
  assert.deepEqual(client.pilot(0).cargo, { ore: 5 });
  assert.equal(client.frontier().reserves[dest][0], Math.ceil(system.asteroidBelts[0].capacity/2)-10);
  client.close();
  await host.stop();
  host = server(path);
  client = await connect(await host.ready, () => {});
  await client.request("subscribe");
  assert.deepEqual(await client.queue(0, "regional", route), ack);
  assert.equal(client.exchange(dest, "Port").supplies.parts, 11);
  assert.equal(client.exchange(dest, "Port").supplies.ore, 5);
  assert.equal(client.pilot(0).credits, 1250);
  console.log("PASS regional mining, service costs, retry and NPC reserves across restart");
} finally {
  client?.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
