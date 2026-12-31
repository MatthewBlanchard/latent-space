// Public holds are pooled by source at each location. Repeated drops add
// quantities, never more objects or timers. Only occupied locations persist.
use super::*;

#[derive(
    schemars::JsonSchema, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Jettison,
    Wreck,
}

pub(crate) type Contents = BTreeMap<String, u64>;
pub(crate) type Containers = BTreeMap<u32, BTreeMap<(Place, Source), Contents>>;

impl Galaxy {
    fn drop_hold(&mut self, p: &mut PilotRecord, source: Source) -> Stock {
        let mut items = std::mem::take(&mut p.cargo);
        if let Some(profile) = &mut p.profile {
            items.append(&mut profile.freight);
        }
        if !items.is_empty() {
            let system = p.system();
            let bin = self
                .containers
                .entry(system)
                .or_default()
                .entry((p.place, source))
                .or_default();
            for (item, &units) in &items {
                *bin.entry(item.clone()).or_default() += u64::from(units);
            }
            self.dirty_containers.insert((system, p.place, source));
        }
        items
    }

    pub(super) fn wreck_hold(&mut self, p: &mut PilotRecord) {
        self.drop_hold(p, Source::Wreck);
    }
}

impl World {
    pub(crate) fn jettison(&mut self, id: usize) -> Result<Stock, Failure> {
        let p = &mut self.pilots[id].record;
        if p.docked {
            return Err(Failure::InvalidLocation);
        }
        let items = self
            .industry
            .frontier
            .as_mut()
            .unwrap()
            .drop_hold(p, Source::Jettison);
        if items.is_empty() {
            return Err(Failure::InsufficientCargo);
        }
        Ok(items)
    }

