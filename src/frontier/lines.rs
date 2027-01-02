//! One installation per owner and station. Only a started job has a timer.
use super::*;

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub recipe: String,
    pub target: u32,
    pub batches: u32,
    #[serde(default)]
    pub buy: Stock,
    #[serde(default)]
    pub sell: Option<u32>,
    #[serde(default)]
    pub reserve: u32,
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Line {
    kind: String,
    rent: Option<u32>,
    level: u32,
    wear: u32,
    ready: u64,
    policy: Option<Policy>,
}
impl Line {
    fn run(&mut self, at: u64, ms: u64) -> u64 {
        self.wear += 1;
        self.ready = at + (ms * 100).div_ceil(u64::from(100 + 15 * self.level));
        self.ready
    }
}
impl Exchange {
    pub(super) fn listings(&self) -> Value {
        let mut list = BTreeMap::new();
        for (id, l) in &self.lines {
            if let Some(price) = l.rent {
                list.insert(id,json!({"facility":l.kind,"rent":price,"level":l.level,"ready":l.ready,"wear":l.wear}));
            }
        }
        json!(list)
    }
    pub(super) fn configure(
        &mut self,
        id: usize,
        p: &mut PilotRecord,
        r: &Rules,
        now: u64,
        c: &Command,
    ) -> Result<(), Failure> {
        use Command::*;
        let a = self.accounts.get_mut(&id).unwrap();
        if let OpenLine { facility } = c {
            require(
                !self.lines.contains_key(&id)
                    && r.recipes.values().any(|v| v.facility == *facility),
                "invalid or occupied site",
            )?;
            for (k, n) in [("plate", 10), ("circuit", 2)] {
                require(
                    a.goods.get(k).copied().unwrap_or(0) >= n,
                    "construction materials missing",
                )?;
            }
            pay(p, 5000)?;
            self.district.as_mut().unwrap().tax(5000);
            self.civic_changed = true;
            for (k, n) in [("plate", 10), ("circuit", 2)] {
                take(&mut a.goods, k, n)?;
            }
            self.lines.insert(
                id,
                Line {
                    kind: facility.clone(),
                    level: 1,
                    rent: None,
                    wear: 0,
                    ready: 0,
                    policy: None,
                },
            );
            p.work(now, "industry", "construction", 50, 250);
        } else {
            let l = self
                .lines
                .get_mut(&id)
                .ok_or(Failure::Frontier("no owned line here".into()))?;
            match c {
                UpgradeLine => {
                    require(l.level < 5 && l.ready <= now, "line busy or fully upgraded")?;
                    take(&mut a.goods, "plate", 5 * l.level)?;
                    l.level += 1;
                }
                ServiceLine => {
                    require(l.ready <= now && l.wear > 0, "busy or already serviced")?;
                    take(&mut a.goods, "parts", l.wear.div_ceil(20))?;
                    l.wear = 0;
                }
                SetRent(price) => {
                    require(price.is_none_or(|n| n <= 100_000_000), "rent out of range")?;
                    l.rent = *price;
                }
                Automate(policy) => {
                    if let Some(v) = policy {
                        let recipe = r
                            .recipes
                            .get(&v.recipe)
                            .ok_or(Failure::Frontier("unknown recipe".into()))?;
                        require(
                            recipe.facility == l.kind
                                && recipe.outputs.len() == 1
                                && recipe.outputs.keys().all(|k| r.goods.contains_key(k))
                                && recipe.is_bulk()
                                && (1..=100000).contains(&v.target)
                                && (1..=10000).contains(&v.batches)
                                && v.buy.iter().all(|(k, n)| {
                                    recipe.inputs.contains_key(k) && (1..=100_000_000).contains(n)
                                })
                                && v.sell.is_none_or(|n| (1..=100_000_000).contains(&n))
                                && v.reserve <= v.target,
                            "invalid bulk policy",
                        )?;
                    }
                    l.policy = policy.clone();
                }
                FundLine(amount) => {
                    require(*amount > 0, "zero deposit")?;
                    let balance = a
                        .credits
                        .checked_add(*amount)
                        .ok_or(Failure::CreditOverflow)?;
                    pay(p, *amount)?;
                    a.credits = balance;
                }
                _ => unreachable!(),
            }
        }
        self.lines_changed = true;
        Ok(())
    }
    pub(super) fn quote_line(
        &self,
        owner: usize,
        id: usize,
        recipe: &Recipe,
        now: u64,
        max: u32,
    ) -> Result<u32, Failure> {
        let l = self
            .lines
            .get(&owner)
            .ok_or(Failure::Frontier("line missing".into()))?;
        require(
            l.kind == recipe.facility && l.ready <= now && l.wear < 100,
            "line unavailable",
        )?;
        if owner == id {
            return Ok(0);
        }
        self.accounts[&owner]
            .credits
            .checked_add(u64::from(l.rent.unwrap_or_default()))
            .ok_or(Failure::CreditOverflow)?;
        l.rent
            .filter(|v| *v <= max)
            .ok_or(Failure::Frontier("private or over rent limit".into()))
    }
    pub(super) fn rent_line(&mut self, owner: usize, price: u32, now: u64, duration: u64) -> u64 {
        let tax = self.district.as_mut().unwrap().rent_tax(price);
        self.civic_changed = true;
        self.accounts.get_mut(&owner).unwrap().credits += u64::from(price - tax);
        self.changed_accounts.insert(owner);
        self.lines_changed = true;
        self.lines.get_mut(&owner).unwrap().run(now, duration)
    }
    // Match the entire shortfall or leave it for a later event. No passive
    // order is left behind by a stopped policy.
    fn purchase(&mut self, id: usize, item: &str, n: u32, price: u32, now: u64, serial: &mut u64) {
        let cost = u64::from(n) * u64::from(price);
        if self.accounts[&id].credits < cost {
            return;
        }
        let available = self
            .orders
            .iter()
            .filter(|o| o.item == item && !o.buy && o.owner != Some(id) && o.price <= price)
            .map(|o| u64::from(o.units))
            .sum::<u64>();
        if available < u64::from(n) {
            return;
        }
        self.accounts.get_mut(&id).unwrap().credits -= cost;
        *serial += 1;
        self.cross(
            Order {
                civic: false,
                id: *serial + 32,
                owner: Some(id),
                buy: true,
                item: item.into(),
                units: n,
                price,
            },
            now,
        );
    }
}
impl Galaxy {
    pub(super) fn wake_lines(&mut self, key: &str, r: &Rules, now: u64) {
        let Some(x) = self.exchanges.get_mut(key) else {
            return;
        };
        if x.lines.is_empty() {
            return;
        }
        let mut jobs = vec![];
        let mut manufacture = false;
        for id in x.lines.keys().copied().collect::<Vec<_>>() {
            let l = &x.lines[&id];
            if l.ready > now {
                continue;
            }
            let Some(v) = l.policy.clone() else { continue };
            let def = &r.recipes[&v.recipe];
            let (output, &batch) = def.outputs.first_key_value().unwrap();
            let mut stock = x.accounts[&id].goods.get(output).copied().unwrap_or(0);
            if let Some(price) = v.sell
                && stock > v.reserve
                && x.orders.len() < 4096
            {
                let n = stock - v.reserve;
                take(&mut x.accounts.get_mut(&id).unwrap().goods, output, n).unwrap();
                self.serial += 1;
                let used = x.cross(
                    Order {
                        civic: false,
                        id: self.serial + 32,
                        owner: Some(id),
                        buy: false,
                        item: output.clone(),
                        units: n,
                        price,
                    },
                    now,
                );
                if used > 0 {
                    *x.supplies.entry(output.clone()).or_default() += used;
                    x.supplies_changed = true;
                    manufacture = true;
                }
                x.changed_accounts.insert(id);
                stock -= n;
            }
            if v.batches == 0 {
                x.lines.get_mut(&id).unwrap().policy = None;
                x.lines_changed = true;
                continue;
            }
            if x.lines[&id].wear >= 100 || stock.saturating_add(batch) > v.target {
                continue;
            }
            for (k, price) in &v.buy {
                let need = def.inputs[k]
                    .saturating_sub(x.accounts[&id].goods.get(k).copied().unwrap_or(0));
                if need > 0 {
                    x.purchase(id, k, need, *price, now, &mut self.serial);
                }
            }
            let a = x.accounts.get_mut(&id).unwrap();
            if a.credits < def.fee
                || def
                    .inputs
                    .iter()
                    .any(|(k, n)| a.goods.get(k).copied().unwrap_or(0) < *n)
            {
                continue;
            }
            a.credits -= def.fee;
            x.district.as_mut().unwrap().tax(def.fee);
            x.civic_changed = true;
            for (k, n) in &def.inputs {
                take(&mut a.goods, k, *n).unwrap();
            }
            let l = x.lines.get_mut(&id).unwrap();
            l.policy.as_mut().unwrap().batches -= 1;
            let at = l.run(now, def.ms);
            a.ready_ms = a.ready_ms.max(at);
            x.lines_changed = true;
            x.changed_accounts.insert(id);
            jobs.push((
                at,
                Job::Produce {
                    station: key.into(),
                    pilot: id,
                    recipe: v.recipe,
                },
            ));
        }
        if manufacture {
            self.activate(key, now);
            self.manufacture(key, r, now);
        }
        for (at, j) in jobs {
            self.enqueue(at, j);
        }
    }
}
impl Exchange {
    pub(super) fn valid_lines(&self, r: &Rules) -> bool {
        self.lines.iter().all(|(id, l)| {
            self.accounts.contains_key(id)
                && (1..=5).contains(&l.level)
                && l.policy.as_ref().is_none_or(|p| {
                    r.recipes.get(&p.recipe).is_some_and(|v| {
                        v.facility == l.kind && p.buy.keys().all(|k| v.inputs.contains_key(k))
                    })
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;
    fn open() -> World {
        let mut w = World::new(vec![Pilot::new(0), Pilot::new(0)]);
        for id in 0..2 {
            w.pilots[id].record.credits = 20000;
            w.frontier_action(id, &Collect).unwrap();
        }
        let g = w.industry.frontier.as_mut().unwrap();
        g.regional_ore = 15;
        let x = g.exchanges.get_mut("0/Port").unwrap();
        x.accounts.get_mut(&0).unwrap().goods = Stock::from([
            ("plate".into(), 15),
            ("circuit".into(), 2),
            ("parts".into(), 1),
        ]);
        x.accounts.get_mut(&1).unwrap().goods = Stock::from([("ore".into(), 15)]);
        w.frontier_action(
            0,
            &OpenLine {
                facility: "refinery".into(),
            },
        )
        .unwrap();
        w
    }
    #[test]
    fn rent_is_opt_in_and_tax_and_wear_are_charged_once() {
        let mut w = open();
        let build = |price: u32| BuildAt {
            owner: 0,
            recipe: "refine".into(),
            max_rent: price * 100,
        };
        assert!(w.frontier_action(1, &build(20)).is_err());
        w.frontier_action(0, &UpgradeLine).unwrap();
        w.frontier_action(0, &SetRent(Some(2000))).unwrap();
        assert!(w.frontier_action(1, &build(19)).is_err());
        w.frontier_action(1, &build(20)).unwrap();
        assert!(w.frontier_action(1, &build(20)).is_err());
        assert_eq!(w.pilots[1].credits(), 17900);
        assert!(w.frontier_due().unwrap() < 4000);
        w.complete_job();
        w.frontier_action(0, &Collect).unwrap();
        assert_eq!(w.pilots[0].credits(), 16900);
        w.frontier_action(0, &ServiceLine).unwrap();
        let x = &w.galaxy().unwrap().exchanges["0/Port"];
        assert_eq!(x.lines[&0].wear, 0);
        assert_eq!(x.accounts[&1].goods["plate"], 2);
        assert_eq!(json!(&x.district)["taxes"], 5200);
    }
    #[test]
    fn capped_production_wakes_on_supply_and_stops() {
        let mut w = open();
        w.frontier_action(0, &FundLine(8000)).unwrap();
        // Remove surplus construction materials so the policy starts empty.
        w.frontier_action(0, &UpgradeLine).unwrap();
        let policy = Policy {
            recipe: "refine".into(),
            target: 4,
            batches: 2,
            buy: Stock::from([("ore".into(), 700)]),
            sell: Some(1000),
            reserve: 1,
        };
        w.frontier_action(0, &Automate(Some(policy))).unwrap();
        assert_eq!(w.frontier_due(), None);
        w.frontier_action(
            1,
            &Limit {
                buy: false,
                item: "ore".into(),
                price: 600,
                units: 15,
            },
        )
        .unwrap();
        // Check the line before civilian demand can consume its sell orders.
        while w.frontier_due().is_some_and(|at| at < 60_000) {
            w.complete_job();
        }
        let x = &w.galaxy().unwrap().exchanges["0/Port"];
        assert!(x.lines[&0].policy.is_none());
        assert_eq!(x.accounts[&0].credits, 1800);
        assert_eq!(x.accounts[&1].credits, 6000);
        assert_eq!(x.accounts[&0].goods["plate"], 1);
        assert_eq!(
            x.orders
                .iter()
                .filter(|o| o.owner == Some(0))
                .map(|o| o.units)
                .sum::<u32>(),
            3
        );
        assert_eq!(w.ore_balance().consumed, 10);
        for _ in 0..32 {
            if w.frontier_due().is_none() {
                break;
            }
            w.complete_job();
            w.frontier_patch();
        }
        assert_eq!(w.frontier_due(), None);
        let x = &w.galaxy().unwrap().exchanges["0/Port"];
        // An overpriced workshop offer stays in escrow. A private buyer
        // can still clear it without an artificial public price floor.
        assert_eq!(x.accounts[&0].credits, 1800);
        w.frontier_action(
            1,
            &Limit {
                item: "plate".into(),
                units: 3,
                price: 1000,
                buy: true,
            },
        )
        .unwrap();
        let x = &w.galaxy().unwrap().exchanges["0/Port"];
        assert_eq!(x.accounts[&0].credits, 4800);
        assert_eq!(x.accounts[&0].goods["plate"], 1);
        assert!(!x.orders.iter().any(|o| o.owner == Some(0)));
        assert!(x.lines[&0].policy.is_none());
    }
}
