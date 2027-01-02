//! Activity funds a bounded public works budget. One review per active
//! station per minute, no periodic scan of the galaxy or idle stations.
use super::*;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct District {
    pub(super) treasury: u64,
    pub(super) economy: economy::Economy,
    pub(super) released: u64,
    taxes: u64,
    issued: u64,
    sales: u64,
    part_remainder: u32,
    procurement: u64,
    pub(super) reserved: u64,
    spent: u64,
    #[serde(default)]
    savings: u64,
    pub(super) projects: u64,
    project_progress: u32,
    consumed: Stock,
    mined: u64,
    freight: u64,
    review: Option<u64>,
    rent_remainder: u32,
}
impl District {
    pub(super) fn scheduled(&self) -> bool {
        self.review.is_some()
    }
    pub(super) fn balanced(&self) -> bool {
        let e = &self.economy;
        self.treasury + self.reserved + self.spent + e.balances() + e.exports
            == e.opening + self.issued + self.taxes + self.sales + e.investment + e.imports
    }
    pub(super) fn new(founder: Option<usize>, opening: u64) -> Self {
        Self {
            treasury: opening,
            economy: economy::Economy::new(founder, opening),
            ..Default::default()
        }
    }
    pub(super) fn sales_income(&mut self, n: u64) {
        self.sales += n;
        self.treasury += n;
    }
    pub(super) fn pay_bid(&mut self, units: u32, limit: u32, price: u32) {
        let cost = u64::from(price) * u64::from(units);
        let held = u64::from(limit) * u64::from(units);
        self.reserved -= held;
        self.spent += cost;
        let amount = held - cost;
        self.savings += amount;
        self.treasury += amount;
    }
    fn civilian_output(&mut self, parts: u32) {
        // A service batch earns up to 20 credits of civilian income. Fund
        // production only after six parts actually leave the economy.
        self.part_remainder += parts;
        // A monetary backstop for resident services. Escrow and retained
        // earnings count as money, so posting an order cannot create a grant.
        let money = self.treasury + self.reserved + self.economy.balances();
        let ceiling = 25000 * u64::from(self.economy.scale());
        let grant = (u64::from(self.part_remainder / 6) * 2000).min(ceiling.saturating_sub(money));
        self.part_remainder %= 6;
        self.issued += grant;
        self.treasury += grant;
    }
    pub(super) fn tax(&mut self, n: u64) {
        self.treasury += n;
        self.taxes += n;
    }
    pub(super) fn rent_tax(&mut self, n: u32) -> u32 {
        let total = self.rent_remainder + n;
        self.rent_remainder = total % 20;
        self.tax(u64::from(total / 20));
        total / 20
    }
}
impl Galaxy {
    pub(super) fn activate(&mut self, key: &str, now: u64) {
        let Some(c) = self
            .exchanges
            .get_mut(key)
            .and_then(|x| x.district.as_mut())
        else {
            return;
        };
        if c.review.is_none() {
            let at = now + 60_000;
            c.review = Some(at);
            self.exchanges.get_mut(key).unwrap().civic_changed = true;
            self.enqueue(
                at,
                Job::Review {
                    station: key.into(),
                },
            );
        }
    }
}
impl Exchange {
    pub(super) fn valid_procurement(&self) -> bool {
        let Some(d) = &self.district else {
            return false;
        };
        let mut held = 0u128;
        for order in self.orders.iter().filter(|o| o.civic) {
            if order.owner.is_some() || !economy::traded(&order.item) {
                return false;
            }
            if !order.buy {
                continue;
            }
            held += u128::from(order.units) * u128::from(order.price);
        }
        held == u128::from(d.reserved)
            && held + u128::from(d.spent) + u128::from(d.savings) + u128::from(d.released)
                == u128::from(d.procurement)
    }
    fn use_stock(&mut self, item: &str, units: u32) -> u32 {
        let n = self.supplies.get(item).copied().unwrap_or(0).min(units);
        if n > 0 {
            take(&mut self.supplies, item, n).unwrap();
            *self
                .district
                .as_mut()
                .unwrap()
                .consumed
                .entry(item.into())
                .or_default() += n;
        }
        n
    }
    pub(super) fn public_bid(
        &mut self,
        item: &str,
        target: u32,
        price: u32,
        now: u64,
        serial: &mut u64,
    ) {
        let open = self
            .orders
            .iter()
            .filter(|o| o.owner.is_none() && o.buy && o.item == item)
            .fold(0u32, |n, o| n.saturating_add(o.units));
        let stock = self.supplies.get(item).copied().unwrap_or(0);
        let c = self.district.as_mut().unwrap();
        let n = target.saturating_sub(open.saturating_add(stock)).min(
            (c.treasury / u64::from(price)).min(if item == "fuel" { 10000 } else { 100 }) as u32,
        );
        if n == 0 || self.orders.len() >= 4096 {
            return;
        }
        let cost = u64::from(n) * u64::from(price);
        c.treasury -= cost;
        c.procurement += cost;
        c.reserved += cost;
        self.replenish(item, n, price, now, serial, true);
    }
}
impl World {
    pub(super) fn civic_review(&mut self, key: &str) {
        let (system, _) = key.split_once('/').unwrap();
        let s = system.parse::<u32>().unwrap();

        let r = self.catalog.frontier.as_ref().unwrap();
        let site = if s == 0 { r.systems } else { s };
        let available = if r.has_belt(s) {
            self.mineral_stock(site, "ore")
        } else {
            0
        };
        let g = self.industry.frontier.as_mut().unwrap();
        let x = g.exchanges.get_mut(key).unwrap();
        x.district.as_mut().unwrap().review = None;
        x.supplies_changed = true;
        g.touched.insert(key.into());
        x.recall_surplus();
        let scale = x.district.as_ref().unwrap().economy.scale();
        // Finished maintenance supplies actually leave circulation. Larger
        // settlements support more residents and larger construction orders.

        let parts = x.use_stock("parts", 6 * scale);
        x.district.as_mut().unwrap().civilian_output(parts);
        let fuel = x.use_stock("fuel", scale * 100);
        let consumed = ["copper", "titanium", "prism"].map(|item| (item, x.use_stock(item, scale)));
        // Completed service work counts across deliveries. Without a spare
        // plate at most one project can wait for construction.
        let target = 6 * scale;
        let d = x.district.as_mut().unwrap();
        d.project_progress += parts;
        if d.project_progress >= target && x.supplies.get("plate").copied().unwrap_or(0) > 2 {
            d.project_progress -= target;
            d.projects += 1;
            x.use_stock("plate", 1);
        } else {
            d.project_progress = d.project_progress.min(target);
        }
        x.forecast(r, s, parts, fuel);
        let stock = x.supplies.get("parts").copied().unwrap_or(0);
        let bids = &x.district.as_ref().unwrap().economy.bids;

        // Import a surplus from a neighboring station before sending a mining crew.
        let missing = ["fuel", "parts", "plate"].into_iter().find(|k| {
            x.supplies.get(*k).copied().unwrap_or(0) < if *k == "fuel" { 300 } else { 3 }
        });
        let low = !x
            .orders
            .iter()
            .any(|o| !o.buy && o.item == "ore" && o.price <= bids["ore"])
            && stock < 6
            && x.supplies.get("plate").copied().unwrap_or(0) <= 4
            && x.supplies.get("ore").copied().unwrap_or(0) < 5;
        let mut dispatched = false;
        let units = if missing == Some("fuel") { 500 } else { 5 };
        let budget = x.district.as_ref().unwrap().treasury;
        let ceiling = missing.map_or(0, |k| {
            x.district.as_ref().unwrap().economy.willing(k, units)
        });
        // Citizen freight pays the exporting port for goods and propellant.
        // Only a genuine surplus trades and both cash legs settle at dispatch.
        let fallback = missing.map_or(0, |k| bids[k]);
        let quote = |from: &Exchange, k: &str| {
            let e = &from.district.as_ref().unwrap().economy;
            u64::from(e.service_price(k, fallback)) * u64::from(units) * 3 / 4
                + u64::from(e.service_price("fuel", 1)) * 100
        };
        if let Some(item) = missing
            && let Some(peer) = r.lanes(s).iter().map(|n| format!("{n}/Port")).find(|key| {
                g.exchanges.get(key).is_some_and(|from| {
                    quote(from, item) <= budget.min(ceiling)
                        && from.supplies.get(item).copied().unwrap_or(0)
                            >= if item == "fuel" { 1200 } else { 12 }
                        && from.supplies.get("fuel").copied().unwrap_or(0) >= 200
                })
            })
        {
            let payment = quote(&g.exchanges[&peer], item);
            let dest = g.exchanges.get_mut(key).unwrap().district.as_mut().unwrap();
            dest.treasury -= payment;
            dest.economy.exports += payment;
            let from = g.exchanges.get_mut(&peer).unwrap();
            let d = from.district.as_mut().unwrap();
            d.treasury += payment;
            d.economy.imports += payment;
            take(&mut from.supplies, item, units).unwrap();
            from.use_stock("fuel", 100);
            from.supplies_changed = true;
            g.touched.insert(peer);
            g.exchanges
                .get_mut(key)
                .unwrap()
                .district
                .as_mut()
                .unwrap()
                .economy
                .incoming(item, units);
            g.enqueue(
                self.now + 10_000,
                Job::Freight {
                    station: key.into(),
                    item: item.into(),
                    units,
                },
            );
            dispatched = true;
        }
        let x = g.exchanges.get_mut(key).unwrap();
        let mine = !dispatched
            && low
            && available >= 5
            && x.supplies.get("fuel").copied().unwrap_or(0) >= 100;
        if mine {
            x.use_stock("fuel", 100);
            x.district.as_mut().unwrap().economy.incoming("ore", 5);
            x.district.as_mut().unwrap().mined += 5;
            g.regional_ore += 5;
            g.enqueue(
                self.now + 30_000,
                Job::Freight {
                    station: key.into(),
                    item: "ore".into(),
                    units: 5,
                },
            );
        }
        let x = g.exchanges.get_mut(key).unwrap();
        let fills = x.executions.len();
        x.plan(self.now, &mut g.serial);
        let progress = parts > 0 || x.executions.len() > fills;
        g.migrate(key, r.lanes(s));
        g.manufacture(key, r, self.now);
        let x = g.exchanges.get_mut(key).unwrap();
        x.sell_surplus(self.now, &mut g.serial);
        let repeat = (progress || x.district.as_ref().unwrap().economy.pending_parts())
            && x.orders.iter().any(|o| {
                !o.buy
                    && o.owner.is_some()
                    && matches!(o.item.as_str(), "plate" | "parts")
                    && o.price <= x.district.as_ref().unwrap().economy.bids[&o.item]
            });

        g.wake_lines(key, r, self.now);
        // A port with adequate inventory may have no input bid. Continue
        // while service work draws down that buffer, so suppliers waiting
        // for demand need not submit dummy orders to wake the district.
        let x = &g.exchanges[key];
        let waiting_for_inputs = x
            .orders
            .iter()
            .any(|o| o.buy && o.owner.is_none() && matches!(o.item.as_str(), "ore" | "plate"));
        let drawing_down = !waiting_for_inputs
            && (parts > 0 || x.district.as_ref().unwrap().economy.pending_parts());
        if repeat || drawing_down {
            g.activate(key, self.now);
        }
        for (item, n) in consumed {
            if n > 0 {
                g.schedule_return(self.now, r, item, n);
            }
        }
        if mine {
            self.extract(site, "ore", 5);
        }
    }
}
impl Exchange {
    pub(super) fn has_review(&self, at: u64) -> bool {
        self.district.as_ref().is_some_and(|c| c.review == Some(at))
    }
    pub(super) fn receive(&mut self, n: u32) {
        self.district.as_mut().unwrap().freight += u64::from(n);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;
    #[test]
    fn mixed_price_level_only_debits_the_funding_source_that_filled() {
        let mut w = World::new(vec![Pilot::new(0)]);
        w.frontier_action(0, &Collect).unwrap();
        let g = w.industry.frontier.as_mut().unwrap();
        let x = g.exchanges.get_mut("0/Port").unwrap();
        x.supplies.remove("parts");
        x.accounts
            .get_mut(&0)
            .unwrap()
            .goods
            .insert("parts".into(), 6);
        x.replenish("parts", 2, 90, 0, &mut g.serial, false);
        x.public_bid("parts", 6, 90, 0, &mut g.serial);
        assert_eq!(x.district.as_ref().unwrap().reserved, 360);
        assert!(x.valid_procurement());
        let sell = |units| Limit {
            item: "parts".into(),
            buy: false,
            units,
            price: 80,
        };
        w.frontier_action(0, &sell(3)).unwrap();
        let x = &w.galaxy().unwrap().exchanges["0/Port"];
        let d = x.district.as_ref().unwrap();
        assert_eq!((d.spent, d.reserved, d.savings), (90, 270, 0));
        assert_eq!(x.accounts[&0].credits, 270);
        assert!(x.valid_procurement());
        let mut corrupt = x.clone();
        corrupt.orders.iter_mut().find(|o| o.civic).unwrap().units += 1;
        assert!(!corrupt.valid_procurement());
        w.frontier_action(0, &sell(3)).unwrap();
        let x = &w.galaxy().unwrap().exchanges["0/Port"];
        assert!(x.valid_procurement());
        let d = x.district.as_ref().unwrap();
        assert_eq!((d.spent, d.reserved, d.savings), (360, 0, 0));
    }

    #[test]
    fn partial_deliveries_complete_one_project_and_preserve_the_repair_floor() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let key = "0/Port";
        for (plates, parts, expected, progress) in [
            (2, 3, 0, 3),
            (2, 6, 0, 6),
            (3, 0, 1, 0),
            (4, 3, 1, 3),
            (4, 5, 2, 2),
        ] {
            let x = w
                .industry
                .frontier
                .as_mut()
                .unwrap()
                .exchanges
                .get_mut(key)
                .unwrap();
            x.supplies.insert("parts".into(), parts);
            x.supplies.insert("plate".into(), plates);
            w.civic_review(key);
            let x = &w.galaxy().unwrap().exchanges[key];
            let d = x.district.as_ref().unwrap();
            assert_eq!((d.projects, d.project_progress), (expected, progress));
            assert_eq!(
                u64::from(d.consumed.get("plate").copied().unwrap_or(0)),
                expected
            );
            assert!(x.supplies["plate"] >= 2);
        }
    }

