// Same spawn slots as flight/asteroids.rs. A time jump or reconnect only
// needs the last eight slots, regardless of how long the drill has run.
export function field(seed, system, now) {
  const rocks = [];
  const slot = Math.floor(now / 4000);
  for (let i = slot - 7; i <= slot; i++) {
    let state = seed ^ Math.imul(system, 2654435761) ^ Math.imul(i, 2246822519);
    function draw(n) {
      state = Math.imul(state, 1664525) + 1013904223;
      return (state >>> 8) % n;
    }
    const age = now - i * 4000 - draw(2500);
    const duration = 19000 + draw(7001);
    if (age < 0 || age >= duration) continue;
    const edge = draw(4), radius = 300 + draw(351);
    const start = draw(9201) - 4600, end = draw(9201) - 4600;
    const origin = edge % 2 ? 7600 : -7600;
    const u = origin * (1 - 2 * age / duration);
    const v = start + (end - start) * age / duration;
    rocks.push({ x: edge < 2 ? u : v, y: edge < 2 ? v : u, radius, age, id: i });
  }
  return rocks;
}

export function blocks(rock, a, b) {
  const x = rock.x - a.x, y = rock.y - a.y;
  const dx = b.x - a.x, dy = b.y - a.y;
  const t = Math.max(0, Math.min(1, (x * dx + y * dy) / Math.max(1, dx * dx + dy * dy)));
  return Math.hypot(x - t * dx, y - t * dy) <= rock.radius;
}

// Bake each irregular silhouette and its two rings of stone facets once.
function stone() {
  const tile = document.createElement("canvas");
  tile.width = tile.height = 128;
  const ctx = tile.getContext("2d");
  ctx.translate(64, 64);
  const ring = (size, offset) => Array.from({ length: 12 }, (_, i) => {
    const a = (i + offset) * Math.PI / 6;
    const r = size * (0.72 + Math.random() * 0.28);
    return [Math.cos(a) * r, Math.sin(a) * r * 0.84];
  });
  const outer = ring(62, 0), inner = ring(34, 0.5);
  function facet(a, b, c) {
    const light = 35 - (a[0] + a[1] + b[0] + b[1] + c[0] + c[1]) / 9 + Math.random() * 13;
    ctx.fillStyle = ctx.strokeStyle = `hsl(26 9% ${light}%)`;
    ctx.beginPath();
    ctx.moveTo(...a);
    ctx.lineTo(...b);
    ctx.lineTo(...c);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
  }
  for (let i = 0; i < outer.length; i++) {
    const j = (i + 1) % outer.length;
    facet(outer[i], outer[j], inner[i]);
    facet(inner[i], outer[j], inner[j]);
    facet(inner[i], inner[j], [-6, -8]);
  }
  return tile;
}

export function asteroidField() {
  const tiles = Array.from({ length: 8 }, stone);
  return (ctx, rocks, point, scale) => {
    for (const rock of rocks) {
      const [x, y] = point(rock);
      const r = rock.radius * scale;
      ctx.save();
      ctx.translate(x, y);
      ctx.rotate(rock.age * (rock.id % 2 ? -0.00017 : 0.00012) + rock.id);
      ctx.beginPath();
      ctx.arc(0, 0, r, 0, Math.PI * 2);
      ctx.fillStyle = "#3a3530";
      ctx.fill();
      ctx.strokeStyle = "#d7c7a599";
      ctx.stroke();
      ctx.drawImage(tiles[rock.id & 7], -r, -r, 2 * r, 2 * r);
      ctx.restore();
    }
  };
}
