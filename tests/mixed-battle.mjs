import assert from "node:assert/strict";

const opponent = (id) => (id + 100) % 200;
export function battle(maneuvers = false, delayLock = false) {
  const fired = new Uint8Array(200);
  const hits = new Uint8Array(200);
  let first,
    last,
    progress = 0,
    shots = 0;
  return {
    orders(id) {
      const orders=[{ Frontier: { Target: opponent(id) } }];
      if (maneuvers) orders.unshift({ Frontier: { Maneuver: { mode:"Face", target:opponent(id) } } });
      else if (delayLock) orders.unshift({Frontier:{Target:null}});
      return orders;
    },
    observe(id, value) {
      const r = value.receipt;
      if (id >= 200) {
        if (first !== undefined && !last && r) progress++;
        return;
      }
      assert.equal(value.inventory, undefined);
      if (r?.weapon) {
        assert.equal(r.weapon.target, opponent(id));
        assert.equal(r.weapon.damage, 25);
        fired[id]++;
        first ??= performance.now();
        if (++shots === 700) last = performance.now();
        return "shot";
      }
      if (!r && (value.state.profile.damage || value.state.profile.clones)) {
        hits[id]++;
        return "hit";
      }
    },
    check(clients) {
      assert.ok(progress > 0 && last > first);
      let losses = 0;
      for (let id = 0; id < 200; id++) {
        const c = clients[Math.floor(id / 100)];
        const p = c.pilot(id);
        assert.equal(c.pilot(opponent(id)), undefined);
        assert.equal(hits[id], fired[opponent(id)]);
        assert.equal(fired[id] + hits[id], 7);
        const lost = hits[id] === 4;
        if (lost) losses++;
        assert.equal(p.profile.clones, Number(lost));
        assert.equal(p.profile.damage, lost ? 0 : 75);
        assert.equal(p.profile.system, lost ? 0 : 100);
        assert.equal(p.profile.target, undefined);
        assert.equal(p.docked, lost);
        assert.equal(p.pending, 0);
        assert.equal(p.paused, false);
        assert.equal(p.fuel, lost ? 0 : 1200);
        assert.equal(p.credits, 5100);
      }
      assert.equal(shots, 700);
      assert.equal(losses, 100);
      return {
        losses,
        shots,
        battleMs: last - first,
        otherResultsDuringBattle: progress,
      };
    },
  };
}