    #[test]
    fn finished_parts_respect_escrow_and_private_price_priority() {
        let mut w = World::new(vec![Pilot::new(0), Pilot::new(0)]);
        for id in 0..2 {
            w.frontier_action(id, &Collect).unwrap();
        }
        let g = w.industry.frontier.as_mut().unwrap();
        let x = g.exchanges.get_mut("0/Port").unwrap();
        x.supplies.remove("parts");
        x.district.as_mut().unwrap().treasury = 2 * 90 + 89;
        x.public_bid("parts", 6, 90, 0, &mut g.serial);
        x.public_bid("parts", 6, 90, 0, &mut g.serial);
        assert_eq!(x.district.as_ref().unwrap().treasury, 89);
        assert_eq!(
            x.orders
                .iter()
                .filter(|o| o.item == "parts")
                .map(|o| o.units)
                .sum::<u32>(),
            2
        );
        x.accounts
            .get_mut(&0)
            .unwrap()
            .goods
            .insert("parts".into(), 4);
        w.pilots[1].record.credits = 100;
        let order = |buy, units, price| Limit {
            buy,
            item: "parts".into(),
            units,
            price,
        };
        w.frontier_action(1, &order(true, 1, 100)).unwrap();
        w.frontier_action(0, &order(false, 4, 80)).unwrap();
        let x = &w.galaxy().unwrap().exchanges["0/Port"];
        assert_eq!(x.accounts[&1].goods["parts"], 1);
        assert_eq!(x.accounts[&0].credits, 280);
        assert_eq!(x.supplies["parts"], 2);
        assert_eq!(
            x.orders.iter().find(|o| o.owner == Some(0)).unwrap().units,
            1
        );
        assert_eq!(x.district.as_ref().unwrap().procurement, 180);
    }

