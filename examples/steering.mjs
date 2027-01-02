// Same spawn slots as flight/asteroids.rs. A time jump or reconnect only
// needs the last eight slots, regardless of how long the drill has run.
export function field(seed, system, now) {
  if (seed == null) return [];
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
    const du = -2000 * origin / duration, dv = 1000 * (end - start) / duration;
    rocks.push({ vx: edge < 2 ? du : dv, vy: edge < 2 ? dv : du, x: edge < 2 ? u : v, y: edge < 2 ? v : u, radius, age, id: i });
  }
  return rocks;
}

export function blocks(rock, a, b) {
  const x = rock.x - a.x, y = rock.y - a.y;
  const dx = b.x - a.x, dy = b.y - a.y;
  const t = Math.max(0, Math.min(1, (x * dx + y * dy) / Math.max(1, dx * dx + dy * dy)));
  return Math.hypot(x - t * dx, y - t * dy) <= rock.radius;
}

// Use this builder with queue_many for an entire fleet.
export function steeringAction(controls) {
  const { turn, thrust } = controls;
  if (!Number.isFinite(turn) || Math.abs(turn) > 1 ||
      !Number.isFinite(thrust) || thrust < 0 || thrust > 1 ||
      Object.keys(controls).length !== 2)
    throw new RangeError("Invalid steering: expected turn [-1,1] and thrust [0,1]");
  return { Frontier: { Steer: { turn, thrust } } };
}

// Example player policies. Both produce one ordinary input, with no special
// server behavior. Positions are meters, velocities m/s, heading millidegrees.
function drive(me, hull, vx, vy, bearing) {
  const agility = Math.max(0.3, Math.min(1, Math.sqrt(80 / hull.mass_t)));
  const ax = vx - me.vx, ay = vy - me.vy;
  const demand = Math.hypot(ax, ay);
  const desired = demand < 10 ? bearing : Math.atan2(ay, ax);
  const error = desired - me.heading * Math.PI / 180000;
  const delta = Math.atan2(Math.sin(error), Math.cos(error));
  const max = Math.PI / 2 * agility;
  return {
    turn: Math.max(-1, Math.min(1, delta / max)),
    thrust: demand < 10 || Math.abs(delta) > max + Math.PI / 6
      ? 0 : Math.min(1, demand / (450 * agility)),
  };
}

export function orbit(me, target, hull, distance = 4800) {
  const x = target.x - me.x, y = target.y - me.y;
  const d = Math.hypot(x, y), a = Math.atan2(y, x);
  const speed = Math.min(1200, 900 * hull.speed / 104);
  const close = Math.max(-speed, Math.min(speed, (d - distance) * 0.6));
  return drive(me, hull, Math.cos(a) * close - Math.sin(a) * speed * 0.76,
    Math.sin(a) * close + Math.cos(a) * speed * 0.76, a);
}

export function escort(me, leader, hull, distance = 1200) {
  const speed = Math.hypot(leader.vx, leader.vy);
  const a = speed ? Math.atan2(leader.vy, leader.vx) : leader.heading * Math.PI / 180000;
  const x = leader.x - me.x, y = leader.y - me.y;
  return drive(me, hull, leader.vx + 0.6 * (x - distance * Math.cos(a)),
    leader.vy + 0.6 * (y - distance * Math.sin(a)), Math.atan2(y, x));
}
