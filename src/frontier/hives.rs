// A hive owns one field and can have one ship away from home. Only active
// journeys and feeding have deadlines. Dormant sites cost no idle ticks.
use super::*;
use std::collections::BTreeSet;

const MINUTE: u64 = 60_000;
const LASER: u64 = 3500;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub(crate) struct Hive {
    kind: Aim,
    hp: u32,
    mined: u32,
    armed_at: u64,
    biomass: u32,
    generation: u8,
    arms: u32,
    funds: u64,
    route: Option<u32>,
    ship: u32,
    due: u64,
    loot: Stock,
}
impl Hive {
    fn new(kind: Aim) -> Self {
        Self {
            kind,
            hp: match kind {
                Aim::Pirates => 75,
                Aim::Bots => 100,
                _ => 125,
            },
            mined: 0,
            armed_at: 0,
            biomass: 0,
            generation: 0,
            arms: 0,
            funds: 0,
            route: None,
            ship: 0,
            due: 0,
            loot: Stock::new(),
        }
    }
    fn phase(&self) -> &'static str {
        if self.hp == 0 {
            return "cleared";
        }
        match self.kind {
            Aim::Bots => match self.mined {
                0..=4 => "buried",
                5..=9 => "anomaly",
                10..=14 => "power",
                15..=19 => "drones",
                20..=24 => "sentries",
                _ => "online",
            },
            Aim::Pirates if !self.loot.is_empty() => "returning",
            Aim::Pirates if self.route.is_some() => "ambush",
            Aim::Pirates if self.due != 0 => "regrouping",
            Aim::Pirates => "scouting",
            _ if self.route.is_some() => "launching",
            _ if self.biomass == 0 && self.due != 0 => "germinating",
            _ if self.due != 0 => "feeding",
            _ if self.biomass >= 20 => "entrenched",
            _ => "dormant",
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Hives {
    pub sites: BTreeMap<u32, Hive>,
    pub dirty: BTreeSet<u32>,
    pub notify: BTreeSet<u32>,
}
impl Hives {
    fn save(&mut self, s: u32, h: Hive) {
        self.notify.insert(s);
        self.dirty.insert(s);
        self.sites.insert(s, h);
    }
    pub fn carried(&self, item: &str) -> i128 {
        self.sites
            .values()
            .map(|h| i128::from(h.loot.get(item).copied().unwrap_or(0)))
            .sum()
    }
    pub fn validate(&self, r: &Rules, g: &Galaxy) -> anyhow::Result<()> {
        for (&s, h) in &self.sites {
            ensure!(
                s >= r.core
                    && s < r.systems
                    && r.has_belt(s)
                    && matches!(h.kind, Aim::Pirates | Aim::Bots | Aim::Devourers)
                    && h.mined <= 25
                    && h.generation <= 3
                    && h.arms <= 8
                    && h.biomass <= 69
                    && (h.ship > 0) == h.route.is_some()
                    && (h.loot.is_empty()
                        || (h.kind == Aim::Pirates && h.route.is_some() && h.due != 0))
                    && h.route
                        .is_none_or(|dest| dest >= r.core && r.lanes(s).contains(&dest))
                    && (h.due == 0
                        || g.jobs.get(&h.due).is_some_and(|jobs| jobs
                            .iter()
                            .any(|job| matches!(job,Job::Hive(site) if *site==s)))),
                "invalid hive {s}"
            );
        }
        Ok(())
    }
}
impl Rules {
    fn native(&self, s: u32) -> Option<Aim> {
        if s < self.core || !self.has_belt(s) {
            return None;
        }
        let roll = self.hash(s) % 100;
        if s == self.core || roll < 8 {
            Some(Aim::Pirates)
        } else if roll < 23 {
            Some(Aim::Bots)
        } else if roll < 30 && self.capacity(s) >= 400 {
            Some(Aim::Devourers)
        } else {
            None
        }
    }
}
fn reference_price(c: &Catalog, item: &str) -> u64 {
    c.items
        .get(item)
        .map(|i| u64::from(i.credits_per_unit))
        .unwrap_or(match item {
            "laser" => LASER,
            "scanner" => 4500,
            "atlas_hull" | "excavator_hull" => 12000,
            "plate" => 800,
            "circuit" => 1600,
            _ => 500,
        })
}

impl Galaxy {
    fn hive(&self, r: &Rules, s: u32) -> Option<Hive> {
        self.hives
            .sites
            .get(&s)
            .cloned()
            .or_else(|| r.native(s).map(Hive::new))
    }
    fn wake(&mut self, s: u32, h: &mut Hive, at: u64) {
        h.due = at;
        self.enqueue(at, Job::Hive(s));
    }
    fn drop_loot(&mut self, s: u32, place: Place, items: Stock) {
        if items.is_empty() {
            return;
        }
        let bin = self
            .containers
            .entry(s)
            .or_default()
            .entry((place, Source::Wreck))
            .or_default();
        for (k, n) in items {
            *bin.entry(k).or_default() += u64::from(n);
        }
        self.dirty_containers.insert((s, place, Source::Wreck));
    }
    // Value only actual fills, weighted by volume over the last 128 per
    // station. Bound thin markets to twice the catalog value.
    fn pawn(&mut self, c: &Catalog, now: u64, h: &mut Hive) {
        for (item, n) in std::mem::take(&mut h.loot) {
            let raw = c.items.get(&item);
            let reference = reference_price(c, &item);
            let (value, units) = self
                .exchanges
                .values()
                .flat_map(|x| &x.history)
                .filter(|t| t.item == item)
                .fold((0u128, 0u128), |(v, u), t| {
                    (
                        v + u128::from(t.price) * u128::from(t.units),
                        u + u128::from(t.units),
                    )
                });
            let price = value
                .checked_div(units)
                .map_or(reference, |v| v as u64)
                .min(reference.saturating_mul(2));
            h.funds = h
                .funds
                .saturating_add(price.saturating_mul(u64::from(n)).saturating_mul(3) / 5);
            if let Some(def) = raw {
                if def.manufactured {
                    *self.destroyed.entry(item).or_default() += u64::from(n);
                } else {
                    self.schedule_return(now, c.frontier.as_ref().unwrap(), &item, n);
                }
            }
        }
        let buy = (h.funds / LASER).min(u64::from(8 - h.arms)) as u32;
        h.funds -= u64::from(buy) * LASER;
        h.arms += buy;
        h.hp += buy * 10;
    }
}

impl World {
    fn scout_base(&self, s: u32) -> Option<u32> {
        let r = self.catalog.frontier.as_ref()?;
        if s < r.core {
            return None;
        }
        let g = self.galaxy()?;
        r.lanes(s).iter().copied().find(|home| {
            g.hives
                .sites
                .get(home)
                .is_some_and(|h| h.kind == Aim::Pirates && h.route == Some(s) && h.ship > 0)
        })
    }

    pub(super) fn threats(&self, s: u32, org: usize, data: &mut Value) {
        let r = self.catalog.frontier.as_ref().unwrap();
        if s < r.core {
            return;
        }
        let g = self.galaxy().unwrap();
        if let Some(h) = g.hive(r, s)
            && (h.kind != Aim::Bots || h.hp == 0 || h.mined >= 5 || self.surveyed(org, s))
        {
            data["hive"] = json!({"target":h.kind,"hp":h.hp,"phase":h.phase(),"mined":h.mined,"armedAt":h.armed_at,"arms":h.arms,"biomass":h.biomass,"route":h.route,"deadline":h.due,"seeder":if h.kind==Aim::Devourers {h.ship}else{0}});
        }
        if let Some(base) = self.scout_base(s) {
            let h = &g.hives.sites[&base];
            data["scout"] = json!({"base":base,"hp":h.ship,"phase":h.phase(),"deadline":h.due,"armedAt":h.armed_at,"loot":h.loot});
        }
    }

    pub(super) fn hive_target(&self, id: usize, aim: Aim) -> Option<u32> {
        let p = &self.pilots[id].record;
        let s = p.system();
        let g = self.galaxy()?;
        let r = self.catalog.frontier.as_ref()?;
        if aim == Aim::Scout && p.place == Place::Port {
            return self.scout_base(s);
        }
        let h = g.hive(r, s)?;
        if h.hp == 0 {
            return None;
        }
        if aim == Aim::Seeder {
            return (h.kind == Aim::Devourers && h.ship > 0 && p.place == Place::Port).then_some(s);
        }
        (h.kind == aim
            && p.place == Place::Field
            && (aim != Aim::Bots || h.mined >= 5 || self.surveyed(p.org, s)))
        .then_some(s)
    }

    pub(super) fn shoot_hive(&mut self, id: usize, aim: Aim, power: u32) -> (u32, u32, bool) {
        let home = self.hive_target(id, aim).unwrap();
        let r = self.catalog.frontier.as_ref().unwrap();
        let g = self.industry.frontier.as_mut().unwrap();
        let mut h = g.hive(r, home).unwrap();
        let incoming = match aim {
            Aim::Scout => 10,
            Aim::Seeder => 5,
            Aim::Pirates => 15 + 3 * h.arms,
            Aim::Bots if h.mined < 20 || self.now < h.armed_at => 0,
            Aim::Bots => 22,
            _ => 12 + h.biomass.min(60) / 5,
        };
        let ship = matches!(aim, Aim::Scout | Aim::Seeder);
        let hp = if ship { &mut h.ship } else { &mut h.hp };
        let dealt = power.min(*hp);
        *hp -= dealt;
        let alive = *hp != 0;
        if !alive {
            if let Some(dest) = h.route.take() {
                g.hives.notify.insert(dest);
                g.drop_loot(dest, Place::Port, std::mem::take(&mut h.loot));
            }
            h.ship = 0;
            h.due = 0;
            if ship && aim == Aim::Scout {
                g.wake(home, &mut h, self.now + MINUTE);
            } else if !ship {
                *g.wrecks.entry(home).or_default() += 1;
                let mut items = Stock::new();
                if h.arms > 0 {
                    items.insert("laser".into(), h.arms.div_ceil(2));
                    h.arms = 0;
                }
                if aim == Aim::Bots {
                    items.insert("circuit".into(), 2);
                }
                if aim == Aim::Devourers {
                    items.insert("parts".into(), 2);
                }
                g.drop_loot(home, Place::Field, items);
            }
        }
        g.hives.save(home, h);
        (dealt, incoming, alive)
    }

    // No fleet scans. Mining pressure is charged by units actually removed.
    pub(crate) fn encounter(&mut self, id: usize, action: &Action, moved: &Stock) -> Option<Value> {
        let r = self.catalog.frontier.as_ref()?;
        let p = &self.pilots[id].record;
        let s = p.system();
        if s < r.core {
            return None;
        }
        let mined = matches!(action, Action::Gather | Action::GatherTarget(_)) && !moved.is_empty();
        let arriving = matches!(action, Action::Fly(_) | Action::Undock)
            || matches!(action,Action::Frontier(cmd) if matches!(**cmd,Command::Jump(_)|Command::Traverse));
        if !mined && !arriving {
            return None;
        }
        let mut germinating = None;
        let g = self.industry.frontier.as_mut().unwrap();
        if let Some(mut h) = g.hive(r, s)
            && h.hp > 0
        {
            if h.kind == Aim::Bots && mined {
                let previous = h.mined;
                h.mined = h.mined.saturating_add(moved.values().sum::<u32>()).min(25);
                // A synchronized fleet cannot skip the warning window.
                if previous < 5 && h.mined >= 5 {
                    h.armed_at = self.now + 10_000;
                }
                if h.mined >= 15 {
                    h.hp = (h.hp + 5).min(100);
                }
                let damage = if self.now < h.armed_at {
                    0
                } else if previous >= 25 {
                    30
                } else if previous >= 20 {
                    12
                } else {
                    0
                };
                let phase = h.phase();
                let visible = h.mined >= 5;
                g.hives.save(s, h);
                if damage > 0 {
                    self.hit(id, damage);
                }
                return visible
                    .then(|| json!({"system":s,"kind":"Bots","phase":phase,"damage":damage}));
            }
            if h.kind == Aim::Bots
                && arriving
                && p.place == Place::Field
                && h.mined >= 25
                && self.now >= h.armed_at
            {
                g.hives.notify.insert(s);
                self.hit(id, 15);
                return Some(json!({"system":s,"kind":"Bots","phase":"online","damage":15}));
            }
            if h.kind == Aim::Devourers {
                if h.biomass == 0 && h.due == 0 {
                    g.wake(s, &mut h, self.now + MINUTE);
                    g.hives.save(s, h);
                    germinating =
                        Some(json!({"system":s,"kind":"Devourers","phase":"germinating"}));
                } else if mined && h.biomass >= 20 {
                    g.hives.notify.insert(s);
                    self.hit(id, 18);
                    return Some(json!({"system":s,"kind":"Devourers","damage":18}));
                }
            }
        }
        if arriving && p.place == Place::Port {
            return self.pirate_encounter(id, s).or(germinating);
        }
        germinating
    }

    fn pirate_encounter(&mut self, id: usize, s: u32) -> Option<Value> {
        let p = &self.pilots[id].record;
        let r = self.catalog.frontier.as_ref()?;
        if p.cargo.is_empty() && p.profile.as_ref().is_none_or(|v| v.freight.is_empty()) {
            return None;
        }
        let (item, units) = p
            .cargo
            .iter()
            .chain(p.profile.iter().flat_map(|v| v.freight.iter()))
            .map(|(k, n)| (k.clone(), (*n).min(10)))
            .filter(|(k, n)| reference_price(&self.catalog, k) * u64::from(*n) >= 500)
            .max_by_key(|(k, n)| reference_price(&self.catalog, k) * u64::from(*n))?;
        let home = self.scout_base(s).or_else(|| {
            r.lanes(s).iter().copied().find(|&base| {
                self.galaxy().unwrap().hive(r, base).is_some_and(|h| {
                    h.hp > 0 && h.kind == Aim::Pirates && h.due == 0 && h.route.is_none()
                })
            })
        })?;
        let g = self.industry.frontier.as_mut().unwrap();
        let mut h = g.hive(r, home)?;
        if h.route.is_none() {
            h.route = Some(s);
            h.ship = 25;
            h.armed_at = self.now + 10_000;
            g.wake(home, &mut h, self.now + 2 * MINUTE);
            g.hives.save(home, h);
            return Some(json!({"system":s,"kind":"Scout","base":home,"damage":0}));
        }
        if !h.loot.is_empty() || self.now < h.armed_at {
            return None;
        }
        let p = &mut self.pilots[id].record;
        let hold = if p.cargo.contains_key(&item) {
            &mut p.cargo
        } else {
            &mut p.profile_mut().freight
        };
        take(hold, &item, units).ok()?;
        h.loot.insert(item.clone(), units);
        h.ship = 50;
        let damage = 15 + 3 * h.arms;
        g.wake(home, &mut h, self.now + 30_000);
        g.hives.save(home, h);
        self.hit(id, damage);
        Some(
            json!({"system":s,"kind":"Pirates","base":home,"damage":damage,"stolen":{(item):units}}),
        )
    }

    pub(super) fn hive_job(&mut self, s: u32) {
        let r = self.catalog.frontier.as_ref().unwrap();
        let g = self.industry.frontier.as_mut().unwrap();
        let Some(mut h) = g.hives.sites.get(&s).cloned() else {
            return;
        };
        if h.hp == 0 || h.due != self.now {
            return;
        }
        h.due = 0;
        if h.kind == Aim::Pirates {
            if let Some(dest) = h.route.take() {
                g.hives.notify.insert(dest);
            }
            h.ship = 0;
            g.pawn(&self.catalog, self.now, &mut h);
            if h.arms == 8
                && h.funds >= 4 * LASER
                && let Some(dest) = r
                    .lanes(s)
                    .iter()
                    .copied()
                    .find(|&d| d >= r.core && r.has_belt(d) && g.hive(r, d).is_none())
            {
                h.funds -= 4 * LASER;
                g.hives.save(dest, Hive::new(Aim::Pirates));
            }
        } else if let Some(dest) = h.route.take() {
            h.ship = 0;
            if g.hive(r, dest).is_none() {
                let mut child = Hive::new(Aim::Devourers);
                child.generation = h.generation + 1;
                g.wake(dest, &mut child, self.now + MINUTE);
                g.hives.save(dest, child);
            }
        } else {
            let mut stock = g
                .reserves
                .get(&s)
                .copied()
                .unwrap_or_else(|| r.initial_reserve(s));
            let eaten = stock[0].min(10);
            stock[0] -= eaten;
            g.reserves.insert(s, stock);
            g.changed_sites.insert(s);
            h.biomass += eaten;
            if eaten > 0 && h.biomass < 60 {
                g.wake(s, &mut h, self.now + MINUTE);
            } else if h.biomass >= 60
                && h.generation < 3
                && let Some(dest) = r
                    .lanes(s)
                    .iter()
                    .copied()
                    .filter(|&d| d >= r.core && r.has_belt(d) && g.hive(r, d).is_none())
                    .max_by_key(|&d| r.capacity(d))
            {
                h.ship = 75;
                h.route = Some(dest);
                h.biomass -= 40;
                g.wake(s, &mut h, self.now + MINUTE);
            }
        }
        g.hives.save(s, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn world() -> World {
        let mut w = World::new(vec![Pilot::new(0); 2]);
        for p in &mut w.pilots {
            p.record.docked = false;
        }
        w
    }
    fn find(w: &World, kind: Aim) -> u32 {
        let r = w.catalog.frontier.as_ref().unwrap();
        (r.core..r.systems)
            .find(|&s| {
                r.native(s) == Some(kind)
                    && r.lanes(s)
                        .iter()
                        .any(|&d| d >= r.core && r.has_belt(d) && r.native(d).is_none())
            })
            .unwrap()
    }
    fn engage(w: &mut World, aim: Aim) {
        w.frontier_action(0, &Command::Target(Some(aim))).unwrap();
        while w.next_due_ms().is_some() {
            w.step().unwrap().outcome.unwrap();
        }
    }
    #[test]
    fn mining_wakes_bots_by_volume_and_stopping_freezes_the_escalation() {
        let mut w = world();
        let s = find(&w, Aim::Bots);
        let p = &mut w.pilots[0].record;
        p.profile_mut().system = s;
        p.place = Place::Field;
        p.ship = "atlas".into();
        assert!(w.observation(s, 0).get("hive").is_none());
        w.pilots[0].record.profile_mut().fitted = Some("scanner".into());
        w.frontier_action(0, &Command::Survey).unwrap();
        assert_eq!(w.observation(s, 0)["hive"]["phase"], "buried");
        w.submit(0, &[Action::GatherTarget("ore".into())]).unwrap();
        for (phase, damage) in [
            ("anomaly", 0),
            ("power", 0),
            ("drones", 0),
            ("sentries", 0),
            ("online", 12),
            ("online", 30),
        ] {
            let receipt = w.step().unwrap();
            let encounter = receipt.encounter.unwrap();
            assert_eq!(encounter["phase"], phase);
            assert_eq!(encounter["damage"], damage);
            assert_eq!(w.observation(s, 0)["hive"]["phase"], phase);
            assert_eq!(w.frontier_due(), None);
        }
        for _ in 0..4 {
            if w.pilots[0].record.docked {
                break;
            }
            w.step().unwrap();
        }
        assert!(w.pilots[0].record.docked && w.pilots[0].paused());
        assert_eq!(w.next_due_ms(), None);
        assert!(
            w.observation(s, 0)["containers"][0]["items"]["ore"]
                .as_u64()
                .unwrap()
                >= 40
        );
    }

    #[test]
    fn mining_a_cleared_site_never_restarts_the_network() {
        let mut w = world();
        let s = find(&w, Aim::Bots);
        let p = &mut w.pilots[0].record;
        p.profile_mut().system = s;
        p.place = Place::Field;
        w.submit(0, &[Action::GatherTarget("ore".into())]).unwrap();
        while w.next_due_ms().is_some() {
            w.step().unwrap();
        }
        engage(&mut w, Aim::Bots);
        assert_eq!(w.observation(s, 0)["hive"]["phase"], "cleared");
        w.submit(0, &[Action::Jettison, Action::GatherTarget("ore".into())])
            .unwrap();
        while w.next_due_ms().is_some() {
            assert!(w.step().unwrap().encounter.is_none());
        }
        assert!(w.hive_target(0, Aim::Bots).is_none());
        assert_eq!(w.observation(s, 0)["containers"][1]["items"]["circuit"], 2);
    }

    #[test]
    fn seeder_is_interceptable_and_uses_real_ore() {
        let mut w = world();
        let s = find(&w, Aim::Devourers);
        w.pilots[0].record.profile_mut().system = s;
        let stock = w.mineral_stock(s, "ore");
        w.encounter(0, &Action::Undock, &Stock::new()).unwrap();
        for _ in 0..6 {
            w.complete_job();
        }
        let dest = w.galaxy().unwrap().hives.sites[&s].route.unwrap();
        assert_eq!(w.mineral_stock(s, "ore"), stock - 60);
        let mut saved = w.clone();
        engage(&mut saved, Aim::Seeder);
        saved.complete_job();
        assert!(!saved.galaxy().unwrap().hives.sites.contains_key(&dest));
        w.complete_job();
        assert_eq!(w.observation(dest, 0)["hive"]["phase"], "germinating");
        for _ in 0..30 {
            if w.frontier_due().is_none() {
                break;
            }
            w.complete_job();
        }
        assert_eq!(w.frontier_due(), None);
        assert!(w.galaxy().unwrap().hives.sites.len() <= 4);
    }

    #[test]
    fn volume_weighted_fills_fund_arms_then_a_neighboring_outpost() {
        let mut w = world();
        let home = find(&w, Aim::Pirates);
        let gate = w
            .catalog
            .frontier
            .as_ref()
            .unwrap()
            .lanes(home)
            .iter()
            .copied()
            .find(|&s| s >= w.catalog.frontier.as_ref().unwrap().core)
            .unwrap();
        let g = w.industry.frontier.as_mut().unwrap();
        for (station, price, units) in [("a", 4000, 1), ("b", 8000, 3)] {
            g.exchanges
                .entry(station.into())
                .or_default()
                .history
                .push_back(Trade {
                    at: 0,
                    item: "scanner".into(),
                    price,
                    units,
                });
        }
        let mut h = Hive::new(Aim::Pirates);
        h.loot.insert("scanner".into(), 10);
        h.route = Some(gate);
        h.ship = 50;
        g.wake(home, &mut h, 30_000);
        g.hives.save(home, h);
        w.complete_job();
        let sites = &w.galaxy().unwrap().hives.sites;
        // 10 × 70 cr × 60% pays for eight lasers and one outpost exactly.
        assert_eq!((sites[&home].arms, sites[&home].funds), (8, 0));
        assert_eq!(sites.len(), 2);
        assert!(sites.values().all(|h| h.kind == Aim::Pirates));
    }

    #[test]
    fn intercept_or_pawn_but_never_both() {
        let mut w = world();
        let home = find(&w, Aim::Pirates);
        let r = w.catalog.frontier.as_ref().unwrap();
        let gate = r
            .lanes(home)
            .iter()
            .copied()
            .find(|&s| s >= r.core)
            .unwrap();
        w.pilots[0].record.profile_mut().system = gate;
        w.pilots[0]
            .record
            .profile_mut()
            .freight
            .insert("circuit".into(), 8);
        let travel = Action::Fly(Place::Port);
        w.encounter(0, &travel, &Stock::new()).unwrap();
        let base = w.scout_base(gate).unwrap();
        assert!(w.encounter(0, &travel, &Stock::new()).is_none());
        w.now += 10_000;
        let raid = w.encounter(0, &travel, &Stock::new()).unwrap();
        assert_eq!(raid["stolen"]["circuit"], 8);
        let mut intercept = w.clone();
        engage(&mut intercept, Aim::Scout);
        while intercept.frontier_due().is_some() {
            intercept.complete_job();
        }
        assert_eq!(
            intercept.observation(gate, 0)["containers"][0]["items"]["circuit"],
            8
        );
        assert_eq!(intercept.galaxy().unwrap().hives.sites[&base].funds, 0);
        w.complete_job();
        let h = &w.galaxy().unwrap().hives.sites[&base];
        assert_eq!((h.arms, h.funds), (2, 680));
        assert!(w.galaxy().unwrap().containers.is_empty());
        w.pilots[0].record.profile_mut().system = base;
        w.pilots[0].record.profile_mut().fitted = Some("laser".into());
        w.pilots[0].record.place = Place::Field;
        engage(&mut w, Aim::Pirates);
        assert_eq!(w.observation(base, 0)["containers"][0]["items"]["laser"], 1);
        assert_eq!(w.pilots[0].credits(), 0);
        assert!(w.hive_target(0, Aim::Pirates).is_none());
    }
}