    #[test]
    fn splitting_offers_preserves_settlement_and_unpriced_demand_sleeps() {
        fn run(lots: &[u32], price: u32) -> (u64, u64, u32) {
            let mut w = World::new(vec![Pilot::new(0)]);
            w.frontier_action(0, &Collect).unwrap();
            let x = w
                .industry
                .frontier
                .as_mut()
                .unwrap()
                .exchanges
                .get_mut("0/Port")
                .unwrap();
            x.accounts
                .get_mut(&0)
                .unwrap()
                .goods
                .insert("parts".into(), 12);
            for &units in lots {
                w.frontier_action(
                    0,
                    &Limit {
                        buy: false,
                        item: "parts".into(),
                        price,
                        units,
                    },
                )
                .unwrap();
            }
            for _ in 0..32 {
                if w.frontier_due().is_none() {
                    break;
                }
                w.complete_job();
                w.frontier_patch();
            }
            assert_eq!(w.frontier_due(), None);
            let x = &w.galaxy().unwrap().exchanges["0/Port"];
            let d = x.district.as_ref().unwrap();
            assert!(d.balanced());
            (
                x.accounts[&0].credits,
                d.treasury,
                x.orders
                    .iter()
                    .filter(|o| o.owner == Some(0))
                    .map(|o| o.units)
                    .sum(),
            )
        }
        let whole = run(&[12], 80);
        assert_eq!(whole.0, 960);
        assert_eq!(whole.2, 0);
        assert_eq!(whole, run(&[1; 12], 80));
        let expensive = run(&[12], 100_000_000);
        assert_eq!((expensive.0, expensive.2), (0, 12));
    }

