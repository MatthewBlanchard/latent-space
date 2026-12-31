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
// Cumulative weights by starting stock. The immutable index is shared across
// all payouts, so an idle galaxy never needs a refill scan.
pub(super) type Geology = BTreeMap<&'static str, Vec<(u64, u32)>>;
type Items = BTreeMap<String, catalog::Item>;

#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct Recovery {
    pending: BTreeMap<u64, Stock>,
    paid: BTreeMap<String, u64>,
    bonus: BTreeMap<String, u64>,
    pub field_returns: BTreeMap<String, u64>,
    #[serde(skip)]
    pub dirty: bool,
}
impl Recovery {
    pub fn ore_consumed(&self) -> u64 {
        self.paid.get("ore").copied().unwrap_or(0)
            + self
                .pending
                .values()
                .map(|stock| u64::from(stock.get("ore").copied().unwrap_or(0)))
                .sum::<u64>()
    }
}
impl Rules {
    /// Opening [iron, specialty] amounts for a regional or surveyed site.
    pub fn initial_reserve(&self, site: u32) -> [u32; 2] {
        let n = self.capacity(site);
        [n.div_ceil(2), n / 2]
    }
    fn sites(&self, item: &str) -> &[(u64, u32)] {
        self.geology
            .get_or_init(|| {
                let mut index = Geology::new();
                for site in 1..3 * self.systems {
                    if !self.has_belt(site % self.systems) {
                        continue;
                    }
                    for (k, n) in ["ore", self.resource(site)]
                        .into_iter()
                        .zip(self.initial_reserve(site))
                    {
                        let sites = index.entry(k).or_default();
                        let total = sites.last().map_or(0, |p| p.0);
                        sites.push((total + u64::from(n), site));
                    }
                }
                index
            })
            .get(item)
            .map_or(&[], Vec::as_slice)
    }
    fn earned(&self, item: &str, home: u32, paid: u64) -> u64 {
        let total = self.sites(item).last().map_or(0, |p| p.0);
        let cap = (total + u64::from(home)) * u64::from(self.growth_limit_percent) / 100;
        (paid.saturating_mul(u64::from(self.surplus_percent)) / 100).min(cap)
    }
}
impl Galaxy {
    // One FIFO marker per time bucket, even if many factories finish together.
    pub(crate) fn schedule_return(&mut self, now: u64, r: &Rules, item: &str, n: u32) {
        if n == 0 {
            return;
        }
        let at = (now / r.recovery_ms + 2) * r.recovery_ms;
        let stock = self.recovery.pending.entry(at).or_default();
        let first = stock.is_empty();
        *stock.entry(item.into()).or_default() += n;
        self.recovery.dirty = true;
        if first {
            self.enqueue(at, Job::Renew);
        }
    }
    pub(super) fn release_resources(
        &mut self,
        now: u64,
        r: &Rules,
        items: &Items,
        field: &mut Stock,
    ) {
        let pool = self.recovery.pending.remove(&now).unwrap();
        self.recovery.dirty = true;
        for (item, n) in pool {
            let home = items[&item].field_stock;
            let sites = r.sites(&item);
            let paid = self.recovery.paid.entry(item.clone()).or_default();
            *paid += u64::from(n);
            // Apply fractional credit across batches, never across materials.
            let earned = r.earned(&item, home, *paid);
            let previous = self
                .recovery
                .bonus
                .insert(item.clone(), earned)
                .unwrap_or(0);
            let bonus = (earned - previous) as u32;
            // The field uses separate storage but participates in the same weighted draw.
            let regional = sites.last().map_or(0, |p| p.0);
            let weight = regional + u64::from(home);
            let mut left = n + bonus;
            // Bound patch and sensor fan-out independently of batch size.
            let parcel = left.div_ceil(32).max(20);
            while left > 0 {
                let units = left.min(parcel);
                let key = r.hash((*paid as u32).wrapping_add(left)) % weight;
                if key >= regional {
                    *field.get_mut(&item).unwrap() += units;
                    *self.recovery.field_returns.entry(item.clone()).or_default() +=
                        u64::from(units);
                    left -= units;
                    continue;
                }
                let site = sites[sites.partition_point(|&(end, _)| end <= key)].1;
                let stock = self
                    .reserves
                    .entry(site)
                    .or_insert_with(|| r.initial_reserve(site));
                stock[usize::from(item != "ore")] += units;
                self.changed_sites.insert(site);
                left -= units;
            }
        }
    }
    pub(super) fn validate_resources(
        &self,
        r: &Rules,
        items: &Items,
        now: u64,
    ) -> anyhow::Result<()> {
        let valid = |k: &str| items.get(k).is_some_and(|v| !v.manufactured);
        let mut markers = self.jobs.iter().flat_map(|(&at, jobs)| {
            jobs.iter()
                .filter_map(move |j| matches!(j, Job::Renew).then_some(at))
        });
        ensure!(
            markers.by_ref().eq(self.recovery.pending.keys().copied()),
            "unmatched resource return"
        );
        for (&at, pool) in &self.recovery.pending {
            ensure!(
                at >= now
                    && at.is_multiple_of(r.recovery_ms)
                    && at - now <= 2 * r.recovery_ms
                    && !pool.is_empty()
                    && pool.iter().all(|(k, n)| valid(k) && *n > 0),
                "invalid resource pool"
            );
        }
        ensure!(
            self.recovery.paid.len() == self.recovery.bonus.len()
                && self.recovery.paid.iter().all(|(k, &paid)| valid(k)
                    && self.recovery.bonus.get(k)
                        == Some(&r.earned(k, items[k].field_stock, paid)))
                && self.recovery.field_returns.iter().all(|(k, &n)| valid(k)
                    && items[k].field_stock > 0
                    && self
                        .recovery
                        .paid
                        .get(k)
                        .is_some_and(|&paid| n <= paid + self.recovery.bonus[k])),
            "invalid resource ledger"
        );
        ensure!(
            self.reserves
                .keys()
                .all(|&s| s > 0 && s < 3 * r.systems && r.has_belt(s % r.systems)),
            "invalid reserve site"
        );
        Ok(())
    }
}
impl World {
    pub(crate) fn reserve(&self, site: u32) -> [u32; 2] {
        self.galaxy()
            .and_then(|g| g.reserves.get(&site))
            .copied()
            .unwrap_or_else(|| {
                self.catalog
                    .frontier
                    .as_ref()
                    .unwrap()
                    .initial_reserve(site)
            })
    }
    pub(crate) fn deposit_remaining(&self, site: u32) -> u32 {
        self.reserve(site).into_iter().sum()
    }
    pub(crate) fn mineral_stock(&self, site: u32, item: &str) -> u32 {
        if site == 0 {
            return self.field[item];
        }
        let r = self.catalog.frontier.as_ref().unwrap();
        if item != "ore" && item != r.resource(site) {
            return 0;
        }
        self.reserve(site)[usize::from(item != "ore")]
    }
    pub(crate) fn extract(&mut self, site: u32, item: &str, n: u32) {
        let mut stock = self.reserve(site);
        stock[usize::from(item != "ore")] -= n;
        let g = self.industry.frontier.as_mut().unwrap();
        g.reserves.insert(site, stock);
        g.changed_sites.insert(site);
    }
}
impl Rules {
    pub(super) fn density(&self, s: u32) -> u64 {
        let roll = self.hash(s) >> 32;
        if s % self.systems < self.core {
            // Keep existing core survey sites unchanged.
            80 + roll % 51 + 15 * u64::from(s >= self.systems)
        } else if self.rich(s) {
            300 + roll % 101
        } else {
            130 + roll % 121
        }
    }
    pub(super) fn deposit(&self, s: u32) -> Value {
        json!({"size":self.capacity(s),"density_percent":self.density(s),"materials":["ore",self.resource(s)]})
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
        self.extract(s, key, n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mining_economics() {
        let c = Catalog::bundled();
        let r = c.frontier.as_ref().unwrap();
        let mut counts = [0; 4];
        let mut iron = [0u64; 4];
        let mut eligible = 0;
        for &(_, site) in r.sites("ore") {
            let system = site % r.systems;
            let tier = if system < r.core {
                usize::from(site >= r.systems)
            } else {
                eligible += usize::from(r.network().deep[system as usize]);
                if r.rich(site) {
                    assert!(r.network().deep[system as usize]);
                    3
                } else {
                    2
                }
            };
            let (capacity, density) = [
                (100..=300, 80..=130),
                (200..=600, 95..=145),
                (200..=600, 130..=250),
                (1000..=3000, 300..=400),
            ][tier]
                .clone();
            assert!(capacity.contains(&r.capacity(site)));
            assert!(density.contains(&r.density(site)));
            counts[tier] += 1;
            iron[tier] += u64::from(r.initial_reserve(site)[0]);
        }
        assert!(counts[3] > eligible / 40 && counts[3] < eligible / 10);
        println!(
            "Public core, surveyed core, wild, rich: {counts:?} sites, {iron:?} iron. Deep candidates: {eligible}. Home: {}",
            c.items["ore"].field_stock
        );
        // Model a full load at a fixed 2 credits per ore, including docking
        // and sale. Constant skill, no wear, refueling time or market slippage.
        let ore = &c.items["ore"];
        for ship in ["kestrel", "excavator", "atlas"] {
            let hull = &c.ships[ship];
            let travel = hull.travel();
            let units = hull.cargo_volume / ore.volume;
            let cycles = units.div_ceil(ore.units_per_cycle);
            for (density, jumps) in [
                (100, 0),
                (105, 0),
                (120, 1),
                (190, 1),
                (250, 1),
                (190, 0),
                (350, 0),
                (350, 1),
                (400, 0),
            ] {
                let ms = 2250
                    + travel.flight_ms * (2 + 6 * jumps)
                    + cycles * (hull.gather_ms * 100).div_ceil(density);
                let fuel = 2 * (travel.fuel_cost + jumps * travel.jump_fuel);
                let net = units * 200 - fuel * c.fuel_price;
                println!(
                    "{ship} density={density} jumps={jumps} trip={ms}ms fuel={fuel} net/hr={:.0}",
                    f64::from(net) * 36000.0 / f64::from(ms)
                );
            }
        }
    }

    #[test]
    fn idle_time_never_refills_a_deposit() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let site = 100;
        let specialty = w.catalog.frontier.as_ref().unwrap().resource(site);
        let other = w.mineral_stock(site, specialty);
        w.extract(site, "ore", w.mineral_stock(site, "ore"));
        w.now = 86_400_000;
        assert_eq!(w.mineral_stock(site, "ore"), 0);
        assert_eq!(w.mineral_stock(site, specialty), other);
        assert!(w.frontier_due().is_none());
    }
    #[test]
    fn fractional_returns_survive_rounds_and_stop_growing_at_the_material_limit() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let catalog = w.catalog.clone();
        let r = catalog.frontier.as_ref().unwrap();
        let total = |w: &World, k: &str| -> u64 {
            r.sites(k)
                .iter()
                .map(|&(_, site)| u64::from(w.mineral_stock(site, k)))
                .sum::<u64>()
                + u64::from(w.field[k])
        };
        let start = total(&w, "copper");
        let iron = total(&w, "ore");
        let titanium = total(&w, "titanium");
        // Mine and consume a complete copper inventory repeatedly. There
        // must be no bonus on the third turn, even in newly seeded pockets.
        for turn in 1..=3 {
            for &(_, site) in r.sites("copper") {
                let n = w.mineral_stock(site, "copper");
                w.extract(site, "copper", n);
                w.industry
                    .frontier
                    .as_mut()
                    .unwrap()
                    .schedule_return(w.now, r, "copper", n);
            }
            assert_eq!(total(&w, "copper"), 0);
            let g = w.galaxy().unwrap();
            assert_eq!(g.jobs.len(), 1);
            assert_eq!(g.jobs.values().next().unwrap().len(), 1);
            assert_eq!(w.frontier_due(), Some(w.now + 120000));
            assert!(matches!(w.complete_job(), Job::Renew));
            assert_eq!(
                total(&w, "copper"),
                start + if turn == 1 { start / 20 } else { start / 10 }
            );
            assert_eq!(total(&w, "ore"), iron);
            assert_eq!(total(&w, "titanium"), titanium);
            assert!(w.frontier_due().is_none());
            assert!(
                w.galaxy()
                    .unwrap()
                    .reserves
                    .keys()
                    .all(|&s| r.has_belt(s % r.systems) && r.resource(s) == "copper")
            );
            w.validate_frontier().unwrap();
        }
    }

    #[test]
    fn small_orders_accumulate_fractional_credit_only_for_their_material() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let catalog = w.catalog.clone();
        let r = catalog.frontier.as_ref().unwrap();
        let site = r.sites("titanium")[0].1;
        w.extract(site, "titanium", 20);
        for count in 1..=20 {
            let g = w.industry.frontier.as_mut().unwrap();
            g.schedule_return(w.now, r, "titanium", 1);
            w.complete_job();
            assert_eq!(w.galaxy().unwrap().recovery.bonus["titanium"], count / 20);
        }
        let delta: i64 = w
            .galaxy()
            .unwrap()
            .reserves
            .iter()
            .map(|(&s, q)| i64::from(q[1]) - i64::from(r.initial_reserve(s)[1]))
            .sum();
        assert_eq!(delta, 1);
        assert!(w.galaxy().unwrap().reserves.len() > 2);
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
