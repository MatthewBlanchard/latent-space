import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import test from "node:test";

const script = fileURLToPath(new URL("./admission-timing.mjs", import.meta.url));
const log = [
  "SOCKET [100,9000]",
  "ADMISSION [123,5000,2,3000,[[0,2000],[100,1000]]]",
  "CLIENT [1,[[100,123,12,1,1],[0,123,50,2,3]]]",
  "SOCKET [0,11000]",
];
function parse(lines) {
  return spawnSync(process.execPath, [script], {input: lines.join("\n"), encoding: "utf8"});
}

test("join a shared transaction despite interleaved socket and client logs", () => {
  const result = parse(log);
  assert.equal(result.status, 0, result.stderr);
  const report = JSON.parse(result.stdout);
  assert.equal(report.atOrOver50Ms, 1);
  assert.equal(report.unmatchedWriterSamples, 0);
  assert.deepEqual(report.slowest[0], {
    wave: 1, pilot: 0, total: 50, encode: 2, queue: 2, writer: 2, commit: 3,
    socket: 4, transport: 34, decode: 3, commits: 2, requestsInGroup: 2,
  });
});

test("reject missing, duplicate and impossible samples", () => {
  for (const lines of [
    log.slice(1), [log[0], ...log.slice(2)], [...log, log[1]],
    [...log, log[2]], [...log.slice(0, 3), "SOCKET [0,6000]"],
    [...log.slice(0, 3), "SOCKET [0,46000]"],
    log.map(line => line.replace("12,1,1", "12,null,1")),
    log.map(line => line.replace("0,2000", "0,-1")),
  ]) assert.equal(parse(lines).status, 1, lines.join("\n"));
});
