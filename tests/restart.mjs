import { testKey } from "./intent.mjs";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { connect, trip } from "../examples/client.mjs";

const dir = await mkdtemp(join(tmpdir(), "agentic-"));
async function serve(test) {
  const proc = spawn("target/debug/agentic-space", ["serve"], {
    env: { ...process.env, AGENTIC_PORT: "0", AGENTIC_DB: join(dir, "world.sqlite") },
  });
  const stopped = once(proc, "exit");
  const lines = createInterface({ input: proc.stderr });
  const timer = setTimeout(() => proc.kill("SIGKILL"), 30000);
  try {
    const [line] = await Promise.race([once(lines, "line"), stopped]);
    assert.match(line, /^Latent Space ws:/);
    const url = line.split(" ")[2];
    await test(url);
  } finally {
    clearTimeout(timer);
    proc.kill("SIGKILL");
    await stopped;
  }
}
const batch = { pilot: 0, request_id: testKey("same"), actions: trip };
const events = [];
async function watch(url, until) {
  const { promise, resolve, reject } = Promise.withResolvers();
  const client = await connect(url, event => {
    assert.equal(event.cursor, events.length + 1);
    events.push(event);
    console.log(event.cursor, event.type, event.receipt?.action ?? event.pilot);
    if (event.cursor === until) resolve();
  });
  const timer = setTimeout(() => reject(new Error("stream timed out")), 25000);
  const done = promise.finally(() => clearTimeout(timer));
  return { client, done };
}
try {
  let original;
  await serve(async url => {
    const base = url.replace("ws:", "http:").replace("/ws", "");
    for (const path of ["/events", "/queue", "/state"]) {
      assert.equal((await fetch(base + path)).status, 404);
    }
    assert.equal((await fetch(base + "/health")).status, 200);
    const { client, done } = await watch(url, 6);
    const snapshot = await client.request("subscribe");
    assert.equal(snapshot.cursor, 0);
    const [a, b, state] = await Promise.all([
      client.request("queue", { batch }),
      client.request("queue", { batch: { ...batch, pilot: 1, actions: ["Undock"] } }),
      client.request("state"),
    ]);
    assert.equal(a.pilot, 0);
    assert.equal(b.pilot, 1);
    assert.equal(state.pilots.length, 2);
    original = a;
    await assert.rejects(client.request("queue", { batch: { ...batch, actions: ["Dock"] } }),
                         { code: "request_conflict" });
    await assert.rejects(client.request("subscribe", { after: 1000 }), { code: "invalid_cursor" });
    await assert.rejects(client.request("unknown"), { code: "invalid_command" });
    await done;
    assert.equal(events.at(-1).receipt.action, "Gather");
    assert.equal(events.at(-1).receipt.continuing,true);
    assert.equal(events.at(-1).pilot_state.queue_cursor,2);
  });
  await serve(async url => {
    const { client, done } = await watch(url, 10);
    assert.deepEqual(await client.request("queue", { batch }), original);
    await client.request("subscribe", { after: events.length });
    await done;
    assert.equal(events.at(-1).receipt.action, "Sell");
  });
  await serve(async url => {
    const sale = events.pop();
    const { client, done } = await watch(url, 10);
    assert.deepEqual(await client.request("queue", { batch }), original);
    const state = await client.request("state");
    assert.equal(state.cursor, 10);
    assert.equal(state.delivered, 10);
    assert.deepEqual(state.ore_balance, {
      gathered: 10, consumed: 0, circulating: 10, stored_at_depot: 10,
    });
    assert.equal(state.pilots[0].credits, 2000);
    assert.deepEqual(state.pilots[0].queue, []);
    await client.request("subscribe", { after: 9 });
    await done;
    assert.deepEqual(events.at(-1), sale);
    await client.request("unsubscribe");
    client.close();
  });
  console.log("PASS: two pilots, two kills, one payout");
} finally {
  await rm(dir, { recursive: true, force: true });
}