    #[test]
    fn real_freight_precedes_new_extraction() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let r = w.catalog.frontier.as_ref().unwrap();
        let source = *r.lanes(25).iter().find(|&&n| n < r.core && n != 0).unwrap();
        let port = format!("{source}/Port");
        for system in [25, source] {
            w.pilots[0].record.profile_mut().system = system;
            w.frontier_action(0, &Collect).unwrap();
        }
        let g = w.industry.frontier.as_mut().unwrap();
        g.exchanges
            .get_mut("25/Port")
            .unwrap()
            .supplies
            .remove("parts");
        g.exchanges
            .get_mut(&port)
            .unwrap()
            .supplies
            .insert("parts".into(), 25);
        g.exchanges
            .get_mut("25/Port")
            .unwrap()
            .supplies
            .insert("plate".into(), 4);
        g.activate("25/Port", 0);
        w.complete_job();
        let g = w.galaxy().unwrap();
        assert_eq!(g.exchanges[&port].supplies["parts"], 20);
        assert_eq!(g.exchanges[&port].supplies["fuel"], 3100);
        assert_eq!(g.regional_ore, 0);
        assert!(matches!(w.complete_job(),Job::Freight{ref item,..} if item=="parts"));
        let g = w.industry.frontier.as_mut().unwrap();
        let x = g.exchanges.get_mut(&port).unwrap();
        x.supplies.remove("parts");
        let dest = g.exchanges.get_mut("25/Port").unwrap();
        dest.supplies.remove("parts");
        dest.supplies.insert("plate".into(), 4);
        g.activate("25/Port", w.now);
        while w.frontier_due().is_some() {
            w.complete_job();
        }
        assert_eq!(w.galaxy().unwrap().regional_ore, 5);
        assert_eq!(w.ore_balance().consumed, 5);
        w.validate_frontier().unwrap();
    }
    #[test]
    fn mixed_supply_restarts_private_trade_after_shutdown() {
        use Action::{Dock, Fly, GatherTarget, Refuel, Undock};
        fn act(w: &mut World, id: usize, actions: &[Action]) {
            w.submit(id, actions).unwrap();
            while let Some(receipt) = w.step() {
                assert!(receipt.outcome.is_ok(), "{receipt:?}");
                w.frontier_patch();
            }
        }
        fn cmd(c: Command) -> Action {
            Action::Frontier(Box::new(c))
        }
        fn order(item: &str, units: u32, price: u32, buy: bool) -> Action {
            cmd(Limit {
                item: item.into(),
                units,
                price: if item == "fuel" { price } else { price * 100 },
                buy,
            })
        }
        fn trip(w: &mut World, id: usize, item: &str) {
            act(
                w,
                id,
                &[
                    Undock,
                    Fly(Place::Field),
                    GatherTarget(item.into()),
                    Fly(Place::FuelDepot),
                    Dock,
                    Refuel,
                    Undock,
                    Fly(Place::Port),
                    Dock,
                ],
            );
            let units = w.pilots[id].quantity(item);
            act(
                w,
                id,
                &[cmd(Unload {
                    item: item.into(),
                    units,
                })],
            );
        }
        let mut w = World::new(vec![Pilot::new(0); 3]);
        let r = w.catalog.frontier.as_ref().unwrap();
        let s = (1..r.core)
            .find(|&s| r.has_belt(s) && r.resource(s) == "ice" && r.capacity(s) > 225)
            .unwrap();
        let key = format!("{s}/Port");
        // Concentrate finite reserves at the fixture port for 18 hours of
        // local trade. Move the same amount out of other ice belts.
        let mut stock = w.reserve(s);
        let donors = (r.core..r.systems)
            .filter(|&site| r.has_belt(site) && r.resource(site) == "ice")
            .take(24)
            .collect::<Vec<_>>();
        for site in donors {
            let [iron, ice] = w.reserve(site);
            w.extract(site, "ore", iron);
            w.extract(site, "ice", ice);
            stock[0] += iron;
            stock[1] += ice;
        }
        w.industry
            .frontier
            .as_mut()
            .unwrap()
            .reserves
            .insert(s, stock);
        for (id, p) in w.pilots.iter_mut().enumerate() {
            p.record.profile_mut().system = s;
            p.record.profile_mut().fitted = Some("scanner".into());
            p.record.org = id;
            p.record.credits = 10000;
        }
        for id in 0..3 {
            act(&mut w, id, &[cmd(Collect)]);
        }
        fn book<'a>(w: &'a World, key: &str) -> &'a Exchange {
            &w.galaxy().unwrap().exchanges[key]
        }
        let goods = |w: &World, id: usize, k: &str| {
            w.galaxy().unwrap().exchanges[&key].accounts[&id]
                .goods
                .get(k)
                .copied()
                .unwrap_or(0)
        };
        // The fuel producer starts with an interchangeable tanker fitting.
        w.industry
            .frontier
            .as_mut()
            .unwrap()
            .exchanges
            .get_mut(&key)
            .unwrap()
            .accounts
            .get_mut(&2)
            .unwrap()
            .goods
            .insert("tanker".into(), 1);
        let mut batches = [0; 3];
        let mut trips = [0; 3];
        let mut fuel_batches = 0;
        for round in 0..360 {
            // Six hours each of trade, refinery shutdown and reopening.
            let phase = round / 120;
            let end = w.now + 180_000;
            if w.galaxy()
                .unwrap()
                .depots
                .get(&s)
                .is_some_and(|d| d.stock < 2000)
            {
                if goods(&w, 2, "ice") < 2 {
                    trip(&mut w, 2, "ice");
                    trips[2] += 1;
                }
                act(
                    &mut w,
                    2,
                    &[
                        cmd(Build("fuel".into())),
                        cmd(WaitForIndustry),
                        cmd(Fit("tanker".into())),
                        cmd(Load {
                            item: "fuel".into(),
                            units: 1600,
                        }),
                        Undock,
                        Fly(Place::FuelDepot),
                        Dock,
                        cmd(SupplyFuel {
                            units: 1600,
                            min_price: 1,
                        }),
                        Undock,
                        Fly(Place::Port),
                        Dock,
                        cmd(Fit("scanner".into())),
                    ],
                );
                fuel_batches += 1;
            }
            if book(&w, &key).supplies.get("fuel").copied().unwrap_or(0) < 1400 {
                if goods(&w, 2, "ice") < 2 {
                    trip(&mut w, 2, "ice");
                    trips[2] += 1;
                }
                act(
                    &mut w,
                    2,
                    &[
                        cmd(Build("fuel".into())),
                        cmd(WaitForIndustry),
                        order("fuel", 1600, 1, false),
                        cmd(Collect),
                    ],
                );
                fuel_batches += 1;
            }
            if goods(&w, 0, "ore") < 5 {
                trip(&mut w, 0, "ore");
                trips[0] += 1;
            }
            let bids = |k: &str| {
                book(&w, &key)
                    .orders
                    .iter()
                    .filter(|o| o.buy && o.item == k)
                    .map(|o| (o.price, o.units))
                    .collect::<Vec<_>>()
            };
            let raw = bids("ore")
                .iter()
                .map(|(price, _)| *price)
                .max()
                .unwrap_or(99)
                + 1;
            let ask = (5 * raw + 100 + 100).div_ceil(2);
            let demand = bids("plate")
                .iter()
                .filter(|(price, _)| *price >= ask)
                .map(|(_, n)| n)
                .sum::<u32>();
            if phase != 1 && demand >= 2 {
                let ore = |buy| {
                    cmd(Limit {
                        item: "ore".into(),
                        units: 5,
                        price: raw,
                        buy,
                    })
                };
                act(&mut w, 0, &[ore(false)]);
                act(
                    &mut w,
                    1,
                    &[
                        ore(true),
                        cmd(Build("refine".into())),
                        cmd(WaitForIndustry),
                        cmd(Limit {
                            item: "plate".into(),
                            units: 2,
                            price: ask,
                            buy: false,
                        }),
                        cmd(Collect),
                    ],
                );
                batches[phase] += 1;
            } else {
                act(&mut w, 0, &[order("ore", 5, 1, false)]);
            }
            act(&mut w, 0, &[cmd(Collect)]);
            for id in [0, 2] {
                if w.pilots[id].record.profile.as_ref().unwrap().wear >= 25
                    && book(&w, &key).supplies.contains_key("parts")
                {
                    act(
                        &mut w,
                        id,
                        &[
                            Undock,
                            Fly(Place::Shipyard),
                            Dock,
                            cmd(RepairWear),
                            Undock,
                            Fly(Place::FuelDepot),
                            Dock,
                            Refuel,
                            Undock,
                            Fly(Place::Port),
                            Dock,
                        ],
                    );
                }
            }
            assert!(w.now < end);
            while w.frontier_due().is_some_and(|at| at <= end) {
                w.complete_job();
                w.frontier_patch();
            }
            w.now = end;
            if round % 120 == 119 {
                let x = book(&w, &key);
                let d = x.district.as_ref().unwrap();
                assert!(d.balanced());
                assert!(w.ore_balance().circulating <= 20, "ore accumulating");
                assert!(x.supplies.get("plate").copied().unwrap_or(0) <= 8);
                assert!(x.supplies.get("parts").copied().unwrap_or(0) <= 36);
                assert!(x.supplies.get("fuel").copied().unwrap_or(0) > 0);
                println!(
                    "phase={phase} trips={trips:?} fuel={fuel_batches} private={batches:?} wallets={:?} circulating={} supplies={:?} district={}",
                    w.pilots.iter().map(Pilot::credits).collect::<Vec<_>>(),
                    w.ore_balance().circulating,
                    x.supplies,
                    json!(x.district)
                );
            }
        }
        w.validate_frontier().unwrap();
        assert!(batches[0] >= 30 && batches[1] == 0 && batches[2] >= 30);
        assert!(fuel_batches > 30);
        assert!(w.pilots.iter().all(|p| p.pending() == 0));
        assert!(w.pilots[1].credits() >= 10000 + 100 * batches.iter().sum::<u64>());
        assert!(w.pilots.iter().all(|p| p.credits() > 10000));
    }
    #[test]
    fn paced_and_glut_peacetime() {
        // Feed recorded deliveries through a real order book and production
        // deadlines. Supply is external here so the demand side is isolated.
        for delivery in [5, 50] {
            let mut w = World::new(vec![Pilot::new(0)]);
            w.pilots[0].record.profile_mut().system = 50;
            w.frontier_action(0, &Collect).unwrap();
            let key = "50/Port";
            let mut midway = 0;
            for i in 0..1440 {
                let now = i * 61_000;
                while w.frontier_due().is_some_and(|at| at <= now) {
                    w.complete_job();
                }
                w.now = now;
                let g = w.industry.frontier.as_mut().unwrap();
                g.regional_ore += u64::from(delivery);
                let x = g.exchanges.get_mut(key).unwrap();
                *x.accounts
                    .get_mut(&0)
                    .unwrap()
                    .goods
                    .entry("ore".into())
                    .or_default() += delivery;
                w.frontier_action(
                    0,
                    &Limit {
                        buy: false,
                        item: "ore".into(),
                        units: delivery,
                        price: 100,
                    },
                )
                .unwrap();
                w.frontier_action(0, &Collect).unwrap();
                w.frontier_patch();
                if i == 719 {
                    midway = w.ore_balance().circulating;
                }
            }
            while w.frontier_due().is_some() {
                w.complete_job();
            }
            w.validate_frontier().unwrap();
            let x = &w.galaxy().unwrap().exchanges[key];
            let c = x.district.as_ref().unwrap();
            let remaining = w.ore_balance().circulating;
            println!(
                "delivery={delivery} midway={midway} remaining={remaining} used={} money={} stock={:?} district={}",
                w.ore_balance().consumed,
                w.pilots[0].credits(),
                x.supplies,
                json!(c)
            );
            assert!(c.balanced());
            assert!(c.projects > 0);
            if delivery == 5 {
                assert!(remaining <= midway + 30);
                assert!(x.supplies.get("parts").copied().unwrap_or(0) <= 60);
            } else {
                assert!(remaining > midway + 1000);
            }
        }
    }
}
