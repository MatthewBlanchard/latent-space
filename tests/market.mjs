import { testKey } from "./intent.mjs";
// Two real pilots make the first kit, trade it, and restart with it aboard.
import assert from "node:assert/strict";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect, trip } from "../examples/client.mjs";
import { server } from "./world.mjs";
const dir = mkdtempSync("target/market-");
cpSync("data", dir, { recursive: true });
function tune(file, fn) {
  const path = dir + "/" + file + ".json";
  const data = JSON.parse(readFileSync(path));
  fn(data);
  writeFileSync(path, JSON.stringify(data));
}
tune("ships", (ships) => {
  for (const ship of ships) {
    ship.gather_ms = 50;
    ship.speed = 10400;
  }
});
tune("stations", ({ facilities }) => {
  for (const f of facilities) f.cycle_ms = f.id === "station_maintenance" ? 3000 : 200;
});
const env = { AGENTIC_BIN: "target/debug/agentic-space", AGENTIC_DATA: dir };
const kit = "maintenance_kit";
const purchase = { pilot: 0, request_id: testKey("purchase"), actions: [{ Buy: { item: kit, max_lot_credits: 1600 } }] };
const results = new Map();
let running, client;
const until = (key) => {
  if (!results.has(key)) results.set(key, Promise.withResolvers());
  return results.get(key);
};
async function open() {
  running = server(dir + "/save.sqlite", env);
  client = await connect(await running.ready, (event) => {
    if (event.receipt?.outcome.Err) throw Error(JSON.stringify(event.receipt));
    if (event.facility) until(event.facility).resolve(event);
    if (event.receipt?.fill?.bought_by_pilot) until("bought").resolve(event);
    if (event.receipt?.action?.SellAt) until("sold").resolve(event);
  });
  return client.request("subscribe");
}
const timeout = setTimeout(() => { running.stop(); throw Error("market stalled"); }, 20000);
try {
  await open();
  assert.equal(client.facility("optics_lab").status, "needs_maintenance");
  const queue = (batch) => client.request("queue", { batch });
  await queue({ pilot: 0, request_id: testKey("ore"), actions: trip });
  await queue({ pilot: 1, request_id: testKey("ice"), actions: [
    { Swap: "longhaul" }, "Undock", { Fly: "Field" },
    { Gather: "ice" }, { Gather: "ice" }, { Fly: "Port" }, "Dock", { Trade: "ice" },
  ] });
  await until("kit_factory").promise;
  const depot = client.station("NewSol");
  assert.equal(depot.market[kit].supply, 1);
  assert.equal(depot.market[kit].stock, 2);
  assert.equal(depot.credits_remaining, 316800);
  const ack = await queue(purchase);
  const bought = await until("bought").promise;
  assert.equal(bought.receipt.fill.credits, 1600);
  assert.equal(bought.pilot_state.cargo[kit], 1);
  assert.equal(client.station("NewSol").market[kit].supply, 0);
  client.close();
  await running.stop();
  const restored = await open();
  assert.equal(restored.pilots[0].cargo[kit], 1);
  assert.deepEqual(await queue(purchase), ack);
  assert.equal(client.station("NewSol").credits_remaining, 318400);
  await queue({ pilot: 0, request_id: testKey("export"), actions: [
    "Undock", { Frontier: { Jump: 1 } }, "Dock", { SellAt: { item: kit, min_lot_credits: 2300 } },
  ] });
  const sold = await until("sold").promise;
  assert.equal(sold.receipt.fill.credits, 2400);
  assert.equal(sold.pilot_state.credits, 2800);
  await until("port_maintenance").promise;
  await until("station_maintenance").promise;
  assert.equal(client.facility("optics_lab").status, "waiting_inputs");
  assert.equal(client.station("Proxima").credits_remaining, 177600);
  assert.equal(client.station("Proxima").used[kit], 1);
  assert.equal(client.station("NewSol").used[kit], 1);
  console.log("PASS two raw inputs, kit assembly, reserve, restart, export, service at both stations");
} finally {
  clearTimeout(timeout);
  client?.close();
  await running?.stop();
  rmSync(dir, { recursive: true, force: true });
}
