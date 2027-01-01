// Usage: node tests/admission-timing.mjs <soak stderr log>
// Join independent elapsed durations. Wall clocks need not be synchronized.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const valid = (...nums) => nums.every(n => Number.isSafeInteger(n) && n >= 0);
const admissions = new Map(), waves = new Map(), sockets = new Map();
for (const line of readFileSync(process.argv[2] ?? 0, "utf8").split("\n")) {
  if (line.startsWith("ADMISSION ")) {
    const [at, duration, count, commit, arrivals] = JSON.parse(line.slice(10));
    assert.ok(valid(at, duration, count, commit) && duration >= commit);
    for (const [pilot, wait] of arrivals) {
      assert.ok(valid(pilot, wait));
      const key = at + "/" + pilot;
      assert.ok(!admissions.has(key), "duplicate writer timing " + key);
      admissions.set(key, {wait, duration, count, commit, group: arrivals.length});
    }
  } else if (line.startsWith("SOCKET ")) {
    // Each Org submits exactly once per wave, in order on its own socket.
    const [pilot, elapsed] = JSON.parse(line.slice(7));
    assert.ok(valid(pilot, elapsed));
    if (!sockets.has(pilot)) sockets.set(pilot, []);
    sockets.get(pilot).push(elapsed);
  } else if (line.startsWith("CLIENT ")) {
    const [wave, requests] = JSON.parse(line.slice(7));
    assert.equal(wave, waves.size + 1, "missing or out-of-order wave");
    assert.ok(requests.length && (!waves.size || requests.length === waves.get(1).length));
    waves.set(wave, requests);
  }
}
assert.ok(waves.size, "no client timings");
const round = n => +n.toFixed(3);
const details = [];
for (const [wave, requests] of waves) {
  const seen = new Set();
  for (const [pilot, at, total, encode, decode] of requests) {
    assert.ok(valid(pilot, at) && !seen.has(pilot) && pilot % 100 === 0 && pilot / 100 < requests.length);
    seen.add(pilot);
    const key = at + "/" + pilot;
    const server = admissions.get(key);
    assert.ok(server, "missing writer timing " + key);
    assert.ok(server.count > 0, "expected a fresh durable order");
    admissions.delete(key);
    const queue = server.wait / 1000;
    const commit = server.commit / 1000;
    const writer = (server.duration - server.commit) / 1000;
    const serverUs = sockets.get(pilot)?.[wave - 1];
    assert.ok(Number.isSafeInteger(serverUs), "missing socket timing " + key);
    const socket = (serverUs - server.wait - server.duration) / 1000;
    const transport = total - encode - decode - serverUs / 1000;
    assert.ok([total, encode, decode, queue, commit, writer, socket, transport].every(v => Number.isFinite(v) && v >= 0));
    details.push({wave, pilot, total, encode, queue, writer, commit, socket, transport, decode,
      commits: server.count, requestsInGroup: server.group});
  }
}
const keys = ["total", "encode", "queue", "writer", "commit", "socket", "transport", "decode"];
const distribution = Object.fromEntries(keys.map(key => {
  const sorted = details.map(r => r[key]).sort((a, b) => a - b);
  return [key, [0.5, 0.95, 0.99, 1].map(p => round(sorted[Math.ceil(sorted.length * p) - 1]))];
}));
const slowest = details.sort((a,b) => b.total - a.total).slice(0,5).map(row =>
  Object.fromEntries(Object.entries(row).map(([key,value]) => [key,round(value)])));
console.log(JSON.stringify({
  requests: details.length, waves: waves.size, atOrOver50Ms: details.filter(r => r.total >= 50).length,
  unmatchedWriterSamples: admissions.size,
  millisecondsP50P95P99Max: distribution, slowest,
}, null, 2));
