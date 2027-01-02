use super::*;
pub(crate) mod flight;
pub use flight::{Course, Mode};

// The current hulls have one gun. A fitting changes its damage, never its clock.
const COOLDOWN_MS: u64 = 3_000;

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aim {
    Pirates,
    Scout,
    Bots,
    Devourers,
    Seeder,
    #[serde(untagged)]
    Pilot(usize),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct WeaponEvent {
    #[serde(skip)]
    pub(crate) system: u32,
    pub target: Aim,
    pub damage: u32,
    pub return_damage: u32,
}

// Avoid granting the first registered Org every simultaneous first shot.
// The tie-break must be reproducible from the saved deadline and pilot alone.
pub(crate) fn weapon_key(at: u64, id: usize) -> (u64, u64, usize) {
    let mut rank = (id as u64)
        .wrapping_mul(0x9e3779b97f4a7c15)
        .wrapping_add(at);
    rank = (rank ^ (rank >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    (at, rank ^ (rank >> 27), id)
}

impl World {
    pub(crate) fn clear_target(&mut self, id: usize) {
        self.unschedule_combat(id);
        if let Some(p) = &mut self.pilots[id].record.profile {
            p.target = None;
            p.flight = None;
        }
    }

    fn in_range(&self, id: usize, target: Aim) -> bool {
        let p = &self.pilots[id].record;
        if p.docked {
            return false;
        }
        match target {
            Aim::Pilot(other) => {
                other != id
                    && self.pilots.get(other).is_some_and(|q| {
                        !q.record.docked
                            && p.system() == q.record.system()
                            && p.place == q.record.place
                    })
            }
            aim => self.hive_target(id, aim).is_some(),
        }
    }

    pub(super) fn set_target(&mut self, id: usize, target: Option<Aim>) -> Result<(), Failure> {
        if let Some(t) = target {
            require(self.in_range(id, t), "target out of range")?;
        }
        self.unschedule_combat(id);
        let p = self.pilots[id].record.profile_mut();
        p.target = target;
        if let Some(f) = &mut p.flight {
            f.retry = 0;
        }
        if target.is_some() {
            p.weapon_ready_ms = self.now.max(p.weapon_ready_ms);
        }
        self.reschedule_combat(id);
        Ok(())
    }

    // No queue entry, cursor advance, or automatic retry on a lost target.
    pub(crate) fn fire_weapon(&mut self) -> Receipt {
        let (at, _, id) = self.weapons.pop_first().unwrap();
        self.now = at;
        self.pilots[id].record.revision += 1;
        let fire = self.advance_flight(id);
        self.refresh_spacing(id);
        if !fire {
            self.reschedule_combat(id);
            return Receipt {
                motion: true,
                encounter: None,
                weapon: None,
                pilot: id,
                at_ms: at,
                action: None,
                action_id: None,
                moved: Stock::new(),
                continuing: false,
                fill: None,
                refuel: None,
                outcome: Ok(()),
            };
        }
        let p = &mut self.pilots[id].record;
        let target = p.profile_mut().target.take().unwrap();
        let mut shot = WeaponEvent {
            system: p.system(),
            target,
            damage: 0,
            return_damage: 0,
        };
        let outcome = if self.in_range(id, target) {
            let p = &mut self.pilots[id].record;
            let s = p.system();
            let power = p.firepower(at);
            p.profile_mut().weapon_ready_ms = at + COOLDOWN_MS;
            let rules = self.catalog.frontier.as_ref().unwrap();
            let g = self.industry.frontier.get_or_insert_with(Default::default);
            g.combat.insert(s, at);
            match target {
                Aim::Pilot(_) if s < rules.core => {
                    shot.return_damage = 200;
                    self.hit(id, 200);
                }
                Aim::Pilot(other) => {
                    shot.damage = power;
                    p.work(at, "combat", "gunnery", 45, COOLDOWN_MS);

                    p.wear_by_use();

                    self.hit(other, power);
                    self.pilots[other].record.revision += 1;
                    if !self.pilots[other].record.docked {
                        let p = self.pilots[id].record.profile_mut();
                        p.target = Some(target);
                    }
                }
                aim => {
                    p.work(at, "combat", "gunnery", 45, COOLDOWN_MS);
                    p.wear_by_use();
                    let (dealt, incoming, alive) = self.shoot_hive(id, aim, power);
                    shot.damage = dealt;
                    shot.return_damage = incoming;
                    if !self.hit(id, incoming) && alive {
                        let p = self.pilots[id].record.profile_mut();
                        p.target = Some(aim);
                    }
                }
            }
            Ok(())
        } else {
            Err(Failure::Frontier("target lost".into()))
        };
        self.reschedule_combat(id);
        Receipt {
            motion: false,
            encounter: None,
            pilot: id,
            at_ms: at,
            weapon: Some(shot),
            action: None,
            action_id: None,
            moved: Stock::new(),
            continuing: false,
            fill: None,
            refuel: None,
            outcome,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn arena() -> World {
        let mut w = World::new(vec![Pilot::new(0); 3]);
        for p in &mut w.pilots {
            p.record.profile_mut().system = 100;
            p.record.docked = false;
        }
        w
    }
    fn aim(id: Option<usize>) -> Action {
        Action::Frontier(Box::new(Command::Target(id.map(Aim::Pilot))))
    }
    #[test]
    fn retarget_and_clear_cannot_refresh_a_gun() {
        let mut w = arena();
        w.submit(
            0,
            &[
                aim(Some(1)),
                aim(Some(1)),
                aim(None),
                aim(Some(2)),
                Action::Fly(Place::Field),
            ],
        )
        .unwrap();
        let mut shots = vec![];
        while let Some(r) = w.step() {
            if let Some(shot) = r.weapon {
                shots.push((r.at_ms, shot.target));
                assert!(r.action_id.is_none() && r.action.is_none());
            }
        }
        assert_eq!(shots, [(250, Aim::Pilot(1)), (3250, Aim::Pilot(2))]);
        assert_eq!(w.pilots[0].record.queue_cursor, 5);
        assert_eq!(w.pilots[0].record.place, Place::Field);
        assert_eq!(w.pilots[1].record.profile.as_ref().unwrap().damage, 25);
        assert_eq!(w.pilots[2].record.profile.as_ref().unwrap().damage, 25);
    }
    #[test]
    fn docking_breaks_lock_without_pausing_the_shooter() {
        let mut w = arena();
        let founder = &mut w.pilots[1].record;
        founder.ship = "burrower".into();
        founder.credits += 2000;
        founder
            .profile_mut()
            .freight
            .extend([("plate".into(), 8), ("circuit".into(), 4)]);
        w.frontier_action(1, &Command::EstablishStation).unwrap();
        w.submit(0, &[aim(Some(1)), Action::Fly(Place::Field)])
            .unwrap();
        w.submit(1, &[Action::Dock]).unwrap();
        while w.step().is_some() {}
        assert_eq!(w.pilots[1].record.profile.as_ref().unwrap().damage, 25);
        assert_eq!(w.pilots[0].record.place, Place::Field);
        assert!(!w.pilots[0].paused());
        assert!(w.weapons.is_empty());
    }
    #[test]
    fn synchronized_fleet_duels() {
        let mut w = World::new(vec![Pilot::new(0); 10_000]);
        for (i, p) in w.pilots.iter_mut().enumerate() {
            p.record.org = i / 100;
            p.record.profile_mut().system = 100 + (i / 200) as u32;
            p.record.docked = false;
        }
        let start = std::time::Instant::now();
        for i in 0..10_000 {
            let enemy = if i % 200 < 100 { i + 100 } else { i - 100 };
            w.submit(i, &[aim(Some(enemy))]).unwrap();
        }
        let mut shots = 0;
        while let Some(r) = w.step() {
            assert!(r.outcome.is_ok());
            shots += usize::from(r.weapon.is_some());
        }
        eprintln!(
            "10000 target orders, {shots} shots in {:?}, simulation {} ms",
            start.elapsed(),
            w.now
        );
        assert_eq!(shots, 35_000);
        assert!(w.galaxy().unwrap().wrecks.is_empty());
        for p in w.pilots.iter().filter(|p| p.record.docked) {
            assert_eq!((p.record.fuel, p.record.credits), (0, 0));
        }
        assert_eq!(w.now, 9250);
        for pair in w.pilots.chunks_exact(200) {
            let losses = |side: &[Pilot]| side.iter().filter(|p| p.record.docked).count();
            let left = losses(&pair[..100]);
            assert!((1..100).contains(&left));
            assert_eq!(left + losses(&pair[100..]), 100);
        }
    }

    #[test]
    fn a_destroyed_ship_cannot_keep_firing() {
        let mut w = arena();
        w.pilots[1].record.profile_mut().damage = 75;
        w.submit(0, &[aim(Some(1))]).unwrap();
        w.pilots[1].record.profile_mut().weapon_ready_ms = 500;
        w.submit(1, &[aim(Some(0))]).unwrap();
        while w.step().is_some() {}
        assert_eq!(w.pilots[1].record.system(), 0);
        assert_eq!(w.pilots[0].record.profile.as_ref().unwrap().damage, 0);
        assert!(w.weapons.is_empty());
        assert!(serde_json::from_str::<Action>(r#"{"Frontier":{"Attack":1}}"#).is_err());
    }
}

#[cfg(test)]
mod battlefield;
