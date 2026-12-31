// A one-hit damaged base for a single volley, or a fortified base for a
// sustained patrol workload. Neither benchmark depends on a respawn timer.
export function patrolBase(db, system, hp) {
  db.prepare("INSERT OR REPLACE INTO hives VALUES(?,?)").run(system, JSON.stringify({
    kind: "Pirates", hp, armed_at: 0, mined: 0, biomass: 0, generation: 0, arms: 0,
    funds: 0, route: null, ship: 0, due: 0, loot: {}
  }));
}
