import { testKey } from "./intent.mjs";
// Exercise a standalone wild depot over the subscribed SDK, including restart.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { server } from "./world.mjs";
import { fleet } from "../examples/fleet.mjs";
import { connect } from "../examples/client.mjs";

const root = mkdtempSync("target/fuel-");
const path = root + "/world.sqlite";
const keys = Array.from({ length: 101 }, () => randomBytes(16).toString("hex"));
const f = (Frontier) => ({ Frontier });
const tank = (op, quantity) => ({
  [op]: { storage: "org", items: [{ item: "fuel", quantity }] },
});
let host = server(path),
  a,
  b,
  local;
async function until(predicate) {
  const deadline = performance.now() + 12000;
  while (!predicate()) {
    assert.ok(performance.now() < deadline, "missing fuel update");
    await sleep(10);
  }
}
async function open() {
  host = server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
  const url = await host.ready;
  a = fleet(url, keys[0]);
  b = fleet(url, keys[1]);
  await Promise.all([a.ready, b.ready]);
}
async function queue(client, pilot, request_id, actions) {
  const [ack] = await client.queueMany([{ pilot, request_id: testKey(request_id), actions }]);
  assert.ok(ack.accepted);
  return ack;
}
try {
  await host.ready;
  await host.stop();
  const db = new DatabaseSync(path);
  db.exec(`UPDATE definitions SET catalog=json_set(catalog,'$.ships.kestrel.speed',5200);
    UPDATE pilots SET data=json_set(data,'$.org',id,'$.profile.system',100,'$.docked',json('false'),'$.credits',2000);
    UPDATE pilots SET data=json_set(data,'$.fuel',1160) WHERE id=1;
    UPDATE pilots SET data=json_set(data,'$.profile.fitted','tanker','$.profile.freight.depot_kit',1,'$.ship','longhaul','$.fuel',5000) WHERE id=0;`);
  db.close();
  await open();
  const home = a.galaxy.systems.get(100),
    away = b.galaxy.systems.get(100);
  assert.deepEqual(home.structures, []);
  const build = [
    f("EstablishDepot"),
    { Fly: "FuelDepot" },
    "Dock",
    f({ SupplyFuel: { units: 3000, min_price: 0 } }),
    tank("Deposit", 5),
    tank("Withdraw", 2),
  ];
  const ack = await queue(a, 0, "build", build);
  await until(
    () =>
      away.fuelDepot?.stock === 3000 && a.orgStorage("100/FuelDepot").fuel === 3,
  );
  assert.equal(home.stations.length, 0);
  assert.equal(a.pilot(0).fuel_capacity, 22008);
  assert.equal(a.pilot(0).fuel, 1980);
  assert.deepEqual(a.refuelQuote(a.pilot(0)), { units: 20028, credits: 0 });
  assert.equal(away.fuelDepot.price, null);
  assert.equal(b.depotOwner(100), undefined);
  assert.deepEqual(b.orgStorage("100/FuelDepot"), {});
  await queue(a, 0, "offer", [f({ SetFuelPrice: 3 })]);
  await until(() => away.fuelDepot.price === 3);
  await queue(b, 1, "visit", [away.fuelDepot.fly, "Dock"]);
  await until(() => b.pilot(1).docked);
  assert.deepEqual(b.refuelQuote(b.pilot(1)), { units: 50, credits: 150 });
  const buy = [f({ BuyFuel: { units: 50, max_price: 3 } })];
  const paid = await queue(b, 1, "purchase", buy);
  await until(() => a.depotOwner(100)?.credits === 150 && b.pilot(1).fuel === 1200);
  assert.equal(b.pilot(1).credits, 1850);
  assert.equal(home.fuelDepot.stock, 2950);
  a.close();
  b.close();
  await host.stop();
  await open();
  assert.deepEqual(await queue(a, 0, "build", build), ack);
  assert.deepEqual(await queue(b, 1, "purchase", buy), paid);
  assert.equal(a.orgStorage("100/FuelDepot").fuel, 3);
  assert.equal(b.galaxy.systems.get(100).fuelDepot.stock, 2950);
  assert.equal(b.depotOwner(100), undefined);
  await queue(a, 0, "collect", [f("CollectFuel"), f({ SetFuelPrice: null })]);
  await until(
    () =>
      b.galaxy.systems.get(100).fuelDepot.price === null &&
      a.pilot(0).credits === 2150,
  );
  assert.equal(a.depotOwner(100).credits, 0);
  a.close();
  b.close();
  await host.stop();
  host = server(path);
  local = await connect(await host.ready, () => {});
  await local.request("subscribe");
  const site = local.galaxy.systems.get(100);
  assert.equal(site.fuelDepot.stock, 2950);
  assert.equal(site.stations.length, 0);
  await local.queue(0, testKey("stock"), [
    f({ SupplyFuel: { units: 2, min_price: 0 } }),
  ]);
  await until(() => site.fuelDepot.stock === 2952);
  assert.equal(local.pilot(0).fuel, 1978);
  console.log(
    "PASS wild depot, tanker, reserves, private proceeds, sale, retry and restart",
  );
} finally {
  a?.close();
  b?.close();
  local?.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
