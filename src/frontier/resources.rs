use super::*;

fn specialty(item: &str) -> &'static str {
    match item {
        "ice" => "cryogenics",
        "prism" => "crystals",
        _ => "metals",
    }
}
impl PilotRecord {
    pub(crate) fn site(&self, r: &Rules) -> u32 {
        self.system() + r.systems * self.profile.as_ref().map_or(0, |p| p.vein)
    }
}
impl Rules {
    // One shared reserve per belt. A fixed clock preserves partial recovery
    // through repeated visits without scheduling timers for idle systems.
    pub(super) fn density(&self, s: u32) -> u64 {
        80 + (self.hash(s) >> 32) % 51 + 15 * u64::from(s >= self.core)
    }
    pub(super) fn interval(&self, s: u32) -> u64 {
        (30 * self.recovery_ms).div_ceil(u64::from(self.capacity(s)))
    }
    pub(super) fn deposit(&self, s: u32) -> Value {
        json!({"size":self.capacity(s),"density_percent":self.density(s),"unit_ms":self.interval(s),"materials":["ore",self.resource(s)]})
    }
    pub(crate) fn rate(&self, p: &PilotRecord, now: u64, item: &str) -> u64 {
        let strip = p.fitting() == "strip_miner";
        let wear = p.profile.as_ref().map_or(0, |v| v.wear.min(100));
        self.density(p.site(self))
            * (100
                + u64::from(p.proficiency("mining", specialty(item), now) / 5)
                + 80 * u64::from(strip))
            * u64::from(100 - wear / 4)
            / 10000
    }
}
impl World {
    pub(crate) fn regional_yield(&mut self, id: usize, key: &str, n: u32, moved: &mut Stock) {
        let p = &mut self.pilots[id].record;
        let rules = self.catalog.frontier.as_ref().unwrap();
        let s = p.site(rules);
        let skill = specialty(key);
        let ms = (u64::from(self.catalog.ships[&p.ship].gather_ms) * 100)
            .div_ceil(rules.rate(p, self.now, key));
        p.wear_by_use();
        p.work(
            self.now,
            "mining",
            skill,
            if s >= rules.systems {
                75
            } else if key == "ore" {
                10
            } else {
                35
            },
            ms,
        );
        moved.insert(key.into(), n);
        *p.cargo.entry(key.into()).or_default() += n;
        if key == "ore" {
            self.industry.frontier.as_mut().unwrap().regional_ore += u64::from(n);
        }
        self.extract(s, n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn depleted_belts_restore_whole_units_without_borrowing_from_neighbors() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let s = 110;
        let cap = w.deposit_remaining(s);
        let neighbor = w.deposit_remaining(s + 1);
        let tick = w.catalog.frontier.as_ref().unwrap().interval(s);
        w.extract(s, cap);
        w.now = tick - 1;
        assert_eq!(w.deposit_remaining(s), 0);
        w.now = tick * 3;
        assert_eq!(w.deposit_remaining(s), 3);
        w.extract(s, 2);
        w.now += tick;
        assert_eq!(w.deposit_remaining(s), 2);
        assert_eq!(w.deposit_remaining(s + 1), neighbor);
        w.now += tick * u64::from(cap);
        assert_eq!(w.deposit_remaining(s), cap);
        assert!(w.frontier_due().is_none());
    }
    #[test]
    fn strip_miner_speeds_extraction_without_splitting_ore() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let p = &mut w.pilots[0].record;
        p.docked = false;
        p.place = Place::Field;
        let profile = p.profile_mut();
        profile.system = 125;
        profile.skills.insert("mining".into(), 99);
        profile.skills.insert("metals".into(), 99);
        profile.fitted = Some("scanner".into());
        let r = w.catalog.frontier.as_ref().unwrap();
        let speed = r.rate(p, 0, "ore");
        p.profile_mut().fitted = Some("strip_miner".into());
        assert!(r.rate(p, 0, "ore") > speed);
        p.profile_mut().fitted = Some("scanner".into());
        let cap = w.deposit_remaining(125);
        let home = w.field.clone();
        let action = Action::GatherTarget("ore".into());
        for more in [true, false] {
            let mut moved = Stock::new();
            assert_eq!(w.gather(0, &action, &mut moved), Ok(more));
            assert_eq!(moved.values().sum::<u32>(), 5);
        }
        assert_eq!(w.pilots[0].record.cargo, Stock::from([("ore".into(), 10)]));
        assert_eq!(w.pilots[0].volume(&w.catalog), 10);
        assert_eq!(w.field, home);
        assert_eq!(w.deposit_remaining(125), cap - 10);
    }
}
