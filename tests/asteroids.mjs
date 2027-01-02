import assert from "node:assert/strict";
import { field, blocks } from "../examples/steering.mjs";

// Shared with the server test, including slots born before drill time zero.
const sample = field(123, 100, 10000);
assert.deepEqual(sample.map(({ x, y, radius }) => [Math.round(x), Math.round(y), radius]), [
  [-5128, -2879, 589], [-437, -2656, 542], [1120, -2919, 559],
  [1484, 3222, 514], [3443, -1563, 465], [-7548, 1357, 482],
]);
assert.notDeepEqual(field(123, 101, 10000), sample);
assert.notDeepEqual(field(124, 100, 10000), sample);
assert(blocks(sample[1], {x: -1800, y: -2656}, {x: 500, y: -2656}));
assert(!blocks(sample[1], {x: -1800, y: -2656}, {x: -1200, y: -2656}));

let previous = sample;
const edges = new Set();
for (let now = 10100; now <= 310000; now += 100) {
  const current = field(123, 100, now);
  assert(current.length >= 4 && current.length <= 8);
  for (const rock of current) {
    const old = previous.find((p) => p.id === rock.id);
    if (old) {
      assert.equal(rock.radius, old.radius);
      assert(Math.hypot(rock.x - old.x, rock.y - old.y) < 95);
    } else {
      assert(Math.max(Math.abs(rock.x), Math.abs(rock.y)) > 7500);
      edges.add(Math.abs(rock.x) > 7500 ? Math.sign(rock.x) : Math.sign(rock.y) * 2);
    }
  }
  for (const old of previous) {
    if (!current.some((p) => p.id === old.id))
      assert(Math.max(Math.abs(old.x), Math.abs(old.y)) > 7500);
  }
  previous = current;
}
assert.equal(edges.size, 4);
