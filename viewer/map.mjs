import { berths, parkingLayer } from "./traffic.mjs";
import { createSkybox } from "./skybox.mjs";
import { orbitalRenderer, starRadius } from "./orbit.mjs";

// Approximate which lanes carry long routes using evenly sampled origins.
// Count downstream destinations in reverse BFS order, once per chart.
function rankLanes(stars) {
  const n = stars.length,
    samples = Math.min(n, 32);
  const edges = [],
    keys = new Map(),
    parent = new Int32Array(n),
    order = new Uint32Array(n),
    flow = new Uint32Array(n);
  const key = (a, b) => Math.min(a, b) * n + Math.max(a, b);
  for (const { id: a, lanes } of stars)
    for (const b of lanes)
      if (a < b) {
        const edge = { a, b, score: 0 };
        keys.set(key(a, b), edge);
        edges.push(edge);
      }
  for (let i = 0; i < samples; i++) {
    const source = Math.floor(((i + 0.5) * n) / samples);
    parent.fill(-1);
    flow.fill(1);
    order[0] = source;
    parent[source] = source;
    let count = 1;
    for (let j = 0; j < count; j++) {
      const a = order[j];
      for (const b of stars[a].lanes)
        if (parent[b] < 0) {
          parent[b] = a;
          order[count++] = b;
        }
    }
    for (let j = count - 1; j > 0; j--) {
      const a = order[j],
        b = parent[a];
      flow[b] += flow[a];
      keys.get(key(a, b)).score += flow[a];
    }
  }
  edges.sort((a, b) => b.score - a.score);
  const degree = new Uint8Array(n);
  const groups = [[], [], []];
  edges.forEach((edge, i) => {
    const level = i < edges.length * 0.19 ? 0 : i < edges.length * 0.5 ? 1 : 2;
    groups[level].push(edge);
    if (!level) {
      degree[edge.a]++;
      degree[edge.b]++;
    }
  });
  return { groups, degree };
}

// Both charts use two plane axes and a height. The orbital shader uses
// (x, height, y), while the galaxy chart stores (x, y, height).
export function planeCamera(X, Y, radius, yaw, angle, distance, origin) {
  const cs = Math.cos(yaw),
    sn = Math.sin(yaw);
  const tilt = Math.sin(angle),
    up = Math.cos(angle);
  const perspective = up / distance;
  function range(x, y) {
    return 1 - perspective * ((x - origin.x) * sn + (y - origin.y) * cs);
  }
  function project(x, y, z = 0) {
    x -= origin.x;
    y -= origin.y;
    const along = x * sn + y * cs;
    const depth = 1 / (1 - (up * along + tilt * z) / distance);
    return {
      x: X + radius * (x * cs - y * sn) * depth,
      y: Y + radius * (tilt * along - up * z) * depth,
      depth,
    };
  }
  // Intersect a cursor ray with the plane at height z. At shallow pitch,
  // extend the tangent beyond the visible disk instead of crossing infinity.
  function offset(x, y, z = 0) {
    const v = (y - Y) / radius;
    const denom = tilt + v * perspective;
    const floor = tilt / (1 + 2 * perspective);
    const safe = Math.max(floor, denom);
    const along = (v * (1 - (tilt * z) / distance) + up * z) / safe;
    const across = (((x - X) / radius) * (tilt - z / distance)) / safe;
    return { x: across * cs + along * sn, y: along * cs - across * sn };
  }
  return { X, Y, radius, yaw, angle, distance, origin, range, project, offset };
}

