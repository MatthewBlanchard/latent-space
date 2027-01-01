import { testKey } from "./intent.mjs";
// Node 24. Exercise the normal WebSocket server with two pilots and a restart.
import { randomBytes } from "node:crypto";
import { fleet } from "../examples/fleet.mjs";
import { server } from "./world.mjs";
import { connect } from "../examples/client.mjs";
import {
  cpSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
  rmSync,
} from "node:fs";
import { join } from "node:path";
import assert from "node:assert/strict";

const dir = mkdtempSync("target/inventory-"),
  path = join(dir, "world.sqlite");
cpSync("data", dir, { recursive: true });
const ships = JSON.parse(readFileSync(join(dir, "ships.json")));
for (const ship of ships) {
  ship.speed = 10400;
  ship.gather_ms = 50;
}
writeFileSync(join(dir, "ships.json"), JSON.stringify(ships));
const start = () =>
  server(path, {
    AGENTIC_BIN: process.env.AGENTIC_BIN ?? "target/debug/agentic-space",
    AGENTIC_DATA: dir,
  });
const items = [
  { item: "ore", quantity: 5 },
  { item: "ice", quantity: "all" },
];
const personal = { storage: "personal", items },
  org = { storage: "org", items };
const site = process.argv.includes("--outpost") ? "Outpost" : "Port";
const load = {
  pilot: 0,
  request_id: testKey("load"),
  actions: [
    { Swap: "longhaul" },
    "Undock",
    { Fly: "Field" },
    { Gather: "ore" },
    { Gather: "ice" },
    { Fly: site },
    "Dock",
    { Deposit: personal },
  ],
};
let running = start(),
  client,
  events = [],
  waiter;
const timeout = setTimeout(() => {
  console.error("inventory test timed out");
  running.stop();
  process.exit(1);
}, 15000);
async function open() {
  client = await connect(await running.ready, (e) => {
    if (e.receipt) {
      assert.deepEqual(e.receipt.outcome, { Ok: null });
      events.push(e);
      if (events.length === waiter.count) waiter.resolve(e);
    }
  });
  return client.request("subscribe");
}
async function run(batch) {
  waiter = {
    ...Promise.withResolvers(),
    count: events.length + batch.actions.length,
  };
  const ack = await client.request("queue", { batch });
  return [ack, await waiter.promise];
}
try {
  await open();
  const [accepted, last] = await run(load);
  const stock = { ore: 5, ice: 2 };
  assert.deepEqual(last.receipt.moved, stock);
  assert.deepEqual(last.inventory, {
    key: "storage/" + site + "/personal/0",
    value: stock,
  });
  await running.stop();
  if (process.argv.includes("--fleet")) {
    const keys = Array.from({ length: 101 }, () =>
      randomBytes(24).toString("hex"),
    );
    running = server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
    const url = await running.ready;
    const owner = fleet(url, keys[0]);
    const stranger = fleet(url, keys[1]);
    try {
      await Promise.all([owner.ready, stranger.ready]);
      assert.deepEqual(owner.personalStorage(site, 0), stock);
      assert.deepEqual(stranger.personalStorage(site, 0), {});
      assert.equal(stranger.pilot(0), undefined);
      assert.deepEqual(owner.pilot(0).cargo, {});
    } finally {
      owner.close();
      stranger.close();
      await running.stop();
    }
  }
  running = start();
  const restored = await open();
  assert.deepEqual(restored.storage, { [site+"/personal/0"]: stock });
  assert.deepEqual(await client.request("queue", { batch: load }), accepted);
  await run({
    pilot: 0,
    request_id: testKey("share"),
    actions: [{ Withdraw: personal }, { Deposit: org }],
  });
  if (site === "Outpost") await run({pilot:1,request_id:testKey("approach"), actions:["Undock",{Fly:site},"Dock"]});
  const [, transfer] = await run({
    pilot: 1,
    request_id: testKey("haul"),
    actions: [{ Withdraw: org }, { Transfer: { to: 0, items } }],
  });
  assert.deepEqual(transfer.pilot_state.cargo, {});
  assert.equal(transfer.inventory.key, "pilot/0");
  assert.deepEqual(transfer.inventory.value.state.cargo, stock);
  await running.stop();
  running = start();
  const state = await open();
  assert.deepEqual(state.storage, {});
  assert.deepEqual(
    state.pilots.map((p) => p.cargo),
    [stock, {}],
  );
  assert.equal(state.pilots[0].used_volume, 9);
  assert.equal(events.length, load.actions.length + 4 + (site === "Outpost" ? 3 : 0));
  console.log(
    "PASS two pilots, two items, personal and Org storage, direct handoff, retry and two restarts",
  );
} finally {
  clearTimeout(timeout);
  client?.close();
  await running.stop();
  rmSync(dir, { recursive: true, force: true });
}
