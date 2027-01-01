import { testKey } from "./intent.mjs";
// Node 24. Exercise maximum u64 in storage, JSON and both SDKs.
import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { randomBytes } from "node:crypto";
import { server } from "./world.mjs";
import { fleet } from "../examples/fleet.mjs";
import {
  connect,
  credits,
  formatCredits,
  parseJson,
  stringifyJson,
} from "../examples/client.mjs";

const max = 18446744073709551615n;
assert.equal(credits("184467440737095516.15"), max);
assert.equal(formatCredits(max), "184467440737095516.15");
assert.equal(formatCredits(credits("1.5")), "1.50");
assert.equal(credits("0.01"), 1);
assert.equal(parseJson(stringifyJson({ amount: max })).amount, max);
assert.throws(() => credits("184467440737095516.16"));
assert.throws(() => credits("0.001"));
assert.throws(() => stringifyJson({ amount: Number(max) }));
const root = mkdtempSync("target/credits-");
const path = root + "/world.sqlite";
const keys = Array.from({ length: 101 }, () => randomBytes(16).toString("hex"));
let host = server(path),
  client;
try {
  await host.ready;
  await host.stop();
  const db = new DatabaseSync(path);
  // Passing the balance through SQLite's signed integer type would lose precision.
  const p = parseJson(
    db.prepare("SELECT data FROM pilots WHERE id=0").get().data,
  );
  db.prepare("UPDATE pilots SET data=? WHERE id=0").run(
    stringifyJson({ ...p, credits: max, place: "FuelDepot", fuel: 1199 }),
  );
  db.close();
  host = server(path);
  client = await connect(await host.ready, () => {});
  await client.request("subscribe");
  assert.equal(client.pilot(0).credits, max);
  const batch = [{ Frontier: { SupplyFuel: { units: 1, min_price: 1 } } }];
  await client.queue(0, testKey("overflow"), batch);
  const until = async (fn) => {
    const deadline = performance.now() + 6000;
    while (!fn()) {
      assert.ok(performance.now() < deadline);
      await new Promise((r) => setTimeout(r, 10));
    }
  };
  await until(() => client.pilot(0).paused);
  assert.equal(client.pilot(0).credits, max);
  assert.equal(client.pilot(0).fuel, 1199);
  client.close();
  await host.stop();
  host = server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
  client = fleet(await host.ready, keys[0]);
  await client.ready;
  assert.equal(client.pilot(0).credits, max);
  assert.equal(client.pilot(0).fuel, 1199);
  console.log("PASS u64 balance, atomic overflow, restart and both SDKs");
} finally {
  client?.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
