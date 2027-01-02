// A short screen-space pass, independent of camera motion and simulation time.
// Each new pass enters from the opposite edge with a different trajectory.
export function pass(index, seconds, w, h) {
  const progress = seconds / (17 + index * 2) + (index + 0.5) / 5;
  const lap = Math.floor(progress);
  const t = progress - lap;
  const radius = [23, 13, 18, 29, 16][index] * Math.min(1, Math.min(w, h) / 440);
  const margin = radius + 2;
  const vertical = index === 1 || index === 4;
  const along = vertical ? h : w;
  const across = vertical ? w : h;
  const u = (index % 2 ? 1 - t : t) * (along + 2 * margin) - margin;
  const phase = 2.4 * lap + index * 4.1;
  const v = across * (0.5 + 0.37 * Math.sin(phase + 1) + (t - 0.5) * 0.21 * Math.cos(phase));
  return { x: vertical ? v : u, y: vertical ? u : v, radius };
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
  const rocks = Array.from({ length: 5 }, stone);
  return (ctx, time, w, h) => {
    rocks.forEach((tile, i) => {
      const { x, y, radius } = pass(i, time / 1000, w, h);
      ctx.save();
      ctx.translate(x, y);
      ctx.rotate(time * (i % 2 ? -0.00017 : 0.00012) + i);
      ctx.drawImage(tile, -radius, -radius, 2 * radius, 2 * radius);
      ctx.restore();
    });
  };
}
