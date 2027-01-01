import { testKey } from "./intent.mjs";
// Run against a debug server. Shorten flight and mining times for the round trip.
import assert from "node:assert/strict";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect } from "../examples/client.mjs";
import { server } from "./world.mjs";

const dir = mkdtempSync("target/propulsion-");
cpSync("data", dir, { recursive: true });
const ships = JSON.parse(readFileSync(dir + "/ships.json"));
for (const s of ships) {
  s.gather_ms = 100;
  s.speed = 5200;
}
writeFileSync(dir + "/ships.json", JSON.stringify(ships));
const start = () => server(dir + "/world.sqlite", {
  AGENTIC_BIN: "target/debug/agentic-space", AGENTIC_DATA: dir
});
let host = start(), client;
const blocked = Promise.withResolvers();
const home = Promise.withResolvers();
const timer = setTimeout(() => {
  console.error("Emergency return timed out");
  host.stop();
  process.exit(1);
}, 15000);
const discarded = [];
const message = "Emergency propulsion needs an empty hold";
try {
  client = await connect(await host.ready, event => {
    if (event.receipt?.outcome.Err) blocked.resolve(event.receipt.outcome.Err);
  });
  await client.request("subscribe");
  await client.queue(0, testKey("empty-outbound"), [
    { Frontier: { Unload: { item: "fuel", units: 1200 } } },
    "Undock", { Fly: "Field" }, "Mine", { Fly: "Port" }
  ]);
  assert.equal(await blocked.promise, message);
  for (let i = 0; i < 2; i++) {
    if (i) {
      client.close();
      await host.stop();
      host = start();
      client = await connect(await host.ready, event => {
        if (event.receipt?.action === "Jettison") discarded.push(event.receipt.moved);
        if (event.receipt?.action === "Dock") home.resolve();
      });
      await client.request("subscribe");
    }
    const p = client.pilot(0);
    assert.equal(p.failure, message);
    assert.equal(p.paused, true);
    assert.equal(p.fuel, 0);
    assert.equal(p.place, "Field");
    assert.equal(p.cargo.ore, 5);
    assert.deepEqual((await client.inspectQueue(0)).entries.map(e => e.action), [{ Fly: "Port" }]);
  }
  const queue = await client.inspectQueue(0);
  const edit = {
    pilot: 0, revision: queue.revision, request_id: testKey("discard-and-return"),
    change: { Replace: ["Jettison", ...queue.entries.map(e => e.action), "Dock"] }
  };
  const accepted = await client.editQueue(edit);
  await home.promise;
  assert.deepEqual(await client.editQueue(edit), accepted);
  assert.deepEqual(discarded, [{ore: 5}]);
  client.close();
  await host.stop();
  host = start();
  client = await connect(await host.ready, () => {});
  await client.request("subscribe");
  const p = client.pilot(0);
  assert.equal(p.docked, true);
  assert.equal(p.place, "Port");
  assert.equal(p.fuel, 0);
  assert.equal(p.pending, 0);
  assert.deepEqual(p.cargo, {});
  assert.deepEqual(await client.editQueue(edit), accepted);
  console.log("PASS loaded refusal, explicit jettison, emergency return, retry and restart");
} finally {
  clearTimeout(timer);
  client?.close();
  await host.stop();
  rmSync(dir, {recursive: true, force: true});
}
