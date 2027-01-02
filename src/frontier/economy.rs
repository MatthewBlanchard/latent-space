//! One aggregate household sector and three competing municipal contractors per port.
//! Money is in hundredths. A contractor buys inputs from the port and delivers
//! output to it on a fixed-price contract. Only the net amount changes hands.
use super::*;

const GOODS: [&str; 8] = [
    "ore", "ice", "plate", "parts", "fuel", "copper", "titanium", "prism",
];
pub(super) fn traded(k: &str) -> bool {
    GOODS.contains(&k)
}
const INDUSTRIES: [(&str, &str, &str); 3] = [
    ("refine", "ore", "plate"),
    ("parts", "plate", "parts"),
    ("fuel", "ice", "fuel"),
];

#[derive(Clone, Default, Serialize, Deserialize)]
struct Firm {
    cash: u64,
    payroll: u64,
    distributions: u64,
    revenue: u64,
    costs: u64,
    batches: u64,
    capacity: u32,
    started: u32,
    idle: u32,
    failures: u32,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Economy {
    pub(super) founder: Option<usize>,
    pub(super) levy_bps: u32,
    levy_carry: u64,
    pub(super) dividends: u64,
    pub(super) investment: u64,
    pub(super) opening: u64,
    pub(super) residents: u32,
    pub(super) housing: u32,
    employed: u32,
    household_cash: u64,
    wages: u64,
    purchases: u64,
    wage: u32,
    welfare: u32,
    reviews: u64,
    pub(super) imports: u64,
    pub(super) exports: u64,
    firms: BTreeMap<String, Firm>,
    prices: Stock,
    pub(super) bids: Stock,
    pipeline: Stock,
    shortages: Stock,
    volume: Stock,
    turnover: BTreeMap<String, u64>,
    price_index: u32,
    // Missing observations leave the last level unchanged.
    base_basket: u64,
}

impl Economy {
    pub(super) fn new(founder: Option<usize>, opening: u64) -> Self {
        Self {
            founder,
            opening,
            residents: if founder.is_some() { 2 } else { 6 },
            housing: if founder.is_some() { 6 } else { 12 },
            wage: 25,
            welfare: 75,
            price_index: 10000,
            ..Default::default()
        }
    }
    pub(super) fn valid(&self, expected: &Stock) -> bool {
        (1..=self.housing).contains(&self.residents)
            && self.housing <= 60
            && self.employed <= self.residents
            && self.levy_bps <= 1000
            && self.levy_carry < 10000
            && self.pipeline == *expected
            && self.volume.keys().eq(self.turnover.keys())
            && self.volume.iter().all(|(k, n)| traded(k) && *n > 0)
            && self.firms.values().all(|f| {
                u128::from(f.revenue)
                    == u128::from(f.cash)
                        + u128::from(f.costs)
                        + u128::from(f.payroll)
                        + u128::from(f.distributions)
            })
            && (self.reviews == 0
                || GOODS.iter().all(|k| {
                    self.bids
                        .get(*k)
                        .is_some_and(|v| (1..=100_000_000).contains(v))
                        && self
                            .prices
                            .get(*k)
                            .is_some_and(|v| (1..=100_000_000).contains(v))
                }))
    }
    pub(super) fn pending_parts(&self) -> bool {
        self.pipeline.contains_key("parts")
    }
    pub(super) fn willing(&self, item: &str, units: u32) -> u64 {
        u64::from(self.bids[item]) * u64::from(units)
    }
    pub(super) fn balances(&self) -> u64 {
        self.household_cash + self.firms.values().map(|f| f.cash).sum::<u64>()
    }
    pub(super) fn toll(&mut self, gross: u64) -> u64 {
        let accrued = gross * u64::from(self.levy_bps) + self.levy_carry;
        self.levy_carry = accrued % 10000;
        let fee = accrued / 10000;
        self.dividends += fee;
        fee
    }
    pub(super) fn observe(&mut self, item: &str, price: u32, qty: u32) {
        if !GOODS.contains(&item) {
            return;
        }
        let count = self.volume.entry(item.into()).or_default();
        let used = qty.min(u32::MAX - *count);
        *count += used;
        *self.turnover.entry(item.into()).or_default() += u64::from(price) * u64::from(used);
    }
    pub(super) fn incoming(&mut self, item: &str, n: u32) {
        *self.pipeline.entry(item.into()).or_default() += n;
    }
    pub(super) fn delivered(&mut self, item: &str, n: u32) {
        take(&mut self.pipeline, item, n).expect("delivery without shipment");
    }
    fn stock(&self, stock: &Stock, item: &str) -> u32 {
        stock
            .get(item)
            .copied()
            .unwrap_or(0)
            .saturating_add(self.pipeline.get(item).copied().unwrap_or(0))
    }
    // Use one volume-weighted observation per review. Bound the innovation,
    // not the eventual price. A single wash trade cannot set the next bid.
    fn learn(&mut self, k: &str, anchor: u32, depth: u32) -> u32 {
        let p = self.prices.entry(k.into()).or_insert(anchor.max(1));
        let n = self.volume.remove(k).unwrap_or(0);
        if n > 0 {
            let sample = (self.turnover.remove(k).unwrap() / u64::from(n)) as u32;
            let delta = (*p / 2).max(1);
            let sample = sample.clamp(p.saturating_sub(delta), *p + delta);
            let weight = u64::from(n.min(depth));
            let total = u64::from(depth) * 4;
            *p = ((u64::from(*p) * (total - weight) + u64::from(sample) * weight + total / 2)
                / total)
                .clamp(1, 100_000_000) as u32;
        }
        *p
    }
    // Prices for produced goods start from real input quantities and fees.
    // A sustained market discount makes importing cheaper than local production.
    fn quote(&mut self, r: &Rules, s: u32, stock: &Stock, scale: u32) {
        let local = r.resource(s);
        for (k, seed) in [
            ("ore", 200),
            ("ice", 300),
            ("copper", 400),
            ("titanium", 600),
            ("prism", 1600),
        ] {
            self.learn(
                k,
                seed + 200 * u32::from(k != local),
                if k == "ore" { 10 } else { 3 },
            );
        }
        for (recipe, input, output) in INDUSTRIES {
            let def = &r.recipes[recipe];
            let cost = u64::from(self.prices[input]) * u64::from(def.inputs[input])
                + def.fee
                + u64::from(self.wage);
            let batch = def.outputs[output];
            let unit = cost.div_ceil(u64::from(batch)).clamp(1, 100_000_000) as u32;
            let market = self.learn(output, unit, batch);
            // Blend book history with replacement cost along the supply chain.
            self.prices
                .insert(output.into(), (market * 3 + unit).div_ceil(4));
        }
        let basket = 6 * u64::from(self.prices["parts"])
            + u64::from(self.prices["plate"])
            + 100 * u64::from(self.prices["fuel"]);
        if self.base_basket == 0 {
            self.base_basket = basket;
        }
        self.price_index = (basket * 10000 / self.base_basket).min(u64::from(u32::MAX)) as u32;
        for (k, target) in targets(scale) {
            let have = self
                .stock(stock, k)
                .saturating_sub(if k == "plate" { 4 } else { 0 });
            // One review of cover clears at the local estimate. Empty shelves
            // can command a premium, two reviews of cover depress demand.
            // Persistent stockouts increase willingness to pay gradually.
            // Any delivery unwinds the premium faster than it accumulated.
            let shortage = self.shortages.entry(k.into()).or_default();
            *shortage = if have == 0 {
                (*shortage + 1).min(10)
            } else {
                shortage.saturating_sub(2)
            };
            let pct = 125 + *shortage * 2 - 50 * have.min(target) / target;
            let bid = (u64::from(self.prices[k]) * u64::from(pct) + 50) / 100;
            self.bids.insert(k.into(), bid.clamp(1, 100_000_000) as u32);
        }
        // An input used only in production cannot be worth more than the
        // finished lot less its processing cost and a margin for the processor.
        for (recipe, input, output) in [INDUSTRIES[0], INDUSTRIES[2]] {
            let def = &r.recipes[recipe];
            let value = u64::from(self.bids[output]) * u64::from(def.outputs[output]);
            let budget = (value * 9 / 10).saturating_sub(def.fee + u64::from(self.wage));
            let limit = (budget / u64::from(def.inputs[input])).clamp(1, 100_000_000) as u32;
            self.bids.insert(input.into(), self.bids[input].min(limit));
        }
    }
    pub(super) fn service_price(&self, k: &str, initial: u32) -> u32 {
        self.bids.get(k).copied().unwrap_or(initial)
    }
    pub(super) fn scale(&self) -> u32 {
        self.residents.div_ceil(6).max(1)
    }
    fn households(&mut self, cash: &mut u64, parts: u32, fuel: u32, scale: u32) {
        self.reviews += 1;
        let jobs = self.firms.values().map(|f| f.started).sum::<u32>();
        // Service work and manufacturing compete for available labour.
        let workers = (parts / 2 + jobs).min(self.residents);
        let pay = (u64::from(workers.saturating_sub(jobs)) * u64::from(self.wage)).min(*cash);
        *cash -= pay;
        self.wages += pay;
        self.household_cash += pay;
        self.employed = workers;
        let cost = u64::from(parts) * u64::from(self.prices["parts"])
            + u64::from(fuel) * u64::from(self.prices["fuel"]);
        let spend = cost.min(self.household_cash.div_ceil(2));
        self.household_cash -= spend;
        self.purchases += spend;
        *cash += spend;
        let employment = 100 * workers / self.residents.max(1);
        let coverage = (parts * 50 / 6 + fuel / 2) / scale;
        let real_income =
            (u64::from(self.wage) * 10000 / u64::from(self.price_index.max(1))).min(50) as u32;
        self.welfare = (3 * self.welfare + (coverage * 2 + employment + 2 * real_income) / 4) / 4;
        let target = (self.prices["parts"] / 12).clamp(1, 10000);
        if employment >= 80 && self.wage < target * 2 {
            self.wage += 1;
        }
        if employment < 50 && self.wage > target / 2 + 1 {
            self.wage -= 1;
        }
        for f in self.firms.values_mut() {
            if f.started == 0 {
                f.idle = f.idle.saturating_add(1);
            } else {
                f.idle = 0;
            }
            if f.capacity > 0 && f.idle >= 8 {
                // Fixed payroll during a slump is paid out of retained earnings.
                let pay = f.cash.min(u64::from(self.wage));
                self.household_cash += pay;
                self.wages += pay;
                f.cash -= pay;
                f.payroll += pay;
                if f.cash == 0 {
                    f.capacity = 0;
                    f.failures += 1;
                    f.idle = 0;
                }
            } else if f.started == f.capacity
                && f.capacity > 0
                && f.capacity < self.residents
                && f.cash >= u64::from(self.wage) * 4
            {
                let investment = u64::from(self.wage) * 4;
                f.cash -= investment;
                *cash += investment;
                f.costs += investment;
                f.capacity += 1;
            }
            // Municipal profits beyond a payroll buffer return to the owner.
            let surplus = f
                .cash
                .saturating_sub(u64::from(self.wage) * u64::from(f.capacity) * 8);
            f.cash -= surplus;
            f.distributions += surplus;
            *cash += surplus;
            f.started = 0;
        }
    }
}

fn targets(scale: u32) -> [(&'static str, u32); 8] {
    [
        ("parts", 6 * scale),
        ("plate", 4 + 2 * scale),
        ("ore", 10 * scale),
        ("fuel", 1600 * scale),
        ("ice", 2 * scale),
        ("copper", 2 * scale),
        ("titanium", 2 * scale),
        ("prism", 2 * scale),
    ]
}

impl Exchange {
    // Surplus is escrowed exactly like a player sell order. Return the
    // remainder before consumption so residents have first claim at review.
    pub(super) fn recall_surplus(&mut self) {
        // SDK deltas remove orders by swapping with the tail. Preserve
        // that exact sequence so reconnect snapshots agree with live books.
        for i in (0..self.orders.len()).rev() {
            let o = &self.orders[i];
            if !o.civic || o.buy {
                continue;
            }
            *self.supplies.entry(o.item.clone()).or_default() += o.units;
            self.updates.push((o.id, None));
            self.orders.swap_remove(i);
        }
    }
    pub(super) fn sell_surplus(&mut self, now: u64, serial: &mut u64) {
        let e = &self.district.as_ref().unwrap().economy;
        let scale = e.scale();
        for (k, target) in targets(scale) {
            if self.orders.len() >= 4096
                || self
                    .orders
                    .iter()
                    .any(|o| o.item == k && o.buy && o.owner.is_none())
            {
                continue;
            }
            let stock = self.supplies.get(k).copied().unwrap_or(0);
            let units = stock.saturating_sub(target * 2).min(target);
            if units == 0 {
                continue;
            }
            let price = self.district.as_ref().unwrap().economy.prices[k];
            take(&mut self.supplies, k, units).unwrap();
            *serial += 1;
            self.cross(
                Order {
                    civic: true,
                    id: *serial + 32,
                    owner: None,
                    item: k.into(),
                    buy: false,
                    units,
                    price,
                },
                now,
            );
        }
    }
    pub(super) fn forecast(&mut self, r: &Rules, s: u32, parts: u32, fuel: u32) {
        let d = self.district.as_mut().unwrap();
        let e = &mut d.economy;
        let scale = e.scale();
        e.quote(r, s, &self.supplies, scale);
        e.households(&mut d.treasury, parts, fuel, scale);
        if d.projects > 0
            && d.projects.is_multiple_of(10)
            && e.housing < 12 + (d.projects / 10).min(8) as u32 * 6
        {
            e.housing += 6;
        }
        self.civic_changed = true;
    }
    pub(super) fn plan(&mut self, now: u64, serial: &mut u64) {
        let d = self.district.as_mut().unwrap();
        let e = &d.economy;
        // Reclaim stale bids before budgeting. Preserve queue priority for
        // unchanged orders. Released escrow is never revenue.
        let mut needs = targets(e.scale());
        let parts = e.stock(&self.supplies, "parts");
        let plates = e.stock(&self.supplies, "plate");
        if parts >= 12 * e.scale() {
            needs[1].1 = 4;
        }
        if parts >= 12 * e.scale() || plates >= needs[1].1 {
            needs[2].1 = 0;
        }
        if e.stock(&self.supplies, "fuel") >= 1600 * e.scale() {
            needs[4].1 = 0;
        }
        for (k, target) in &mut needs {
            *target = target.saturating_sub(e.pipeline.get(*k).copied().unwrap_or(0));
        }
        let mut released = 0;
        // SDK deltas remove orders by swapping with the tail. Preserve
        // that exact sequence so reconnect snapshots agree with live books.
        for i in (0..self.orders.len()).rev() {
            let o = &self.orders[i];
            if !o.civic || !o.buy {
                continue;
            }
            let target = needs
                .iter()
                .find(|(k, _)| *k == o.item)
                .map_or(0, |(_, t)| *t);
            if e.bids.get(&o.item) == Some(&o.price)
                && self
                    .supplies
                    .get(&o.item)
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(o.units)
                    <= target
            {
                continue;
            }
            released += u64::from(o.price) * u64::from(o.units);
            self.updates.push((o.id, None));
            self.orders.swap_remove(i);
        }
        d.reserved -= released;
        d.released += released;
        d.treasury += released;
        for (k, target) in needs {
            let d = self.district.as_ref().unwrap();
            let bid = d.economy.bids[k];
            let have = self.supplies.get(k).copied().unwrap_or(0);
            // Do not let the first industry lock up every last credit.
            let affordable = (d.treasury / 3 / u64::from(bid)).min(u64::from(u32::MAX)) as u32;
            self.public_bid(
                k,
                target.min(have.saturating_add(affordable)),
                bid,
                now,
                serial,
            );
        }
    }
    pub(super) fn contract(&mut self, r: &Rules, name: &str) -> bool {
        let (_, input, output) = INDUSTRIES.iter().copied().find(|v| v.0 == name).unwrap();
        let def = &r.recipes[name];
        let batch = def.outputs[output];
        let qty = def.inputs[input];
        let d = self.district.as_mut().unwrap();
        let e = &mut d.economy;
        let scale = e.scale();
        let desired = match output {
            "plate" => 4 + 2 * scale,
            "parts" => 12 * scale,
            _ => 1600 * scale,
        };
        if e.bids.is_empty()
            || e.stock(&self.supplies, output) >= desired
            || self.supplies.get(input).copied().unwrap_or(0)
                < qty + if input == "plate" { 4 } else { 0 }
            || e.firms.values().map(|f| f.started).sum::<u32>() >= e.residents
        {
            return false;
        }
        let f = e.firms.entry(name.into()).or_default();
        if f.started >= f.capacity.max(1) {
            return false;
        }
        let labor = u64::from(e.wage);
        let materials = u64::from(e.prices[input]) * u64::from(qty);
        let cost = materials + def.fee + labor;
        let revenue = u64::from(e.bids[output]) * u64::from(batch);
        let Some(margin) = revenue.checked_sub(cost) else {
            return false;
        };
        // The port nets out the raw materials and its licence fee. Profit
        // and wages are paid once when the order is commissioned.
        if d.treasury < margin + labor {
            return false;
        }
        d.treasury -= margin + labor;
        f.cash += margin;
        f.payroll += labor;
        f.revenue += revenue;
        f.costs += materials + def.fee;
        f.batches += 1;
        f.started += 1;
        f.capacity = f.capacity.max(1);
        e.household_cash += labor;
        e.wages += labor;
        e.incoming(output, batch);
        self.civic_changed = true;
        self.supplies_changed = true;
        true
    }
}

impl Galaxy {
    // Move households, including their share of savings, along a real lane.
    pub(super) fn migrate(&mut self, key: &str, lanes: &[u32]) {
        fn economy(x: &Exchange) -> Option<&Economy> {
            x.district.as_ref().map(|d| &d.economy)
        }
        let here = economy(&self.exchanges[key]).unwrap();
        if !here.reviews.is_multiple_of(8) {
            return;
        }
        let Some(peer) = lanes.iter().map(|s| format!("{s}/Port")).find(|other| {
            self.exchanges
                .get(other)
                .and_then(economy)
                .is_some_and(|there| {
                    (here.welfare > there.welfare + 10
                        && here.residents < here.housing
                        && there.residents > 1)
                        || (there.welfare > here.welfare + 10
                            && there.residents < there.housing
                            && here.residents > 1)
                })
        }) else {
            return;
        };
        let (src, dst) = if here.welfare > economy(&self.exchanges[&peer]).unwrap().welfare {
            (peer.as_str(), key)
        } else {
            (key, peer.as_str())
        };
        let from = self.exchanges.get_mut(src).unwrap();
        let e = &mut from.district.as_mut().unwrap().economy;
        let savings = e.household_cash / u64::from(e.residents);
        e.residents -= 1;
        e.employed = e.employed.min(e.residents);
        e.household_cash -= savings;
        e.exports += savings;
        from.civic_changed = true;
        let to = self.exchanges.get_mut(dst).unwrap();
        let e = &mut to.district.as_mut().unwrap().economy;
        e.residents += 1;
        e.household_cash += savings;
        e.imports += savings;
        to.civic_changed = true;
        self.touched.insert(peer);
    }
}

#[cfg(test)]
mod scenarios;
