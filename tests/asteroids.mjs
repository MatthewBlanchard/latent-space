import assert from "node:assert/strict";
import { pass } from "../viewer/asteroids.mjs";

for (const [w, h] of [[880, 760], [360, 280]]) {
  for (let i = 0; i < 5; i++) {
    const position = (t) => pass(i, t, w, h);
    const outside = ({ x, y, radius: r }) =>
      x + r < 0 || x - r > w || y + r < 0 || y - r > h;
    let prev = position(0);
    assert(!outside(prev));
    let respawns = 0;
    for (let frame = 1; frame <= 60 * 30; frame++) {
      const next = position(frame / 30);
      const distance = Math.hypot(next.x - prev.x, next.y - prev.y);
      if (distance > Math.min(w, h)) {
        assert(outside(prev) && outside(next), "visible respawn");
        assert((prev.x < 0 && next.x > w) || (prev.x > w && next.x < 0) ||
          (prev.y < 0 && next.y > h) || (prev.y > h && next.y < 0));
        respawns++;
      } else {
        assert(distance > 0 && distance < 3, "discontinuous drift");
      }
      prev = next;
    }
    assert(respawns >= 2);
  }
}
