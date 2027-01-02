// Linux, Node 24, release fleet-bench. Each subscriber races one hire past its limit.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { fleet } from "../examples/fleet.mjs";
import { sample, seed, server } from "./world.mjs";

const spread = Number(process.env.SPREAD_MS ?? 0);
const size = process.argv.includes("--mature") ? 99 : 1;
const hires = size === 1 ? 4 : 1;
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const root = mkdtempSync("target/recruit-");
const path = root + "/world.sqlite";
let host = server(path), bytes = 0;
const clients = [];
function measure() {
  return {
    ...sample(host), bytes,
    writes: Number(readFileSync("/proc/" + host.pid + "/io", "utf8").match(/^write_bytes: (\d+)/m)[1]),
    db: ["", "-wal"].reduce((n, suffix) => n + (statSync(path + suffix, { throwIfNoEntry: false })?.size ?? 0), 0),
  };
}
try {
  await host.ready;
  await host.stop();
  seed(path, size * 100);
  const db = new DatabaseSync(path);
  db.prepare("UPDATE pilots SET data=json_set(data,'$.org',id / CAST(? AS INTEGER),'$.credits',10000)").run(size);
  if (size === 99) {
    db.exec(`UPDATE clock SET now_ms=95*86400000;
      UPDATE pilots SET data=json_set(data,'$.enrollment',
        json_object(CASE WHEN id%99=0 THEN 'Started' ELSE 'Hired' END,
          max(0,id%99-4)*86400000))`);
  }
  db.close();
  host = server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
  const url = await host.ready;
  for (const key of keys.slice(0, 100)) {
    clients.push(fleet(url, key, { onWire(data) { bytes += Buffer.byteLength(data); } }));
  }
  await Promise.all(clients.map(c => c.ready));
  const before = measure();
  const times = await Promise.all(clients.map(async (c, org) => {
    const pilot = org * size;
    assert.equal(c.pilotIds().length, size);
    if (spread) await sleep(spread * org / 100);
    const start = performance.now();
    const [reply] = await c.queueMany([{
      pilot, request_id: "hire",
      actions: Array(hires + 1).fill({ Frontier: { Recruit: "kestrel" } }),
    }]);
    assert.ok(reply.accepted);
    const ack = performance.now() - start;
    await c.waitFor(() => c.pilot(pilot).paused && c.pilotIds().length === size + hires, 10000);
    const state = c.pilot(pilot);
    assert.equal(state.credits, 10000 - 2000 * hires);
    assert.equal(state.pending, 1);
    assert.match(state.failure.Frontier, size === 1 ? /daily pilot limit/ : /100-pilot limit/);
    for (const id of c.pilotIds()) assert.equal(c.pilot(id).org, org);
    return ack;
  }));
  const after = measure();
  times.sort((a, b) => a - b);
  console.log({ size, spread, hires: hires * 100, pausedAtLimit: 100,
    ackMsP50P95P99: [times[49], times[94], times[98]],
    elapsed: after.t - before.t, cpu: after.user - before.user + after.sys - before.sys,
    peakMiB: after.peakMiB, writes: after.writes - before.writes,
    growth: after.db - before.db, payload: after.bytes - before.bytes });
} finally {
  clients.forEach(c => c.close());
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
