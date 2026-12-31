use super::*;

impl Exchange {
    pub(super) fn initial_supplies() -> Stock {
        Stock::from([
            ("fuel".into(), 3200),
            ("plate".into(), 8),
            ("parts".into(), 12),
        ])
    }
    pub(super) fn home_supplies() -> Stock {
        Self::initial_supplies()
    }
    pub(super) fn seed_services(&mut self, r: &Rules, s: u32) {
        self.supplies = Self::initial_supplies();
        let local = r.resource(s);
        for (item, base) in [("copper", 400), ("titanium", 600)] {
            let imported = item != local;
            self.bid(item, 12, base + 200 * u32::from(imported));
        }
        // Finite public works tranches below the ordinary industrial bid.
        self.bid("ore", 20, 200);
        self.bid("ore", 40, 100);
        for (item, qty, price) in [
            ("fuel", 1600, 1),
            ("plate", 4, if r.has_belt(s) { 1400 } else { 1600 }),
            ("parts", 6, 600),
        ] {
            self.bid(item, qty, price);
        }
    }
    fn bid(&mut self, item: &str, units: u32, price: u32) {
        self.orders.push(Order {
            civic: false,
            id: 7 + self.orders.len() as u64,
            owner: None,
            buy: true,
            item: item.into(),
            units,
            price,
        });
    }
    // Station service revenue funds replacement orders. Match cheaper standing
    // asks immediately and coalesce unfilled demand to bound the order book.
    pub(super) fn replenish(
        &mut self,
        item: &str,
        units: u32,
        price: u32,
        now: u64,
        serial: &mut u64,
        civic: bool,
    ) {
        if let Some(o) = self.orders.iter_mut().find(|o| {
            o.owner.is_none() && o.buy && o.civic == civic && o.item == item && o.price == price
        }) {
            o.units += units;
            self.updates.push((o.id, Some(o.clone())));
        } else {
            *serial += 1;
            let id = *serial + 32;
            self.cross(
                Order {
                    civic,
                    id,
                    owner: None,
                    item: item.into(),
                    units,
                    buy: true,
                    price,
                },
                now,
            );
            let open = self
                .orders
                .iter()
                .find(|o| o.id == id)
                .map_or(0, |o| o.units);
            *self.supplies.entry(item.into()).or_default() += units - open;
        }
    }
    pub(super) fn reserve_slot(
        &mut self,
        recipe: &Recipe,
        slots: u32,
        now: u64,
        duration: u64,
    ) -> u64 {
        let times = self
            .slots
            .entry(recipe.facility.clone())
            .or_insert_with(|| vec![0; slots as usize]);
        let slot = times.iter_mut().min().unwrap();
        *slot = (*slot).max(now) + duration;
        *slot
    }
}
impl Galaxy {
    // NPCs install the same blueprints in the same queues as players.
    pub(super) fn manufacture(&mut self, key: &str, r: &Rules, now: u64) {
        let x = self.exchanges.get_mut(key).unwrap();
        let mut jobs = Vec::new();
        for name in ["fuel", "refine", "parts"] {
            let recipe = &r.recipes[name];
            while recipe.inputs.iter().all(|(k, n)| {
                x.supplies.get(k).copied().unwrap_or(0) >= *n + if k == "plate" { 4 } else { 0 }
            }) {
                for (k, n) in &recipe.inputs {
                    take(&mut x.supplies, k, *n).unwrap();
                }
                let at = x.reserve_slot(recipe, r.slots, now, recipe.ms);
                jobs.push((
                    at,
                    Job::Supply {
                        station: key.into(),
                        recipe: name.into(),
                    },
                ));
            }
        }
        for (at, j) in jobs {
            self.enqueue(at, j);
        }
    }
}
impl World {
    pub(crate) fn service(&mut self, id: usize, hull: bool, wear: bool) -> Result<u64, Failure> {
        let p = &mut self.pilots[id].record;
        let key = station(p);
        let r = self.catalog.frontier.as_ref().unwrap();
        let g = self.industry.frontier.as_mut().unwrap();
        let x = g.exchanges.entry(key.clone()).or_insert_with(|| {
            let mut x = Exchange::seed(r, p.system());
            x.book_changed = true;
            x
        });
        let damage = p.profile.as_ref().map_or(0, |v| v.damage);
        let worn = p.profile.as_ref().map_or(0, |v| v.wear);
        let mut bill = Vec::new();
        let mut cost = 0;
        for (item, n, price) in [
            ("plate", if hull { damage.div_ceil(20) } else { 0 }, 1400),
            ("parts", if wear { worn.div_ceil(25) } else { 0 }, 600),
        ] {
            if n == 0 {
                continue;
            }
            let own = n.min(
                x.accounts
                    .get(&id)
                    .and_then(|a| a.goods.get(item))
                    .copied()
                    .unwrap_or(0),
            );
            let purchase = n - own;
            let available = x.supplies.get(item).copied().unwrap_or(0);
            if available < purchase {
                return Err(Failure::InsufficientStock {
                    item: item.into(),
                    available: available + own,
                });
            }
            cost += u64::from(price) * u64::from(purchase);
            bill.push((item, own, purchase, price));
        }
        pay(p, cost)?;
        let mut install = false;
        for (k, own, n, price) in bill {
            if own > 0 {
                take(&mut x.accounts.get_mut(&id).unwrap().goods, k, own).unwrap();
                x.changed_accounts.insert(id);
            }
            if n > 0 {
                x.supplies_changed = true;
                take(&mut x.supplies, k, n).unwrap();
                // Alternate finished imports and local refining in whole batches.
                // One batch of service income must fund the entire raw bid.
                let blueprint = match k {
                    "plate" => Some("refine"),
                    _ => None,
                };
                if let Some(name) = blueprint {
                    let def = &r.recipes[name];
                    let batch = def.outputs[k];
                    let (raw, &needed) = def.inputs.first_key_value().unwrap();
                    let bid = batch * price / needed;
                    let mut count = x.usage.get(k).copied().unwrap_or(0);
                    let mut finished = 0;
                    for _ in 0..n {
                        if count < batch || bid == 0 {
                            finished += 1;
                        }
                        count = (count + 1) % (2 * batch);
                        if count == 0 && bid != 0 {
                            x.replenish(raw, needed, bid, self.now, &mut g.serial, false);
                            install = true;
                        }
                    }
                    x.usage.insert(k.into(), count);
                    if finished > 0 {
                        x.replenish(k, finished, price, self.now, &mut g.serial, false);
                    }
                } else {
                    x.replenish(k, n, price, self.now, &mut g.serial, false);
                }
            }
        }
        if install {
            g.manufacture(&key, r, self.now);
        }
        if cost > 0 {
            g.activate(&key, self.now);
        }
        g.wake_lines(&key, r, self.now);
        g.touched.insert(key);
        if hull {
            p.profile_mut().damage = 0;
        }
        if wear {
            p.profile_mut().wear = 0;
        }
        Ok(cost)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;
    #[test]
    fn shortages_are_atomic_and_services_use_personal_stock_first() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let p = &mut w.pilots[0].record;
        p.credits = 10000;
        let profile = p.profile_mut();
        profile.system = 10;
        profile.damage = 40;
        profile.wear = 30;
        w.frontier_action(0, &Collect).unwrap();
        let x = w
            .industry
            .frontier
            .as_mut()
            .unwrap()
            .exchanges
            .get_mut("10/Port")
            .unwrap();
        x.supplies.remove("parts");
        x.accounts
            .get_mut(&0)
            .unwrap()
            .goods
            .insert("plate".into(), 1);
        w.pilots[0].record.place = Place::Shipyard;
        let before = w.frontier_state();
        assert!(w.frontier_action(0, &Repair).is_err());
        assert_eq!(w.frontier_state(), before);
        assert_eq!(w.pilots[0].credits(), 10000);
        w.frontier_action(0, &RepairHull).unwrap();
        assert_eq!(w.pilots[0].credits(), 8600);
        let p = w.pilots[0].record.profile.as_ref().unwrap();
        assert_eq!((p.damage, p.wear), (0, 30));
        let x = w
            .industry
            .frontier
            .as_mut()
            .unwrap()
            .exchanges
            .get_mut("10/Port")
            .unwrap();
        x.accounts
            .get_mut(&0)
            .unwrap()
            .goods
            .insert("parts".into(), 2);
        w.frontier_action(0, &RepairWear).unwrap();
        assert_eq!(w.pilots[0].credits(), 8600);
        assert_eq!(w.pilots[0].record.profile.as_ref().unwrap().wear, 0);
    }
    #[test]
    fn marginal_bid_declines_and_sales_feed_shared_production() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let p = &mut w.pilots[0].record;
        p.profile_mut().system = 50;
        w.frontier_action(0, &Collect).unwrap();
        let g = w.industry.frontier.as_mut().unwrap();
        g.regional_ore = 91;
        let x = g.exchanges.get_mut("50/Port").unwrap();
        x.accounts
            .get_mut(&0)
            .unwrap()
            .goods
            .insert("ore".into(), 91);
        w.frontier_action(
            0,
            &Limit {
                item: "ore".into(),
                units: 91,
                buy: false,
                price: 100,
            },
        )
        .unwrap();
        let x = &w.galaxy().unwrap().exchanges["50/Port"];
        assert_eq!(
            x.history
                .iter()
                .map(|t| (t.units, t.price))
                .collect::<Vec<_>>(),
            [(30, 400), (20, 200), (40, 100)]
        );
        assert!(x.orders.iter().any(|o| o.owner == Some(0) && o.units == 1));
        assert_eq!(w.ore_balance().consumed, 0);
        assert_eq!(x.slots["refinery"].len(), 2);
        while w.frontier_due().is_some() {
            w.complete_job();
        }
        let x = &w.galaxy().unwrap().exchanges["50/Port"];
        assert_eq!(x.supplies["parts"], 126);
        assert_eq!(json!(x.district)["consumed"]["parts"], 6);
        assert_eq!(w.ore_balance().consumed, 90);
        assert_eq!(w.ore_balance().circulating, 1);
        w.validate_frontier().unwrap();
    }

    #[test]
    fn depot_deliveries_replace_consumed_fuel_without_touching_station_stock() {
        let mut w = World::new(vec![Pilot::new(0); 2]);
        for p in &mut w.pilots {
            p.record.profile_mut().system = 50;
        }
        w.frontier_action(1, &Collect).unwrap();
        for p in &mut w.pilots {
            p.record.place = Place::FuelDepot;
        }
        w.pilots[0].record.credits = 320000;
        w.pilots[1].record.profile_mut().fitted = Some("tanker".into());
        for _ in 0..100 {
            for _ in 0..8 {
                w.pilots[0].record.fuel = 800;
                w.refuel(0).unwrap();
            }
            w.pilots[0].record.fuel = 800;
            assert!(w.refuel(0).is_err());
            w.pilots[1].record.fuel = 3200;
            w.frontier_action(
                1,
                &SupplyFuel {
                    units: 3200,
                    min_price: 1,
                },
            )
            .unwrap();
            assert_eq!(
                w.galaxy().unwrap().exchanges["50/Port"].supplies["fuel"],
                3200
            );
        }
        assert_eq!(w.pilots[0].credits(), 0);
        assert_eq!(w.pilots[1].credits(), 320000);
    }
}
