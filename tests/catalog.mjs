import { testKey } from "./intent.mjs";
// Exercise an edited data pack and a server restart without recompiling.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { cp, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { connect } from "../examples/client.mjs";

const dir = await mkdtemp(join(tmpdir(), "agentic-data-"));
const db = join(dir, "world.sqlite");
async function serve(run) {
  const proc = spawn("target/debug/agentic-space", ["serve"], {
    env: { ...process.env, AGENTIC_PORT: "0", AGENTIC_DB: db, AGENTIC_DATA: dir },
  });
  const stopped = once(proc, "exit");
  const lines = createInterface({ input: proc.stderr });
  const timer = setTimeout(() => proc.kill("SIGKILL"), 15000);
  try {
    const [line] = await Promise.race([once(lines, "line"), stopped]);
    assert.match(line, /^Latent Space ws:/);
    await run(line.split(" ")[2]);
  } finally {
    clearTimeout(timer);
    proc.kill("SIGKILL");
    await stopped;
  }
}
try {
  await cp("data", dir, { recursive: true });
  const items = JSON.parse(await readFile(join(dir, "items.json")));
  const ships = JSON.parse(await readFile(join(dir, "ships.json")));
  const crystal = items.find(item => item.id === "prism");
  crystal.credits_per_unit = 3700;
  for (const ship of ships) { ship.speed = 10400; ship.gather_ms = 50; }
  ships.find(s => s.id === "kestrel").fuel_capacity = 1100;
  await writeFile(join(dir, "items.json"), JSON.stringify(items));
  await writeFile(join(dir, "ships.json"), JSON.stringify(ships));

  const returnTrip = {pilot: 1, request_id: testKey("return"), actions: ["Undock", {Fly:"FuelDepot"}, "Dock", "Refuel", "Undock", {Fly:"Port"}, "Dock"]};
  let accepted;
  await serve(async url => {
    const finished = Promise.withResolvers();
    const results = [];
    const client = await connect(url, event => {
      if (!event.receipt) return;
      results.push(event);
      if (results.length === 18) finished.resolve();
    });
    const catalog = await client.request("catalog");
    assert.equal(catalog.items.prism.requires, "resonator");
    assert.equal(catalog.ships.burrower.gather_ms, 50);
    await client.request("subscribe");
    assert.deepEqual(client.travel("burrower"), { flight_ms: 50, fuel_cost: 30, jump_fuel: 150 });
    assert.equal(catalog.ships.burrower.fuel_cost, 30);
    assert.equal(catalog.ships.burrower.flight_ms, 50);
    const gather = ["Undock", { Fly: "Field" }, { Gather: "prism" }];
    const send = (pilot, actions) => client.request("queue", {
      batch: { pilot, actions, request_id: testKey("prism-trip") },
    });
    await assert.rejects(send(0, ["Undock", {Gather: "unknown"}]), {code: "invalid_batch"});
    await send(0, gather);
    await send(1, [{ Swap: "burrower" }, ...gather, { Gather: "prism" },
                   { Fly: "Port" }, "Dock", { Trade: "prism" }]);
    accepted = await client.request("queue", {batch:returnTrip});
    const timer = setTimeout(() => finished.reject(new Error("missing receipts")), 10000);
    try { await finished.promise; } finally { clearTimeout(timer); }
    const sale = results.find(e => e.receipt.action.Trade);
    assert.equal(sale.pilot_state.fuel, 1040);
    assert.deepEqual(client.refuelQuote(sale.pilot_state), {units:160, credits:160});
    const paid = results.find(e => e.receipt.action === "Refuel");
    assert.deepEqual(paid.receipt.refuel, {units:175, credits:175});
    assert.equal(paid.pilot_state.credits, 7225);
    assert.equal(paid.pilot_state.fuel, 1200);
    const failure = results.find(e => e.pilot_state.paused);
    assert.deepEqual(failure.receipt.outcome.Err, { MissingModule: { required: "resonator" } });
    assert.equal(failure.pilot_state.used_volume, 0);
    assert.equal(results.find(e => e.pilot_state.cargo.prism === 2).pilot_state.used_volume, 12);
    client.close();
  });
  await rm(join(dir, "items.json"));
  await serve(async url => {
    const client = await connect(url, () => {});
    const state = await client.request("state");
    assert.equal(state.field.prism, crystal.field_stock - 2);
    assert.equal(state.depot.prism, 2);
    assert.equal(state.pilots[1].credits, 7225);
    assert.equal(state.pilots[1].fuel, 1185);
    assert.equal(state.pilots[1].place, "Port");
    assert.ok(state.pilots[1].docked);
    assert.deepEqual(await client.request("queue",{batch:returnTrip}),accepted);
    assert.deepEqual(await client.request("state"),state);
    assert.deepEqual(client.travel("burrower"), { flight_ms: 50, fuel_cost: 30, jump_fuel: 150 });
    assert.equal(state.pilots[1].ship, "burrower");
    assert.equal((await client.request("catalog")).items.prism.credits_per_unit, 3700);
    client.close();
  });
  console.log("PASS: custom catalog, missing module, hull swap, volume, sale, refuel, return flight and restart retry");
} finally {
  await rm(dir, { recursive: true, force: true });
}
