// One measured queueMany reply per subscribed Org, regardless of fleet size.
import assert from "node:assert/strict";

const thresholds = [50, 100, 200];

export function countSlowReplies(samples) {
  return Object.fromEntries(thresholds.map(ms => [ms, samples.filter(t => t >= ms).length]));
}

// Old logs retain only nearest-rank p50, p95, p99 and max, rounded to 0.01 ms.
// A sample rounded to exactly the threshold could lie on either side.
export function fleetReplies(waves, orgs) {
  assert.ok(Number.isSafeInteger(orgs) && orgs > 0);
  const ranks = [0.5, 0.95, 0.99, 1].map(p => Math.ceil(orgs * p));
  const atOrOverMs = {};
  for (const ms of thresholds) {
    let min = 0, max = 0;
    for (const wave of waves) {
      const values = wave.receiptMs;
      assert.equal(values.length, ranks.length);
      let lo = 0, hi = orgs;
      for (const [i, t] of values.entries()) {
        assert.ok(Number.isFinite(t) && t >= 0 && (!i || t >= values[i - 1]));
        if (t > ms) lo = Math.max(lo, orgs - ranks[i] + 1);
        if (t < ms) hi = Math.min(hi, orgs - ranks[i]);
      }
      assert.ok(lo <= hi, "inconsistent receipt ranks");
      if (wave.slowReplies !== undefined) {
        const count = wave.slowReplies[ms];
        assert.ok(Number.isInteger(count) && count >= lo && count <= hi, "inconsistent reply count");
        lo = hi = count;
      }
      min += lo;
      max += hi;
    }
    atOrOverMs[ms] = { min, max };
  }
  return { total: orgs * waves.length, maxMs: Math.max(...waves.map(w => w.receiptMs[3])), atOrOverMs };
}
