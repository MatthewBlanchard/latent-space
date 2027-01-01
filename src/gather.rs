use super::*;

impl Catalog {
    pub(crate) fn check_target(&self, ship: &Ship, key: &str) -> Result<(), Failure> {
        if let Some(required) = &self.items[key].requires
            && !ship.modules.contains(required)
        {
            return Err(Failure::MissingModule {
                required: required.clone(),
            });
        }
        let mut candidates = self
            .modules
            .values()
            .filter(|m| m.targets.as_deref() == Some(key));
        let Some(first) = candidates.next() else {
            return Err(Failure::NoTargetingModule { item: key.into() });
        };
        if ship.modules.contains(&first.id) || candidates.any(|m| ship.modules.contains(&m.id)) {
            Ok(())
        } else {
            Err(Failure::MissingModule {
                required: first.id.clone(),
            })
        }
    }
}
impl World {
    // One deadline per extraction cycle. Rotation survives pauses and restarts.
    pub(crate) fn gather(
        &mut self,
        id: usize,
        action: &Action,
        moved: &mut Stock,
    ) -> Result<bool, Failure> {
        let p = &self.pilots[id];
        if p.record.docked || p.record.place != Place::Field {
            return Err(Failure::InvalidLocation);
        }
        let system = p.record.system();
        let site = self
            .catalog
            .frontier
            .as_ref()
            .map_or(system, |r| p.record.site(r));
        let deposit = if site == 0 {
            u32::MAX
        } else {
            self.deposit_remaining(site)
        };
        if deposit == 0 {
            return Ok(false);
        }
        let specialty = self
            .catalog
            .frontier
            .as_ref()
            .filter(|_| site != 0)
            .map(|r| r.resource(site));
        let regional = site != 0;
        let scanner = p.record.scanner();
        let ship = &self.catalog.ships[&p.record.ship];
        let target = match action {
            Action::GatherTarget(key) => {
                if !scanner && !(regional && matches!(key.as_str(), "copper" | "titanium")) {
                    self.catalog.check_target(ship, key)?;
                }
                Some(key.as_str())
            }
            _ => None,
        };
        let free = u64::from(ship.cargo_volume).saturating_sub(p.volume(&self.catalog));
        let eligible = |item: &catalog::Item, space: u64| {
            !item.manufactured
                && specialty.is_none_or(|k| k == item.id || item.id == "ore")
                && target.is_none_or(|key| key == item.id)
                && item
                    .requires
                    .as_ref()
                    .is_none_or(|module| scanner || ship.modules.contains(module))
                && u64::from(item.volume) <= space
        };
        let mut choices = self
            .catalog
            .items
            .values()
            .filter(|item| eligible(item, free) && self.mineral_stock(site, &item.id) > 0);
        let Some(first) = choices.next() else {
            return Ok(false);
        };
        let item = match p.record.last_gather.as_ref() {
            Some(prev) if first.id <= *prev => choices.find(|i| i.id > *prev).unwrap_or(first),
            _ => first,
        };
        let key = &item.id;
        if regional {
            let available = self.mineral_stock(site, key);
            let units = item
                .units_per_cycle
                .min(available)
                .min((free / u64::from(item.volume)) as u32);
            let left = free - u64::from(units) * u64::from(item.volume);
            let more = units < deposit
                && self.catalog.items.values().any(|i| {
                    eligible(i, left)
                        && self.mineral_stock(site, &i.id) > if i.id == *key { units } else { 0 }
                });
            let key = key.clone();
            self.pilots[id].record.last_gather = Some(key.clone());
            self.regional_yield(id, &key, units, moved);
            return Ok(more);
        }
        let units = item
            .units_per_cycle
            .min(deposit)
            .min(self.field[key])
            .min((free / u64::from(item.volume)) as u32);
        let p = &mut self.pilots[id];
        *self.field.get_mut(key).unwrap() -= units;
        *p.record.cargo.entry(key.clone()).or_default() += units;
        moved.insert(key.clone(), units);
        p.record.last_gather = Some(key.clone());
        let left = free - u64::from(units) * u64::from(item.volume);
        let more = units < deposit
            && left > 0
            && self
                .catalog
                .items
                .values()
                .any(|i| eligible(i, left) && self.field[&i.id] > 0);
        Ok(more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Batch, Change, Edit, Store};
    use serde_json::json;
    fn expedition(ship: &str, action: Action) -> World {
        let mut w = World::new(vec![Pilot::new(0)]);
        w.submit(
            0,
            &[
                Action::Swap(ship.into()),
                Action::Undock,
                Action::Fly(Place::Field),
                action,
                Action::Fly(Place::Port),
            ],
        )
        .unwrap();
        for _ in 0..3 {
            w.step().unwrap().outcome.unwrap();
        }
        w
    }
    #[test]
    fn mixed_gather_rotates_and_fits_partial_final_cycle() {
        let mut w = expedition("burrower", Action::Gather);
        for (item, n, more) in [("ore", 5, true), ("prism", 1, true), ("ore", 1, false)] {
            let r = w.step().unwrap();
            assert_eq!(r.moved[item], n);
            assert_eq!(r.action_id, Some(3));
            assert_eq!(r.continuing, more);
        }
        assert_eq!(w.pilots[0].volume(&w.catalog), 12);
        assert_eq!(w.step().unwrap().action_id, Some(4));
        assert_eq!(w.field["prism"], 11);
        assert_eq!(w.field["ore"], 994);
    }
    #[test]
    fn targeting_excludes_ore_and_enforces_the_filter() {
        let mut w = expedition("burrower", Action::GatherTarget("prism".into()));
        for _ in 0..2 {
            assert_eq!(w.step().unwrap().moved["prism"], 1);
        }
        assert_eq!(w.pilots[0].ore(), 0);
        assert_eq!(w.pilots[0].pending(), 1);
        for action in [Action::GatherTarget("ore".into()), Action::Mine] {
            let mut w = expedition("burrower", action);
            assert_eq!(
                w.step().unwrap().outcome,
                Err(Failure::MissingModule {
                    required: "ore_filter".into()
                })
            );
            assert!(w.pilots[0].paused());
        }
    }
    #[test]
    fn depletion_ends_without_spinning_or_overdrawing() {
        let mut w = expedition("kestrel", Action::Gather);
        w.field.insert("ore".into(), 3);
        let r = w.step().unwrap();
        assert_eq!(r.moved["ore"], 3);
        assert!(!r.continuing);
        assert_eq!(w.field["ore"], 0);
        assert_eq!(w.step().unwrap().action_id, Some(4));
    }
    #[test]
    fn pause_restart_resume_cancel_keep_committed_cycles() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("pause.sqlite");
        let mut s = Store::open(&path)?;
        s.submit(
            0,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("q"),
                actions: vec![
                    Action::Swap("burrower".into()),
                    Action::Undock,
                    Action::Fly(Place::Field),
                    Action::Gather,
                    Action::Fly(Place::Port),
                ],
            },
        )?;
        let edit = |revision, change| Edit {
            pilot: 0,
            request_id: crate::store::test_key(format!("e{revision}")),
            revision,
            change,
        };
        s.edit_queue(9000, edit(4, Change::Pause))?;
        s.advance(15500)?;
        assert_eq!(s.due(), None);
        assert_eq!(s.state()["pilots"][0]["cargo"], json!({"ore":5}));
        drop(s);
        let mut s = Store::open(&path)?;
        s.edit_queue(16000, edit(6, Change::Resume))?;
        s.advance(23000)?;
        assert_eq!(s.state()["pilots"][0]["cargo"], json!({"ore":5,"prism":1}));
        s.edit_queue(24000, edit(8, Change::Cancel(3)))?;
        assert_eq!(s.due(), Some(30500));
        drop(s);
        let mut s = Store::open(path)?;
        s.advance(45000)?;
        let state = s.state();
        assert_eq!(state["pilots"][0]["place"], "Port");
        assert_eq!(state["pilots"][0]["cargo"], json!({"ore":5,"prism":1}));
        assert_eq!(state["field"]["ore"], 995);
        assert_eq!(state["field"]["prism"], 11);
        assert_eq!(s.due(), None);
        Ok(())
    }
}
