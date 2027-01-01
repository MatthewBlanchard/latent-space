import { testKey } from "./intent.mjs";
// Linux, Node 24. Run after cargo build --release. All clients run outside the server.
import { DatabaseSync } from "node:sqlite";
import { server, seed, sample } from "./world.mjs";
import { mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import assert from "node:assert/strict";
import { connect, trip } from "../examples/client.mjs";

const spread = Number(process.env.SPREAD_MS ?? 0);
const budget = Number(process.env.P95_MS ?? 0);
assert.ok(
  Number.isFinite(spread) &&
    spread >= 0 &&
    Number.isFinite(budget) &&
    budget >= 0,
);
const admissionOnly = process.argv.includes("--admission-only");
const observe = !process.argv.includes("--no-observer");
assert.ok(observe || admissionOnly, "--no-observer requires --admission-only");
const count = 10_000;
const width = Number(process.argv[2] ?? 1);
assert.ok([1, 100].includes(width));
const dir = mkdtempSync("target/load-");
const path = join(dir, "world.sqlite");
const clock = () => performance.now() / 1000;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
let running = server(path);
const sockets = [];
const timeout = setTimeout(() => {
  console.error("timeout");
  process.exitCode = 1;
  running.stop();
}, 180000);
try {
  await running.ready;
  await running.stop();
  seed(path, count);
  running = server(path);
  const url = await running.ready;
  const phases = {};
  function report(key, a, b) {
    const wall = b.t - a.t,
      user = b.user - a.user,
      sys = b.sys - a.sys;
    phases[key] = {
      wall,
      user,
      sys,
      cpu: user + sys,
      cores: (user + sys) / wall,
      peakMiB: b.peakMiB,
    };
    console.log(key, JSON.stringify(phases[key]));
  }
  const before = sample(running);
  for (let i = 0; i < count / width; i += 100) {
    sockets.push(
      ...(await Promise.all(
        Array.from({ length: Math.min(100, count / width - i) }, () =>
          connect(url, () => {}),
        ),
      )),
    );
  }
  const finished = Promise.withResolvers();
  const totals = {};
  let cursor = 0;
  const watch = await connect(url, (event) => {
    assert.equal(event.cursor, ++cursor);
    if (event.receipt) {
      const r = event.receipt;
      assert.deepEqual(r.outcome, { Ok: null });
      const key = JSON.stringify(r.action);
      totals[key] = (totals[key] ?? 0) + 1;
    }
    if (cursor % 10000 === 0) console.log("observer", cursor);
    if (cursor === count * (trip.length + 2)) finished.resolve();
  });
  const snapshot = await watch.request(observe ? "subscribe" : "state");
  assert.equal(snapshot.pilots.length, count);
  const connected = sample(running);
  report("connect", before, connected);
  if (!admissionOnly) await sleep(3000);
  const start = sample(running);
  report("idle", connected, start);
  const admission = [];
  await Promise.all(
    sockets.map(async (client, index) => {
      if (spread)
        await sleep(
          Math.max(
            0,
            (spread * index) / sockets.length - 1000 * (clock() - start.t),
          ),
        );
      const batches = Array.from({ length: width }, (_, k) => ({
        pilot: index * width + k,
        request_id: testKey("trip"),
        actions: trip,
      }));
      const sent = clock();
      if (width === 1)
        assert.equal(
          (await client.request("queue", { batch: batches[0] })).type,
          "accepted",
        );
      else
        assert.equal(
          (await client.request("queue_many", { batches })).filter(
            (r) => r.accepted,
          ).length,
          width,
        );
      admission.push(clock() - sent);
    }),
  );
  const queued = sample(running);
  report("admission", start, queued);
  admission.sort((a, b) => a - b);
  const p95ms = 1000 * admission[Math.ceil(admission.length * 0.95) - 1];
  console.log({
    width,
    spread,
    connections: sockets.length,
    p95ms,
    observe,
  });
  if (!admissionOnly) {
    await finished.promise;
    const end = sample(running);
    report("after_admission", queued, end);
    report("trip_including_admission", start, end);
    console.log(totals);
    const state = await watch.request("state");
    assert.equal(state.delivered, count * 10);
    assert.ok(
      state.pilots.every(
        (p) => !p.paused && !p.queue.length && p.credits === 2000 && p.ore === 0,
      ),
    );
    console.log("PASS", state.delivered, "ore delivered");
  } else {
    const db = new DatabaseSync(path, { readOnly: true });
    assert.equal(
      db.prepare("SELECT count(*) AS n FROM receipts").get().n,
      count,
    );
    db.close();
  }
  watch.close();
  if (budget)
    assert.ok(p95ms <= budget, "p95 acknowledgment exceeds " + budget + " ms");
} finally {
  clearTimeout(timeout);
  await running.stop();
  rmSync(dir, { recursive: true, force: true });
}
