import { asteroidField } from "./asteroids.mjs";
import { field, blocks, orbit, steeringAction } from "/examples/steering.mjs";
import { arrivalBody } from "/examples/galaxy.mjs";

const mint = "#79f1d0",
  amber = "#ffb263",
  tau = Math.PI * 2;
const el = (id) => document.getElementById(id);
const name = (v) =>
  (v.charAt(0).toUpperCase() + v.slice(1))
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;");
const meters = (n) =>
  n.toLocaleString("en-US", { maximumFractionDigits: 0 }) + " m";
const place = (p) => (typeof p === "string" ? p : "Orbit " + p.Orbit);
const maxHP = (ship) => (["atlas", "excavator"].includes(ship) ? 160 : 100);
const radians = (n) => (n * Math.PI) / 180000;
const training = location.pathname === "/drill";

export function tactical() {
  const drawAsteroids = training ? asteroidField() : null;
  const ui = document.createElement("dialog");
  ui.id = "tactical";
  ui.innerHTML = `
    <div class="t-head"><button id="leave-battle">‹ &nbsp; Back to map</button>
      <strong id="battle-title"></strong><span id="battle-status"></span></div>
    <div class="t-body">
      <div class="t-space"><canvas id="combat-canvas" aria-label="Overhead combat radar"></canvas>
        <div class="t-label" id="range"></div>
        <div class="t-key">Sector · firing arc &nbsp; / &nbsp; Dots · velocity &nbsp; / &nbsp; Dashed ring · avoidance</div>
      </div>
      <div class="t-rail">
        <div class="t-heading">${training ? "Combat practice" : "Tactical view"}</div>
        <div id="hulls"></div>
        <div id="firing"></div>
        <div id="orders" hidden>
          <h3>Flight controls</h3>
          <label for="turn">Turn <output id="turn-value">Straight</output></label>
          <input id="turn" type="range" min="-100" max="100" step="1" value="0">
          <label for="thrust">Thrust <output id="thrust-value">0%</output></label>
          <input id="thrust" type="range" min="0" max="100" step="1" value="0">
          <div class="t-grid"><button id="coast">Coast</button>
          <button id="orbit-demo" aria-pressed="false">Orbit example</button></div>
          <small>Settings repeat each second. Coast keeps your velocity.</small>
          <h3>Weapons</h3>
          <button id="engage">Engage</button>
          <small>Both pilots fire when in range and on bearing. You fly the Kestrel.</small>
          <button id="next-duel" hidden>Next duel</button>
          <small id="order-error" role="status"></small>
        </div>
        <div id="shots"></div>
      </div>
    </div>`;
  document.body.append(ui);
  const canvas = el("combat-canvas"),
    c = canvas.getContext("2d");
  let drillSeed,
    hulls,
    game,
    ships,
    pilot,
    opponent,
    system,
    site,
    frame,
    last = 0,
    at = 0,
    received = 0,
    busy = false;
  const history = new Map(),
    shots = [],
    log = [];
  function clock(ms) {
    if (ms > at) {
      at = ms;
      received = performance.now();
    }
  }
  function event(r) {
    if (!r) return;
    clock(r.at_ms);
    if (!ui.open) return;
    if (r.pilot === pilot && r.outcome?.Err)
      el("order-error").textContent = JSON.stringify(r.outcome.Err);
    if (!r.weapon?.damage || (r.pilot !== pilot && r.weapon.target !== pilot))
      return;
    if (r.weapon.return_damage)
      log.unshift("Return fire · " + r.weapon.return_damage + " damage");
    shots.push({ from: r.pilot, to: r.weapon.target, time: performance.now() });
    log.unshift(
      (r.pilot === pilot ? "Hit" : "Incoming") +
        " · " +
        r.weapon.damage +
        " damage",
    );
    log.length = Math.min(log.length, 4);
    el("shots").textContent = log.join("\n");
  }
  function select(n) {
    pilot = training ? n - (n % 2) : n;
    const p = ships.get(pilot);
    system = game.galaxy.systems.get(p.profile?.system ?? 0);
    site = place(p.place);
    opponent = training
      ? pilot + 1
      : p.profile?.target;
    resetHelm();
    history.clear();
    shots.length = log.length = 0;
    el("shots").textContent = el("order-error").textContent = "";
    el("battle-title").textContent = system.name + "  /  " + site;
    el("orders").hidden = !training;
  }
  function open(n) {
    select(n);
    ui.showModal();
    frame = requestAnimationFrame(draw);
  }
  ui.onclose = () => cancelAnimationFrame(frame);
  el("leave-battle").onclick = () => ui.close();
  function hull(id, p, color) {
    const max = maxHP(p.ship),
      hp = p.docked ? 0 : max - (p.profile?.damage ?? 0);
    const b = p.profile?.flight?.body ?? arrivalBody(id);
    return `<div class="t-hull" style="--ship:${color}"><b>${name(p.ship)} · ${id}</b>
      <span>${hp} / ${max}</span><i><em style="width:${(100 * hp) / max}%"></em></i>
      <small>${p.docked ? "Destroyed" : Math.round(Math.hypot(b.vx, b.vy)) + " m/s · " + Math.round(b.heading / 1000) + "°"}</small></div>`;
  }
  function position(id, b, now, ship = ships.get(id)?.ship) {
    const dt = Math.max(0, now - b.at_ms) / 1000;
    let h = history.get(id);
    if (!h) {
      h = { points: [], angle: radians(b.heading) };
      history.set(id, h);
    }
    const turn = radians(b.heading) - h.angle;
    h.angle += Math.atan2(Math.sin(turn), Math.cos(turn)) * 0.22;
    return { x: b.x + b.vx * dt, y: b.y + b.vy * dt, b, h, id, ship, hull: hulls?.[ship] };
  }
  function line(x, y, u, v, color, dash = []) {
    c.beginPath();
    c.setLineDash(dash);
    c.moveTo(x, y);
    c.lineTo(u, v);
    c.strokeStyle = color;
    c.stroke();
    c.setLineDash([]);
  }
  function draw(time) {
    frame = requestAnimationFrame(draw);
    if (time - last < 30 || !ships) return;
    last = time;
    const w = canvas.clientWidth,
      h = canvas.clientHeight,
      dpr = Math.min(devicePixelRatio, 2);
    if (!w || !h) return;
    if (
      canvas.width !== Math.round(w * dpr) ||
      canvas.height !== Math.round(h * dpr)
    ) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
      c.setTransform(dpr, 0, 0, dpr, 0, 0);
    }
    const p = ships.get(pilot);
    if (!p || !system) {
      ui.close();
      return;
    }
    const intel = system.intelligence;
    const now = Math.max(
      at + Math.max(0, time - received),
      (intel?.lastObserved ?? 0) + (intel?.age ?? 0),
    );
    const here = (v) =>
      !v.docked &&
      (v.profile?.system ?? 0) === system.id &&
      place(v.place) === site;
    const live = here(p) && intel?.live;
    if (!training)
      opponent = p.profile?.target;
    const bodies = new Map();
    for (const [id, loc, ship] of live ? (intel.contacts ?? []) : []) {
      if (place(loc) !== site) continue;
      const body =
        ships.get(id)?.profile?.flight?.body ??
        intel.tracks?.[id]?.[0] ??
        arrivalBody(id);
      bodies.set(id, position(id, body, now, ship));
    }
    for (const id of [pilot, opponent]) {
      const v = ships.get(id);
      if (v && here(v) && !bodies.has(id))
        bodies.set(
          id,
          position(id, v.profile?.flight?.body ?? arrivalBody(id), now),
        );
    }
    for (const id of history.keys()) if (!bodies.has(id)) history.delete(id);
    if (typeof opponent === "string")
      bodies.set(
        opponent,
        position(
          opponent,
          { x: 0, y: 0, vx: 0, vy: 0, heading: 0, at_ms: now },
          now,
        ),
      );
    const a = bodies.get(pilot),
      b = bodies.get(opponent);
    const other = ships.get(opponent);
    const contact = intel?.contacts?.find(([id]) => id === opponent);
    const visible =
      other ??
      (b && contact
        ? {
            ship: contact[2],
            profile: {
              flight: { body: b.b },
              damage: intel.tracks?.[opponent]?.[1] ?? 0,
            },
          }
        : null);
    const ended = training && (!a || !b);
    const dist = a && b ? Math.hypot(a.x - b.x, a.y - b.y) : 0;
    // The largest local hull sets the symbol scale. World distances and
    // avoidance rings still use meters, independent of symbol magnification.
    let largest = 1;
    for (const v of bodies.values())
      largest = Math.max(largest, v.hull?.radius_m ?? 0);
    const span =
      a && b && bodies.size === 2
        ? Math.max(1200, largest * 7, dist * 2.4)
        : Math.max(13500, dist * 1.5),
      scale = Math.min(w, h) / span;
    const cx = a && b ? (a.x + b.x) / 2 : ((a ?? b)?.x ?? 0),
      cy = a && b ? (a.y + b.y) / 2 : ((a ?? b)?.y ?? 0);
    function point(v) {
      return [w / 2 + (v.x - cx) * scale, h / 2 + (v.y - cy) * scale];
    }
    const arc = p.profile?.fitted === "laser" ? Math.PI / 3 : Math.PI / 2;
    const bearing =
      a && b ? Math.atan2(b.y - a.y, b.x - a.x) - radians(a.b.heading) : 0;
    const rocks = drillSeed == null ? [] : field(drillSeed, system.id, now);
    const blocked = a && b && rocks.some((rock) => blocks(rock, a, b));
    const status = !live
      ? "Outside sensor coverage"
      : !b
        ? "No target"
        : blocked
          ? "Asteroid blocking fire"
          : dist > 10000
          ? "Out of range"
          : Math.cos(bearing) + 1e-8 < Math.cos(arc)
            ? "Outside arc"
            : p.profile.weapon_ready_ms > now
              ? "Recharging"
              : "On bearing";
    const set = (key, value) => {
      const node = el(key);
      if (node.textContent !== value) node.textContent = value;
    };
    set(
      "battle-status",
      ended ? "Duel complete" : live ? "Live" : "Signal lost",
    );
    set(
      "range",
      ended
        ? p.docked
          ? "Kestrel lost"
          : "Atlas destroyed"
        : a && b
          ? meters(dist) + "  /  " + status
          : "Pilot " + pilot + "  /  " + status,
    );
    set(
      "firing",
      (p.profile?.fitted === "laser" ? "Laser · 120°" : "Cannon · 180°") +
        "  /  10 km  /  " +
        (p.profile?.target != null ? "Firing enabled" : "Weapons safe"),
    );
    if (
      ui.rendered !== p ||
      ui.other !== other ||
      ui.track !== intel?.lastObserved ||
      ui.opp !== opponent
    ) {
      ui.rendered = p;
      ui.other = other;
      ui.track = intel?.lastObserved;
      ui.opp = opponent;
      el("hulls").innerHTML =
        hull(pilot, p, mint) + (visible ? hull(opponent, visible, amber) : "");
      set("engage", p.profile?.target != null ? "Cease fire" : "Engage");
      for (const btn of ui.querySelectorAll("#orders button, #orders input"))
        btn.disabled = ended;
      el("next-duel").hidden = !ended;
      el("next-duel").disabled = !ships.has(pilot + 2);
      if (ended && !ships.has(pilot + 2))
        set(
          "order-error",
          "Practice complete. Run ./play combat to start again.",
        );
    }
    c.clearRect(0, 0, w, h);
    const grid =
      1000 * scale * 2 ** Math.max(0, Math.ceil(Math.log2(span / 20000)));
    for (let x = (w / 2 - cx * scale) % grid; x < w; x += grid)
      line(x, 0, x, h, "#94bad512");
    for (let y = (h / 2 - cy * scale) % grid; y < h; y += grid)
      line(0, y, w, y, "#94bad512");
    if (a) {
      const [x, y] = point(a);
      c.save();
      c.translate(x, y);
      c.rotate(a.h.angle);
      const g = c.createRadialGradient(0, 0, 0, 0, 0, 10000 * scale);
      g.addColorStop(0, "#61e8c72c");
      g.addColorStop(1, "#61e8c704");
      c.beginPath();
      c.moveTo(0, 0);
      c.arc(0, 0, 10000 * scale, -arc, arc);
      c.closePath();
      c.fillStyle = g;
      c.fill();
      c.strokeStyle = "#76e7cb62";
      c.stroke();
      c.restore();
      c.save();
      c.translate(x, y);
      for (let r = 2000; r <= 10000; r += 2000) {
        c.beginPath();
        c.arc(0, 0, r * scale, 0, tau);
        c.strokeStyle = "#a6d8f124";
        c.stroke();
        c.fillStyle = "#88a2b3";
        c.font = "11px monospace";
        if (scale > 0.018) c.fillText(r / 1000 + " km", r * scale - 30, -6);
      }
      c.restore();
      if (b) line(x, y, ...point(b), blocked ? "#ff9966" : "#f7d5a060", [5, 6]);
    }
    drawAsteroids?.(c, rocks, point, scale);
    for (const v of bodies.values()) {
      const [x, y] = point(v),
        color = v === a ? mint : v === b ? amber : "#94a8ba";
      const trail = v.h.points;
      if (!trail.length || time - trail.at(-1).t > 140)
        trail.push({ x: v.x, y: v.y, t: time });
      if (trail.length > 80) trail.shift();
      for (let i = 1; i < trail.length; i++) {
        c.globalAlpha = (i / trail.length) * 0.6;
        line(...point(trail[i - 1]), ...point(trail[i]), color);
      }
      c.globalAlpha = 1;
      line(x, y, x + v.b.vx * scale * 2, y + v.b.vy * scale * 2, color, [2, 4]);
      c.save();
      c.translate(x, y);
      c.rotate(v.h.angle);
      const heavy = v.ship === "atlas" || v.ship === "excavator";
      const radius = (v.hull?.radius_m ?? 0) * scale;
      const size = v.hull
        ? Math.max(14, 26 * Math.sqrt(v.hull.radius_m / largest), radius)
        : 17;
      if (radius >= 14) {
        c.beginPath();
        c.arc(0, 0, radius, 0, tau);
        c.strokeStyle = color + "66";
        c.stroke();
      }
      const clearance = (v.hull?.avoidance_m ?? 0) * scale;
      if (clearance > size + 2) {
        c.beginPath();
        c.arc(0, 0, clearance, 0, tau);
        c.setLineDash([3, 5]);
        c.strokeStyle = color + "88";
        c.stroke();
        c.setLineDash([]);
      }
      const factor = size / (typeof v.id === "string" ? 17 : heavy ? 22 : 19);
      c.scale(factor, factor);
      c.shadowColor = color;
      c.shadowBlur = 10;
      c.fillStyle = color;
      const shape =
        typeof v.id === "string"
          ? "M0 -17L15 -8V8L0 17L-15 8V-8Z"
          : heavy
            ? "M22 0L11 9L-8 12L-19 8L-15 3L-15 -3L-19 -8L-8 -12L11 -9Z"
            : "M19 0L-13 11L-7 0L-13 -11Z";
      c.fill(new Path2D(shape));
      c.shadowBlur = 0;
      c.fillStyle = "#092334";
      c.fill(new Path2D("M9 0L-6 4L-3 0L-6 -4Z"));
      c.restore();
      c.fillStyle = color;
      c.font = "600 12px system-ui";
      c.textAlign = "center";
      c.fillText(typeof v.id === "string" ? v.id : "Pilot " + v.id, x, y - size - 7);
      c.textAlign = "start";
    }
    while (shots.length && time - shots[0].time > 550) shots.shift();
    for (const shot of shots) {
      const from = bodies.get(shot.from),
        to = bodies.get(shot.to);
      if (!from || !to) continue;
      c.save();
      c.globalAlpha = 1 - (time - shot.time) / 550;
      c.lineWidth = 3;
      c.shadowBlur = 12;
      c.shadowColor = shot.from === pilot ? mint : amber;
      line(...point(from), ...point(to), c.shadowColor);
      c.restore();
    }
  }
  // The drill is a client of the same one-tick controls as player scripts.
  const sent = new Map();
  let demo = false;
  function readHelm() {
    const turn = Number(el("turn").value) / 100;
    const thrust = Number(el("thrust").value) / 100;
    el("turn-value").textContent = turn === 0 ? "Straight" :
      Math.abs(el("turn").value) + "% " + (turn < 0 ? "left" : "right");
    el("thrust-value").textContent = el("thrust").value + "%";
    return { turn, thrust };
  }
  function resetHelm() {
    sent.clear();
    demo = false;
    el("orbit-demo").setAttribute("aria-pressed", "false");
    el("turn").value = el("thrust").value = 0;
    readHelm();
  }
  function sample(id, force = false) {
    if (!training || !ui.open) return;
    const p = ships.get(id), q = ships.get(id === pilot ? opponent : pilot);
    if (!p || !q || p.docked || q.docked || p.paused || !hulls) return;
    const tick = p.profile?.flight?.tick;
    if (!force && (tick == null || sent.get(id) === tick)) return;
    sent.set(id, tick);
    const body = (ship, n) => ship.profile?.flight?.body ?? arrivalBody(n);
    const controls = id === pilot && !demo ? readHelm() :
      orbit(body(p, id), body(q, id === pilot ? opponent : pilot), hulls[p.ship]);
    if (!force && !controls.turn && !controls.thrust) return;
    send(id, [steeringAction(controls)]).catch((error) => {
      el("order-error").textContent = error.message;
    });
  }
  for (const id of ["turn", "thrust"]) {
    el(id).oninput = readHelm;
    el(id).onchange = () => {
      demo = false;
      el("orbit-demo").setAttribute("aria-pressed", "false");
      sample(pilot, true);
    };
  }
  const target = (id) => ({ Frontier: { Target: id } });
  async function send(id, actions) {
    return game.queue(id, crypto.randomUUID(), actions);
  }
  el("orders").onclick = async (e) => {
    if (!training || busy || !e.target.closest("button")) return;
    busy = true;
    try {
      el("order-error").textContent = "";
      if (e.target.id === "next-duel") {
        select(pilot + 2);
        sample(pilot, true);
        sample(opponent, true);
      } else if (e.target.id === "coast") {
        resetHelm();
        sample(pilot, true);
      } else if (e.target.id === "orbit-demo") {
        demo = !demo;
        el("orbit-demo").setAttribute("aria-pressed", String(demo));
        sample(pilot, true);
      } else if (e.target.id === "engage") {
        const firing = ships.get(pilot).profile.target != null;
        await Promise.all([
          send(pilot, [target(firing ? null : opponent)]),
          send(opponent, [target(firing ? null : pilot)]),
        ]);
      }
    } catch (error) {
      el("order-error").textContent = error.message;
    } finally {
      busy = false;
    }
  };
  return {
    open,
    event,
    clock,
    update(client, roster) {
      if (game !== client || !hulls) {
        const catalog = client.galaxy.catalog();
        hulls = catalog?.ships;
        drillSeed = training ? catalog?.drill_seed : null;
      }
      game = client;
      ships = roster;
      if (system) system = game.galaxy.systems.get(system.id);
      if (training && ui.open) {
        sample(pilot);
        sample(opponent);
      }
      if (training && !ui.initialized && ships.size) {
        ui.initialized = true;
        open(
          [...ships.keys()].find(
            (i) =>
              i % 2 === 0 && !ships.get(i).docked && !ships.get(i + 1)?.docked,
          ) ?? 0,
        );
      }
    },
  };
}
