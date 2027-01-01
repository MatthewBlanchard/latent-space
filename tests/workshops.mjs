import { testKey } from "./intent.mjs";
// Rented and automated production across server restarts.
import { fleet } from "../examples/fleet.mjs";
import { server } from "./world.mjs";
import { randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, rmSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import assert from "node:assert/strict";

const root = mkdtempSync("target/workshops-");
const path = root + "/world.sqlite";
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const env = { AGENTIC_FIXTURE: JSON.stringify(keys) };
let host = server(path),
  a,
  b;
const action = (Frontier) => ({ Frontier });
async function until(predicate) {
  const end = performance.now() + 35000;
  while (!predicate()) {
    assert.ok(performance.now() < end, "event timeout");
    await sleep(10);
  }
}
async function open() {
  host = server(path, env);
  const url = await host.ready;
  a = fleet(url, keys[0], {
    onFrame(frame) {
      assert.notEqual(frame.key, "pilot/1");
      assert.notEqual(frame.value?.inventory?.key, "pilot/1");
    },
  });
  b = fleet(url, keys[1], {
    onFrame(frame) {
      assert.notEqual(frame.key, "pilot/0");
      assert.notEqual(frame.key, "account/0/Port/0");
    },
  });
  await Promise.all([a.ready, b.ready]);
}
const queue = (client, pilot, request_id, ...steps) =>
  client.queueMany([{ pilot, request_id: testKey(request_id), actions: steps.map(action) }]);
const unload = (item, units) => ({ Unload: { item, units } });
const owner = () => a.account(0, "Port", 0);
const renter = () => b.account(0, "Port", 1);
async function restart() {
  a.close();
  b.close();
  await host.stop();
  await open();
}
try {
  await host.ready;
  await host.stop();
  const db = new DatabaseSync(path);
  db.exec(`UPDATE pilots SET data=json_set(data,'$.org',id,'$.ship','atlas','$.credits',20000);
    UPDATE pilots SET data=json_set(data,'$.profile.freight',json('{"plate":15,"circuit":2,"parts":1}')) WHERE id=0;
    UPDATE pilots SET data=json_set(data,'$.cargo',json('{"ore":15}')) WHERE id=1;
    UPDATE materials SET field=field-15 WHERE item='ore';`);
  db.close();
  await open();
  const port = b.galaxy.systems.get(0).stations[0];
  assert.equal(port.supplies.fuel, 3200);
  await queue(
    a,
    0,
    "open",
    unload("plate", 15),
    unload("circuit", 2),
    unload("parts", 1),
    { OpenLine: { facility: "refinery" } },
    "UpgradeLine",
    { SetRent: 2011 },
  );
  await until(() => owner()?.line?.rent === 2011);
  assert.equal(owner().line.level, 2);
  await until(() => port.rentals[0]?.rent === 2011);
  assert.equal(port.rentals[0].policy, undefined);
  assert.equal(port.district.taxes, 5000);
  const hire = () =>
    queue(b, 1, "hire", unload("ore", 15), {
      BuildAt: { owner: 0, max_rent: 2011, recipe: "refine" },
    });
  await hire();
  await until(() => owner().credits === 1911);
  assert.equal(renter().goods.plate, undefined);
  await restart();
  await hire();
  await until(() => renter()?.goods.plate === 2);
  assert.equal(owner().credits, 1911);
  assert.equal(b.pilot(1).credits, 17889);
  await queue(b, 1, "offer", {
    Limit: { item: "ore", units: 10, price: 601, buy: false },
  });
  await queue(
    a,
    0,
    "run",
    { FundLine: 8000 },
    {
      Automate: {
        recipe: "refine",
        target: 4,
        batches: 2,
        buy: { ore: 700 },
        sell: 1000,
        reserve: 1,
      },
    },
  );
  await until(() => owner().line.policy?.batches === 1);
  assert.equal(b.account(0, "Port", 0), undefined);
  await restart();
  await until(() => owner()?.line?.policy === null);
  assert.equal(
    b.galaxy.systems.get(0).stations[0].rentals[0].policy,
    undefined,
  );
  assert.equal(owner().credits, 3701);
  assert.equal(owner().goods.plate, 1);
  assert.equal(renter().credits, 6010);
  assert.equal(owner().orders.length, 2);
  await queue(a, 0, "service", "ServiceLine");
  await until(() => owner().line.wear === 0);
  console.log(
    "PASS rental, retry, tax, automated buy/build/sell, privacy, restart and service",
  );
} catch (e) {
  console.log(owner(), renter(), a?.pilot(0), b?.pilot(1));
  throw e;
} finally {
  a?.close();
  b?.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
