// Docked pilots have a station, not individual simulation coordinates.
// Give each a berth in an inclined ring. The renderer alone advances the phase.
const tau = Math.PI * 2;
export function berths(ships, zoom, pitch) {
  const squash = Math.max(0.53, Math.sin(pitch));
  const size = Math.min(
    1.25,
    Math.max(
      0.3,
      (1.1 * Math.sqrt(zoom)) / Math.max(1, (ships.length / 8) ** 0.4),
    ),
  );
  const gap = (20 * size) / squash;
  let radius = Math.max(24 + size * 10, 32 * zoom ** 0.7);
  const slots = [];
  for (let start = 0; start < ships.length; ) {
    const count = Math.min(
      ships.length - start,
      Math.floor((tau * radius) / gap),
    );
    for (let i = 0; i < count; i++) {
      const ship = ships[start + i];
      slots.push({
        value: ship,
        radius,
        squash,
        size,
        angle: (tau * i) / count + start * 0.7,
        speed: 0.22 * Math.sqrt(32 / radius),
        label:
          ship.hull[0].toUpperCase() +
          ship.hull.slice(1) +
          " · Pilot " +
          ship.pilot +
          " · Docked",
        r: Math.max(4, 9 * size),
      });
    }
    start += count;
    radius += gap;
  }
  return slots;
}

const shapes = {
  kestrel: "M8 0L-6 -5 -3 0 -6 5Z",
  burrower: "M7 -5L7 -2 3 0 7 2 7 5 -4 5 -6 2 -6 -2 -4 -5Z",
  longhaul: "M9 0L6 -3 3 -3 3 -2 1 -2 1 -4 -8 -4 -8 4 1 4 1 2 3 2 3 3 6 3Z",
  atlas: "M9 -3L9 3 4 3 2 6 -6 6 -6 3 -9 3 -9 -3 -6 -3 -6 -6 2 -6 4 -3Z",
};

export function parkingLayer(canvas) {
  const ctx = canvas.getContext("2d");
  const hulls = Object.fromEntries(
    Object.entries(shapes).map(([id, path]) => [id, new Path2D(path)]),
  );
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  let groups = [],
    frame,
    last = 0,
    phase = 0,
    held = false;
  function paint() {
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    for (const { x, y, slots, yaw, selected } of groups) {
      for (const t of slots) {
        const angle = t.angle + yaw + phase * t.speed;
        const c = Math.cos(angle),
          s = Math.sin(angle);
        t.x = x + t.radius * c;
        t.y = y + t.radius * s * t.squash;
        if (selected === t.value.pilot) {
          ctx.strokeStyle = "#ffb459";
          const r = Math.max(6, 11 * t.size);
          ctx.strokeRect(
            Math.round(t.x) - r,
            Math.round(t.y) - r,
            2 * r,
            2 * r,
          );
        }
        ctx.save();
        ctx.translate(t.x, t.y);
        ctx.rotate(Math.atan2(c * t.squash, -s));
        ctx.scale(t.size, t.size);
        const hull = hulls[t.value.hull] ?? hulls.kestrel;
        ctx.strokeStyle = "#051b20";
        ctx.lineWidth = 2;
        ctx.stroke(hull);
        ctx.fillStyle = "#79f4d6";
        ctx.fill(hull);
        ctx.fillStyle = "#155462";
        ctx.fillRect(-3, -1, 6, 2);
        ctx.restore();
      }
    }
  }
  function advance(now) {
    frame = undefined;
    if (held || reduced.matches || !groups.length) return;
    if (now - last >= 1000 / 24) {
      phase += Math.min(now - last, 100) / 1000;
      last = now;
      paint();
    }
    frame = requestAnimationFrame(advance);
  }
  function sync() {
    if (frame != null) cancelAnimationFrame(frame);
    last = performance.now();
    advance(last);
  }
  reduced.onchange = sync;
  return {
    manifest(ctx, counts, x, y) {
      ctx.save();
      ctx.font = "600 11px ui-monospace,monospace";
      ctx.textAlign = "left";
      for (const [type, count] of counts) {
        ctx.save();
        ctx.translate(x + 7, y - 4);
        ctx.scale(0.78, 0.78);
        ctx.fillStyle = "#79f4d6";
        ctx.fill(hulls[type] ?? hulls.kestrel);
        ctx.restore();
        ctx.fillStyle = "#c0e8e1";
        ctx.fillText(count, x + 18, y);
        x += 27 + ctx.measureText(count).width;
      }
      ctx.restore();
    },
    set(next) {
      groups = next;
      canvas.hidden = !groups.length;
      if (groups.length) paint();
      if (!groups.length || frame == null) sync();
    },
    hold(value) {
      if (held === value) return;
      held = value;
      sync();
    },
    hit(x, y) {
      let best = Infinity,
        nearest;
      for (const { slots } of groups)
        for (const t of slots) {
          const d = (t.x - x) ** 2 + (t.y - y) ** 2;
          if (d < best && d <= t.r ** 2) {
            best = d;
            nearest = t;
          }
        }
      return nearest;
    },
  };
}