// All geometry is schematic. Positions come from the chart and committed ship locations.
export function createMap(canvas, select) {
  const ctx = canvas.getContext("2d"),
    tau = 2 * Math.PI;
  let w = 0,
    h = 0,
    scale = 1,
    origin = { x: 0, y: 0 },
    drag,
    chart,
    hover,
    scene,
    targets = [],
    flat = false;
  // Let the compositor stack WebGL between the sky and the HUD. Copying
  // the GL framebuffer to Canvas2D forces a GPU readback on each drag.
  const space = document.createElement("canvas"),
    surface = document.createElement("canvas");
  const backdrop = space.getContext("2d");
  const render = orbitalRenderer(surface);
  const traffic = document.createElement("canvas");
  const parking = parkingLayer(traffic);
  canvas.before(space, surface, traffic);
  let lastView, frame;
  let yaw = 0,
    elevation = 0.61;
  const hint = document.querySelector("#camera");
  const label = document.querySelector("#tip");
  function circle(x, y, r, color) {
    ctx.beginPath();
    ctx.arc(x, y, r, 0, tau);
    ctx.fillStyle = color;
    ctx.fill();
  }
  function glow(x, y, r, color) {
    const g = ctx.createRadialGradient(x, y, 0, x, y, r);
    g.addColorStop(0, color);
    g.addColorStop(1, color.slice(0, 7) + "00");
    circle(x, y, r, g);
  }
  // The cubemap sits at infinity. Only the camera basis and field of view
  // affect it, so panning across the chart never drags the sky along.
  const skybox = document.createElement("canvas");
  space.before(skybox);
  const drawSky = createSkybox(skybox);
  function sky(angle, focal) {
    backdrop.clearRect(0, 0, w, h);
    skybox.hidden = scene.galaxy && flat;
    if (!skybox.hidden) drawSky?.(w, h, yaw, angle, focal);
  }
  function camera() {
    const galaxy = scene.galaxy,
      overhead = galaxy && flat;
    const radius =
      scale *
      (overhead
        ? Math.min(w * 0.47, (h * 0.43 * chart.extent) / chart.height)
        : galaxy
          ? Math.min(w * 0.446, h * 0.47)
          : Math.min(w * 0.428, h * 0.55));
    return planeCamera(
      w * 0.49,
      h * 0.51,
      radius,
      yaw,
      overhead ? Math.PI / 2 : elevation,
      overhead ? Infinity : galaxy ? 3.6 : 3.55,
      origin,
    );
  }
  function anchor(point, offset) {
    const x = point.x - offset.x,
      y = point.y - offset.y;
    // Keep the chart in reach and the camera clear of the near plane.
    const limit = Math.max(1, Math.hypot(x, y) / 1.45);
    origin = { x: x / limit, y: y / limit };
  }
  // Paint once per camera change on the cached grid layer. The shadow
  // stays round while the accretion disk tilts with the galactic plane.
  function blackHole(c, center, radius, angle) {
    c.save();
    c.translate(center.x, center.y);
    c.scale(radius, radius);
    const halo = c.createRadialGradient(0, 0, 0.25, 0, 0, 1.4);
    halo.addColorStop(0, "#ffb95294");
    halo.addColorStop(0.42, "#e55c202c");
    halo.addColorStop(1, "#ef661100");
    c.fillStyle = halo;
    c.fillRect(-1.4, -1.4, 2.8, 2.8);
    const tilt = Math.sin(angle);
    const shadow = Math.min(0.38, tilt * 0.79);
    c.save();
    c.scale(1, tilt);
    const disk = c.createRadialGradient(0, 0, shadow, 0, 0, 1);
    disk.addColorStop(0, "#fffbd8");
    disk.addColorStop(0.12, "#ffcb72");
    disk.addColorStop(0.4, "#f4772ead");
    disk.addColorStop(1, "#d6481400");
    c.fillStyle = disk;
    c.fillRect(-1, -1, 2, 2);
    for (let i = 0; i < 60; i++) {
      const r = 0.4 + i * 0.01, start = i * 2.4;
      c.beginPath();
      c.arc(0, 0, r, start, start + 1.8 + Math.sin(i));
      c.lineWidth = 0.009;
      c.globalAlpha = (1 - r) * 0.9;
      c.strokeStyle = i % 3 ? "#ffeebd" : "#5f1d10";
      c.stroke();
    }
    c.restore();
    const rim = c.createRadialGradient(0, 0, shadow, 0, 0, shadow * 1.55);
    rim.addColorStop(0, "#fffde7");
    rim.addColorStop(0.16, "#ffd48a");
    rim.addColorStop(1, "#ff863200");
    c.fillStyle = rim;
    c.fillRect(-1, -1, 2, 2);
    c.beginPath();
    c.arc(0, 0, shadow, 0, tau);
    c.fillStyle = "#010208";
    c.fill();
    c.restore();
  }
  function galaxyView(chart) {
    const { stars, extent } = chart;
    const { radius, angle, project, range } = camera();
    const key = [w, h, origin.x, origin.y, radius, yaw, angle].join("/");
    if (chart.view?.key === key && lastView === chart.view)
      return chart.view.points;
    sky(angle, Math.min(radius * 3.6, Math.max(w, h) * 1.95));
    const c = backdrop;
    c.save();
    const grid = c.createLinearGradient(0, 0, 0, h);
    grid.addColorStop(0, "#285b6c08");
    grid.addColorStop(0.55, "#37829a54");
    grid.addColorStop(1, "#37829a30");
    c.strokeStyle = grid;
    c.lineWidth = 1;
    c.beginPath();
    // Clip lines to the near plane before projection.
    function stroke(a, b) {
      let da = range(...a),
        db = range(...b);
      if (da < 0.2 && db < 0.2) return;
      const cut = (da - 0.2) / (da - db);
      const clip = () => [
        a[0] + (b[0] - a[0]) * cut,
        a[1] + (b[1] - a[1]) * cut,
      ];
      if (da < 0.2) a = clip();
      else if (db < 0.2) b = clip();
      const start = project(...a),
        end = project(...b);
      c.moveTo(start.x, start.y);
      c.lineTo(end.x, end.y);
    }
    const step = 0.4 / 2 ** Math.floor(Math.log2(scale));
    const edge = 6;
    for (let i = -Math.floor(edge / step); i <= edge / step; i++) {
      stroke([i * step, -edge], [i * step, edge]);
      stroke([-edge, i * step], [edge, i * step]);
    }
    c.stroke();
    c.restore();
    const center = project(0, 0);
    const disk = radius * center.depth * chart.inner / extent * 0.79;
    blackHole(c, center, disk, angle);
    chart.hole = { ...center, r: disk * 0.5, value: {}, label: "Central black hole · no passage" };
    const points = stars.map((sys) => ({
      sys,
      ...project(sys.x / extent, sys.y / extent, sys.z / extent),
    }));
    lastView = chart.view = { key, points };
    return points;
  }
  function line(x, y, X, Y, color) {
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(X, Y);
    ctx.strokeStyle = color;
    ctx.stroke();
  }
  function ring(x, y, a, b, color, rot = 0) {
    ctx.beginPath();
    ctx.ellipse(x, y, a, b, rot, 0, tau);
    ctx.strokeStyle = color;
    ctx.stroke();
  }
  function text(s, x, y, color = "#c2cfe3", size = 12) {
    ctx.font = "500 " + size + "px system-ui";
    ctx.fillStyle = color;
    ctx.textAlign = "center";
    ctx.shadowBlur = 5;
    ctx.shadowColor = "#000";
    ctx.fillText(s, x, y);
    ctx.shadowBlur = 0;
  }
  function mark(x, y, r, color) {
    for (const a of [1, -1])
      for (const b of [1, -1]) {
        line(x + a * r, y + b * r, x + a * (r - 6), y + b * r, color);
        line(x + a * r, y + b * r, x + a * r, y + b * (r - 6), color);
      }
  }
  function draw() {
    if (!w || !h || !scene) return;
    const { system: s, galaxy, systems, pilots, focus } = scene;
    targets = [];
    ctx.clearRect(0, 0, w, h);
    surface.hidden = galaxy;
    const mode = document.querySelector("#projection");
    mode.hidden = !galaxy;
    hint.hidden = galaxy && flat;
    if (galaxy) {
      parking.set([]);
      hint.textContent = "Shift + drag to orbit";
      mode.textContent = flat ? "3D" : "2D";
      mode.title = flat ? "Switch to perspective" : "Switch to overhead chart";
      if (chart?.origin !== s) {
        const stars = Array.from(systems);
        const prev = new Int32Array(stars.length).fill(-1),
          hops = new Int32Array(stars.length);
        const queue = [s.id];
        prev[s.id] = s.id;
        let extent = 1,
          height = 1;
        for (let j = 0; j < queue.length; j++) {
          const star = stars[queue[j]];
          height = Math.max(height, Math.abs(star.y));
          extent = Math.max(extent, Math.hypot(star.x, star.y));
          for (const to of star.lanes)
            if (prev[to] < 0) {
              prev[to] = star.id;
              hops[to] = hops[star.id] + 1;
              queue.push(to);
            }
        }
        const ranks =
          chart?.stars[0] === stars[0] ? chart.ranks : rankLanes(stars);
        chart = {
          origin: s,
          stars,
          prev,
          hops,
          extent: extent * 1.045,
          inner: Math.hypot(stars[0].x, stars[0].y),
          height,
          ranks,
        };
      }
      const { prev, hops } = chart;
      const points = galaxyView(chart);
      targets.push(chart.hole);
      const detail = Math.min(1, Math.max(0, (scale - 1) / 1.25));
      const { groups, degree } = chart.ranks;
      for (const level of [2, 1, 0]) {
        ctx.beginPath();
        for (const { a, b } of groups[level]) {
          ctx.moveTo(points[a].x, points[a].y);
          ctx.lineTo(points[b].x, points[b].y);
        }
        ctx.lineWidth = level === 0 ? 1.15 : 1;
        ctx.globalAlpha =
          [0.45, 0.14, 0.03][level] + detail * [0.22, 0.35, 0.38][level];
        ctx.strokeStyle = "#97bed4";
        ctx.stroke();
      }
      ctx.globalAlpha = 1;
      ctx.lineWidth = 1;
      const neighborhood = points[hover] ?? points[s.id];
      for (const id of neighborhood.sys.lanes) {
        const to = points[id];
        line(neighborhood.x, neighborhood.y, to.x, to.y, "#b4e5ffb0");
      }
      if (hover != null && points[hover]) {
        ctx.lineWidth = 2;
        for (let i = hover; prev[i] >= 0 && i !== s.id; i = prev[i]) {
          const a = points[i],
            b = points[prev[i]];
          line(a.x, a.y, b.x, b.y, "#ffb459");
        }
        ctx.lineWidth = 1;
      }
      const names = [];
      const size = Math.min(
        3.6,
        Math.max(0.65, Math.min(w, h) * 0.0015 * scale ** 0.6),
      );
      for (const { x, y, sys, depth } of points) {
        if (x < 0 || y < 0 || x > w || y > h) continue;
        const active = sys.id === s.id,
          occupied = pilots.has(sys.id);
        const color = occupied ? "#72ffe0" : sys.core ? "#ffbf69" : "#b8cede";
        const junction = degree[sys.id] >= 3;
        const prominent =
          active ||
          occupied ||
          junction ||
          hover === sys.id ||
          neighborhood.sys.lanes.includes(sys.id);
        const weight = prominent
          ? 1
          : sys.core
            ? 0.82
            : degree[sys.id]
              ? 0.78
              : 0.45;
        ctx.globalAlpha = weight + (1 - weight) * detail;
        circle(
          x,
          y,
          active || occupied
            ? size + 1
            : junction
              ? (size + 0.9) * depth
              : size * depth * (0.82 + 0.4 * ctx.globalAlpha),
          color,
        );
        ctx.globalAlpha = 1;
        if (active || occupied) {
          glow(x, y, 14, color + "88");
          mark(x, y, 9, color);
        }
        if (active || occupied || (junction && scale > 2) || scale > 5)
          names.push({
            x,
            y,
            sys,
            color,
            priority: active ? 2 : occupied ? 1 : 0,
          });
        const n = hops[sys.id];
        targets.push({
          x,
          y,
          r: Math.max(5, size * 2.5),
          value: sys,
          label:
            sys.name +
            " · " +
            sys.specialty +
            " · " +
            n +
            (n === 1 ? " jump" : " jumps") +
            " from " +
            s.name,
        });
      }
      // Reserve label rectangles in priority order at intermediate zoom.
      const placed = [];
      for (const { x, y, sys, color } of names.sort(
        (a, b) => b.priority - a.priority,
      )) {
        const half = sys.name.length * 3.6 + 5;
        if (
          y < 28 ||
          x < half ||
          x + half > w ||
          (y < 123 && (x - half < 215 || x + half > w - 220)) ||
          (y > h - 60 && (x - half < 180 || x + half > w - 270))
        )
          continue;
        if (
          placed.some(
            (p) => Math.abs(x - p.x) < half + p.half && Math.abs(y - p.y) < 16,
          )
        )
          continue;
        text(sys.name, x, y - 13, color, 11);
        placed.push({ x, y, half });
      }
      return;
    }
    function target(p, x, y, r) {
      targets.push({ x, y, r: Math.max(15, r + 5), label: p.name, value: p });
      if (focus === p.id) mark(x, y, r + 7, "#ffb759");
    }
    if (!render) {
      hint.classList.add("unavailable");
      hint.textContent = "WebGL 2 is required for the system view";
      return;
    }
    hint.textContent =
      "Orbit " +
      Math.round((elevation * 180) / Math.PI) +
      "°   /   Shift + drag to pan";
    const view = camera(),
      R = view.radius;
    const { x: X, y: Y, depth } = view.project(0, 0);
    const r = starRadius * R * depth;
    const key = [s.id, w, h, origin.x, origin.y, R, yaw, elevation].join("/");
    if (lastView?.key !== key || lastView.system !== s) {
      sky(elevation, Math.min(R * 3.55, Math.max(w, h) * 1.95));
      const halo = backdrop.createRadialGradient(X, Y, 0, X, Y, r * 6);
      for (const [f, color] of [
        [0, "#fff4b9"],
        [0.16, "#ffac48"],
        [0.24, "#ff8e3680"],
        [0.48, "#ff8e3622"],
        [1, "#ff8e3600"],
      ])
        halo.addColorStop(f, color);
      backdrop.fillStyle = halo;
      backdrop.fillRect(0, 0, w, h);
      lastView = {
        key,
        system: s,
        result: render(ctx, { w, h, view, system: s }),
      };
    }
    const result = lastView.result;
    const project = result.project;
    for (const [p, x, y, radius] of result.markers) {
      if (p !== s) {
        target(p, x, y, radius);
        if (radius < 1.8)
          circle(x, y, 1.8, s.moons.includes(p) ? "#aabbaecc" : "#d2e6f4");
      }
      if (
        p === s ||
        focus === p.id ||
        (s.moons.includes(p)
          ? scale > 1.65
          : w > 500 || scale > 1.3 || radius > 11)
      )
        text(
          p.name,
          x,
          y + radius + (w > 500 ? 17 : 13),
          p === s ? "#ffdaa5" : "#b0c1cc",
          w > 500 ? 12 : 10,
        );
    }
    const parkingGroups = [], labels = [];
    const sites = s.pois.filter(p => p.place.Orbit == null).map(p =>
      [p, ...project([p.position.x / 1000, 0, p.position.y / 1000])]);
    for (const [, x, y] of sites)
      labels.push({left: x - 12, right: x + 12, top: y - 12, bottom: y + 12});
    sites.forEach(([p, x, y]) => {
      const col = p.kind === "belt" ? "#ffb759" : p.dockable ? "#87cafa" : "#aabbae";
      glow(x, y, 26, col + "77");
      ctx.save();
      ctx.translate(x, y);
      ctx.rotate(Math.PI / 4);
      ctx.fillStyle = "#0d151a";
      ctx.fillRect(-6, -6, 12, 12);
      ctx.strokeStyle = col;
      ctx.strokeRect(-6, -6, 12, 12);
      ctx.fillStyle = col;
      ctx.fillRect(-3, -3, 6, 6);
      ctx.restore();
      target(p, x, y, 10);
      const docked = scene.parked.get(p.id);
      let reach = 14;
      if (docked) {
        const slots = berths(docked, scale, elevation);
        const outer = slots.at(-1);
        const margin = outer.radius + 16;
        if (x >= -margin && x <= w + margin && y >= -margin && y <= h + margin)
          parkingGroups.push({ x, y, slots, yaw, selected: scene.selected });
        reach = outer.radius * outer.squash;
        for (let k = 0; k < slots.length; k++) {
          const slot = slots[k];
          if (k && slot.radius === slots[k - 1].radius) continue;
          ring(x, y, slot.radius, slot.radius * slot.squash, "#7ae9d226");
        }
      }
      // A short leader leaves the actual station and each parked hull visible.
      const counts = new Map();
      for (const ship of docked ?? [])
        counts.set(ship.hull, 1 + (counts.get(ship.hull) ?? 0));
      const width = Math.max(
        102,
        10 +
          counts.size * 28 +
          [...counts.values()].reduce((n, v) => n + 7 * String(v).length, 0),
      );
      const height = docked ? 42 : 23;
      const side = x < w / 2 ? -1 : 1;
      const left = Math.max(
        6,
        Math.min(w - width - 6, x + (side < 0 ? -width - 26 : 26)),
      );
      if (x < 0 || x > w || y < 0 || y > h) return;
      // Keep separate click targets for docks sharing a parent.
      const gap = reach + 18;
      let top = y + gap;
      for (let row = 0; row <= labels.length; row++) {
        const dy = gap + row * (height + 6);
        const free = [y + dy, y - dy - height].find(t =>
          t > 6 && t + height < h - 6 && labels.every(b =>
            left > b.right + 4 || left + width + 4 < b.left ||
            t > b.bottom + 4 || t + height + 4 < b.top));
        if (free !== undefined) {
          top = free;
          break;
        }
      }
      labels.push({left, top, right: left + width, bottom: top + height});
      const below = top > y;
      const summary = [...counts]
        .map(([type, n]) => n + " × " + type)
        .join(" · ");
      targets.push({
        x: left + width / 2,
        y: top + height / 2,
        width,
        height,
        value: p,
        label: summary || p.name,
      });
      const end = below ? top : top + height;
      const attach = Math.max(left, Math.min(left + width, x));
      line(x, y + (below ? 10 : -10), attach, end, col + "87");
      ctx.fillStyle = "#08131cee";
      ctx.fillRect(left, top, width, height);
      ctx.fillStyle = col;
      ctx.fillRect(left, top, 2, height);
      ctx.textAlign = "left";
      ctx.font = "600 11px system-ui";
      ctx.fillText(
        p.name.replace(s.name + " ", "").toUpperCase(),
        left + 9,
        top + 15,
        width - 16,
      );
      if (docked) parking.manifest(ctx, counts, left + 9, top + 34);
    });
    parking.set(parkingGroups);
    ctx.setLineDash([5, 5]);
    for (const [origin, destination] of scene.routes) {
      const from = targets.find((t) => t.value.id === origin),
        to = targets.find((t) => t.value.id === destination);
      if (from && to) {
        line(from.x + 17, from.y - 24, to.x, to.y, "#7cffe0bf");
        ring(to.x, to.y, 15, 15, "#80eddb");
      }
    }
    ctx.setLineDash([]);
    const ships = pilots.get(s.id) ?? new Map();
    for (const [id, count] of ships) {
      const pt = targets.find((t) => t.value.id === id);
      if (!pt) continue;
      const x = pt.x + 17,
        y = pt.y - 24;
      glow(x, y, 19, "#55ffcf60");
      ctx.beginPath();
      ctx.moveTo(x, y - 8);
      ctx.lineTo(x + 6, y + 6);
      ctx.lineTo(x, y + 3);
      ctx.lineTo(x - 6, y + 6);
      ctx.closePath();
      ctx.fillStyle = "#72ffe0";
      ctx.fill();
      text("×" + count, x + 18, y + 4, "#80ffdc", 12);
    }
  }
  function resize() {
    const d = Math.min(devicePixelRatio, 2);
    w = canvas.clientWidth;
    h = canvas.clientHeight;
    canvas.width = w * d;
    canvas.height = h * d;
    ctx.setTransform(d, 0, 0, d, 0, 0);
    traffic.width = canvas.width;
    traffic.height = canvas.height;
    traffic.getContext("2d").setTransform(d, 0, 0, d, 0, 0);
    space.width = w;
    space.height = h;
    lastView = null;

    draw();
  }
  new ResizeObserver(resize).observe(canvas);
  function zoom(f, x = w / 2, y = h / 2) {
    const next = Math.max(0.5, Math.min(scene?.galaxy ? 32 : 24, scale * f));
    if (next !== scale && w && h) {
      const before = camera().offset(x, y);
      scale = next;
      anchor(
        { x: origin.x + before.x, y: origin.y + before.y },
        camera().offset(x, y),
      );
    }
    document.querySelector("#reset").textContent =
      Math.round(scale * 100) + "%";
    draw();
  }
  let galaxyCamera;
  function reset(saved) {
    drag = null;
    parking.hold(false);
    hover = undefined;
    label.hidden = true;
    yaw = saved?.yaw ?? 0;
    elevation = saved?.elevation ?? (scene?.galaxy ? 0.78 : 0.73);
    scale = saved?.scale ?? 1;
    origin = saved?.origin ?? { x: 0, y: 0 };
    zoom(1, 0, 0);
  }
  function hit(e) {
    let best = Infinity,
      nearest;
    for (const t of targets) {
      if (t.width) {
        if (
          Math.abs(t.x - e.offsetX) <= t.width / 2 &&
          Math.abs(t.y - e.offsetY) <= t.height / 2
        )
          return t;
        continue;
      }
      const d = (t.x - e.offsetX) ** 2 + (t.y - e.offsetY) ** 2;
      if (d <= t.r * t.r && d < best) {
        nearest = t;
        best = d;
      }
    }
    return parking.hit(e.offsetX, e.offsetY) ?? nearest;
  }
  canvas.oncontextmenu = (e) => e.preventDefault();
  canvas.onwheel = (e) => {
    e.preventDefault();
    if (drag) return;
    zoom(Math.exp(-e.deltaY * 0.001), e.offsetX, e.offsetY);
  };
  canvas.onpointerdown = (e) => {
    if (drag || (e.button !== 0 && e.button !== 2)) return;
    hover = undefined;
    canvas.setPointerCapture(e.pointerId);
    const orbit = scene?.galaxy
      ? !flat && (e.shiftKey || e.button === 2)
      : render && !e.shiftKey && e.button === 0;
    let pivot;
    if (orbit && scene.galaxy) {
      let best = Infinity;
      for (const point of chart.view.points) {
        const d = (point.x - w / 2) ** 2 + (point.y - h / 2) ** 2;
        if (d < best) {
          best = d;
          pivot = point;
        }
      }
    }
    const start = camera().offset(e.offsetX, e.offsetY);
    drag = {
      point: { x: origin.x + start.x, y: origin.y + start.y },
      id: e.pointerId,
      x: e.clientX,
      y: e.clientY,
      yaw,
      elevation,
      orbit,
      pivot,
      select: e.button === 0 && !e.shiftKey,
      moved: false,
    };
    label.hidden = true;
  };
  canvas.onpointermove = (e) => {
    if (drag) {
      if (e.pointerId !== drag.id) return;
      const x = e.clientX - drag.x,
        y = e.clientY - drag.y;
      if (!drag.moved && Math.hypot(x, y) < 5) return;
      drag.moved = true;
      parking.hold(false);
      if (drag.orbit) {
        yaw = drag.yaw - x * 0.006;
        elevation = Math.min(
          1.57,
          Math.max(scene?.galaxy ? 0.29 : 0.06, drag.elevation + y * 0.005),
        );
        if (drag.pivot) {
          const { sys, x, y } = drag.pivot;
          const { extent } = chart;
          anchor(
            { x: sys.x / extent, y: sys.y / extent },
            camera().offset(x, y, sys.z / extent),
          );
        }
      } else {
        anchor(drag.point, camera().offset(e.offsetX, e.offsetY));
      }
      frame ??= requestAnimationFrame(() => {
        frame = null;
        draw();
      });
      return;
    }
    const pt = hit(e);
    if (scene?.galaxy && hover !== pt?.value.id) {
      hover = pt?.value.id;
      draw();
    }
    parking.hold(pt?.value.pilot !== undefined);
    label.hidden = !pt;
    canvas.style.cursor = pt === chart?.hole && pt ? "help" : pt ? "pointer" : "grab";
    if (pt) {
      label.textContent = pt.label;
      label.style.left =
        Math.max(0, Math.min(w - label.offsetWidth - 4, pt.x + 12)) + "px";
      label.style.top = Math.max(0, pt.y - 35) + "px";
    }
  };
  canvas.onpointerleave = () => {
    parking.hold(false);
    label.hidden = true;
    if (hover != null) {
      hover = undefined;
      draw();
    }
  };
  canvas.onpointercancel = canvas.onlostpointercapture = (e) => {
    if (drag?.id === e.pointerId) drag = null;
  };
  canvas.onpointerup = (e) => {
    if (drag?.id !== e.pointerId) return;
    // Apply the last sample while the orbit pivot is still available.
    if (frame != null) {
      cancelAnimationFrame(frame);
      frame = null;
      draw();
    }
    const click =
      drag.select &&
      !drag.moved &&
      e.button === 0 &&
      Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < 5;
    drag = null;
    if (click) {
      const pt = hit(e);
      if (pt && pt !== chart?.hole) select(pt.value);
    }
  };
  document.querySelector("#projection").onclick = () => {
    flat = !flat;
    reset();
  };
  document.querySelector("#in").onclick = () => zoom(1.3);
  document.querySelector("#out").onclick = () => zoom(1 / 1.3);
  document.querySelector("#reset").onclick = () => reset();
  return (value, recenter) => {
    if (scene?.galaxy && !value.galaxy)
      galaxyCamera = { yaw, elevation, scale, origin };
    scene = value;
    if (recenter) reset(scene.galaxy ? galaxyCamera : undefined);
    else draw();
  };
}
