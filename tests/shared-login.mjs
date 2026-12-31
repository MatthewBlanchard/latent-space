// Linux, Node 24. Compare chart-cached subscriptions on identical fresh saves.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { fleet } from "../examples/fleet.mjs";
import { sample, server } from "./world.mjs";

const names = Array.from({ length: 100 }, (_, i) => "player" + i);
for (const spread of [0, 1000]) {
  const root = mkdtempSync("target/login-");
  const path = root + "/world.sqlite";
  const keys = JSON.parse(execFileSync(
    process.env.AGENTIC_BIN ?? "target/release/agentic-space",
    ["create-shared", ...names],
    { env: { ...process.env, AGENTIC_DB: path } },
  ));
  const host = server(path);
  const clients = [];
  let bytes = 0;
  function metrics() {
    const { user, sys, peakMiB } = sample(host);
    const io = readFileSync("/proc/" + host.pid + "/io", "utf8");
    return {
      cpu: user + sys, peakMiB,
      writes: Number(io.match(/^write_bytes: (\d+)/m)[1]),
      size: statSync(path).size + statSync(path + "-wal").size,
    };
  }
  try {
    const url = await host.ready;
    // Prime the process-wide SDK chart cache equally for both arrival patterns.
    const warm = fleet(url, keys.player0);
    await warm.ready;
    warm.close();
    await sleep(50);
    const before = metrics();
    const start = performance.now();
    const latency = await Promise.all(names.map(async (name, id) => {
      if (spread) await sleep(Math.max(0, start + spread * id / names.length - performance.now()));
      const begin = performance.now();
      const client = fleet(url, keys[name], {
        onWire: data => { bytes += data.byteLength; },
      });
      clients.push(client);
      await client.ready;
      assert.equal(client.orgId, id);
      assert.deepEqual(client.pilotIds(), [id]);
      assert.equal(client.pilot(id).pending, 0);
      return performance.now() - begin;
    }));
    const elapsed = performance.now() - start;
    const after = metrics();
    latency.sort((a,b) => a-b);
    console.log({
      spread, sessions: clients.length, elapsed, cpu: after.cpu-before.cpu,
      peakMiB: after.peakMiB, writes: after.writes-before.writes,
      growth: after.size-before.size, bytes,
      p95: latency[94], p99: latency[98], sessionsPerSecond: 100000/elapsed,
    });
  } finally {
    clients.forEach(client => client.close());
    await host.stop();
    rmSync(root, { recursive: true, force: true });
  }
}
