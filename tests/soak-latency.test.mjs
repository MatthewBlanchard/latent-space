import assert from "node:assert/strict";
import test from "node:test";
import { countSlowReplies, fleetReplies } from "./soak-latency.mjs";

test("old wave logs bound fleet requests, including repeated ranks and rounding", () => {
  const wave = { receiptMs: [10.65, 38.43, 53.12, 53.13] };
  assert.deepEqual(fleetReplies([wave], 100).atOrOverMs[50], { min: 2, max: 5 });
  assert.deepEqual(fleetReplies([{ receiptMs: [10, 38, 53, 53] }], 50).atOrOverMs[50], { min: 1, max: 2 });
  assert.deepEqual(fleetReplies([{receiptMs: [5, 50, 50, 50]}], 5).atOrOverMs[50],
    { min: 0, max: 2 });
});

test("exact counts use raw samples and include the threshold", () => {
  const slowReplies = countSlowReplies([49.999, 50, 99.999, 100, 200]);
  assert.deepEqual(slowReplies, {50: 4, 100: 2, 200: 1});
  const wave = {receiptMs: [100, 200, 200, 200], slowReplies};
  const report = fleetReplies([wave, {receiptMs: [20, 30, 30, 30]}], 5);
  assert.equal(report.total, 10);
  assert.equal(report.maxMs, 200);
  assert.deepEqual(report.atOrOverMs[50], {min: 4, max: 4});
  assert.deepEqual(report.atOrOverMs[100], {min: 2, max: 2});
  assert.throws(() => fleetReplies([{...wave, slowReplies: {...slowReplies, 50: 0}}], 5));
});

test("legacy bounds contain the true count for every possible tail size", () => {
  for (const n of [5, 50, 90, 100]) {
    for (let count = 0; count <= n; count++) {
      const receiptMs = [0.5, 0.95, 0.99, 1].map(p => Math.ceil(n * p) <= n - count ? 1 : 70);
      const { min, max } = fleetReplies([{ receiptMs }], n).atOrOverMs[50];
      assert.ok(min <= count && count <= max);
    }
  }
});