    pub(crate) fn scoop(
        &mut self,
        id: usize,
        source: Source,
        item: &str,
        units: u32,
    ) -> Result<Stock, Failure> {
        let pilot = &self.pilots[id];
        let p = &pilot.record;
        if p.docked {
            return Err(Failure::InvalidLocation);
        }
        let raw = self.catalog.items.get(item);
        let volume = raw
            .map(|v| v.volume)
            .or_else(|| self.catalog.frontier.as_ref()?.goods.get(item).copied())
            .filter(|_| item != "fuel" && units != 0)
            .ok_or_else(|| Failure::Frontier("invalid scoop item or quantity".into()))?;
        let system = p.system();
        let key = (p.place, source);
        let g = self.industry.frontier.as_mut().unwrap();
        let bins = g
            .containers
            .get_mut(&system)
            .ok_or(Failure::InsufficientCargo)?;
        let bin = bins.get_mut(&key).ok_or(Failure::InsufficientCargo)?;
        let available = bin.get(item).copied().unwrap_or(0);
        if available < u64::from(units) {
            return Err(Failure::InsufficientStock {
                item: item.into(),
                available: available as u32,
            });
        }
        let free = u64::from(self.catalog.ships[&p.ship].cargo_volume)
            .saturating_sub(pilot.volume(&self.catalog));
        if u64::from(units) * u64::from(volume) > free {
            return Err(Failure::HoldFull);
        }
        let left = available - u64::from(units);
        if left == 0 {
            bin.remove(item);
            if bin.is_empty() {
                bins.remove(&key);
                if bins.is_empty() {
                    g.containers.remove(&system);
                }
            }
        } else {
            bin.insert(item.into(), left);
        }
        g.dirty_containers.insert((system, p.place, source));
        let p = &mut self.pilots[id].record;
        let hold = if raw.is_some() {
            &mut p.cargo
        } else {
            &mut p.profile_mut().freight
        };
        *hold.entry(item.into()).or_default() += units;
        Ok(Stock::from([(item.into(), units)]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronized_public_drops_and_pickups() {
        let mut w = World::new(vec![Pilot::new(0); 10_000]);
        for p in &mut w.pilots {
            p.record.docked = false;
            p.record.cargo.insert("ore".into(), 5);
        }
        let t = std::time::Instant::now();
        let actions = [
            Action::Jettison,
            Action::Scoop {
                source: Source::Jettison,
                item: "ore".into(),
                units: 5,
            },
        ];
        for id in 0..w.pilots.len() {
            w.submit(id, &actions).unwrap();
        }
        for _ in 0..10_000 {
            w.step().unwrap().outcome.unwrap();
        }
        let drops = t.elapsed();
        let g = w.galaxy().unwrap();
        assert_eq!(g.containers[&0].len(), 1);
        assert_eq!(g.dirty_containers.len(), 1);
        assert_eq!(
            g.containers[&0][&(Place::Port, Source::Jettison)]["ore"],
            50_000
        );
        let t = std::time::Instant::now();
        for _ in 0..10_000 {
            w.step().unwrap().outcome.unwrap();
        }
        eprintln!(
            "10k submissions and drops {drops:?}, 10k pickups {:?}",
            t.elapsed()
        );
        assert!(w.pilots.iter().all(|p| p.ore() == 5));
        assert!(w.galaxy().unwrap().containers.is_empty());
        assert_eq!(w.next_due_ms(), None);
    }

    #[test]
    fn mixed_drops_are_local_and_competing_pickups_are_atomic() {
        let mut w = World::new(vec![Pilot::new(0); 3]);
        let p = &mut w.pilots[0].record;
        p.cargo.insert("ore".into(), 5);
        p.cargo.insert("fuel_tank".into(), 1);
        p.profile_mut().freight.insert("plate".into(), 1);
        p.profile_mut().fitted = Some("laser".into());
        assert_eq!(w.jettison(0), Err(Failure::InvalidLocation));
        w.pilots[0].record.docked = false;
        let dropped = w.jettison(0).unwrap();
        assert_eq!(dropped.len(), 3);
        assert_eq!(w.pilots[0].record.fitting(), "laser");
        assert_eq!(w.pilots[0].record.fuel, 1200);
        assert_eq!(w.jettison(0), Err(Failure::InsufficientCargo));
        let source = Source::Jettison;
        assert_eq!(
            w.scoop(1, source, "plate", 1),
            Err(Failure::InvalidLocation)
        );
        let p = &mut w.pilots[1].record;
        p.org = 1;
        p.docked = false;
        p.place = Place::Field;
        assert!(w.scoop(1, source, "plate", 1).is_err());
        w.pilots[1].record.place = Place::Port;
        w.pilots[1].record.profile_mut().system = 1;
        assert!(w.scoop(1, source, "plate", 1).is_err());
        w.pilots[1].record.profile_mut().system = 0;
        w.pilots[1].record.cargo.insert("ore".into(), 7);
        assert_eq!(w.scoop(1, source, "fuel_tank", 1), Err(Failure::HoldFull));
        w.pilots[1].record.cargo.clear();
        assert!(w.scoop(1, source, "plate", 2).is_err());
        w.pilots[2].record.docked = false;
        for id in [1, 2] {
            w.submit(
                id,
                &[Action::Scoop {
                    source,
                    item: "plate".into(),
                    units: 1,
                }],
            )
            .unwrap();
        }
        let winner = w.step().unwrap();
        assert_eq!(winner.moved["plate"], 1);
        assert!(w.step().unwrap().outcome.is_err());
        assert_eq!(
            w.pilots[1].record.profile.as_ref().unwrap().freight["plate"],
            1
        );
        assert!(w.pilots[2].paused());
        w.scoop(1, source, "fuel_tank", 1).unwrap();
        w.scoop(1, source, "ore", 5).unwrap();
        assert_eq!(w.pilots[1].volume(&w.catalog), 10);
        assert!(w.galaxy().unwrap().containers.is_empty());
    }

    #[test]
    fn wreck_keeps_cargo_at_the_kill_location_only() {
        let mut w = World::new(vec![Pilot::new(0); 2]);
        for p in &mut w.pilots {
            p.record.profile_mut().system = 100;
            p.record.place = Place::Orbit(0);
            p.record.docked = false;
        }
        w.pilots[0].record.cargo.insert("ore".into(), 4);
        w.pilots[0]
            .record
            .profile_mut()
            .freight
            .insert("plate".into(), 2);
        assert!(w.hit(0, 200));
        assert_eq!(w.pilots[0].volume(&w.catalog), 0);
        assert!(w.galaxy().unwrap().jobs.is_empty());
        assert!(w.scoop(1, Source::Jettison, "ore", 1).is_err());
        w.scoop(1, Source::Wreck, "ore", 3).unwrap();
        assert_eq!(
            w.observation(100, 0)["containers"][0]["items"],
            json!({"plate":2,"ore":1})
        );
        assert!(w.observation(0, 0).get("containers").is_none());
    }
}
