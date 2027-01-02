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
