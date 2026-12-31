//! Station-local NPC production. A running job reserves its inputs until completion.
use crate::{
    World,
    catalog::{Item, valid},
    inventory::Stock,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

// Fixed NPC production contracts are attached to systems, independently
// of the pilot's local navigation address.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Site {
    NewSol,
    Proxima,
}

#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(from = "StationFile")]
pub struct Stations {
    #[serde(default)]
    pub facilities: Vec<Facility>,
    pub managers: Vec<crate::market::Manager>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facility {
    pub id: String,
    pub name: String,
    pub station: Site,
    pub inputs: Stock,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance: Option<Maintenance>,
    #[serde(default)]
    pub outputs: Stock,
    #[serde(default = "one")]
    pub buffer_cycles: u32,
    pub cycle_ms: u32,
    pub funded_cycles: u32,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Maintenance {
    pub provider: String,
    pub initial_cycles: u32,
    pub cycles_per_service: u32,
}

fn one() -> u32 {
    1
}

impl Stations {
    pub fn validate(&self, items: &BTreeMap<String, Item>) -> Result<()> {
        let mut ids = BTreeSet::new();
        for f in &self.facilities {
            ensure!(
                valid(&f.id, &f.name) && ids.insert(&f.id),
                "invalid or duplicate facility {}",
                f.id
            );
            if let Some(rule) = &f.maintenance {
                ensure!(
                    rule.cycles_per_service > 0
                        && self
                            .facilities
                            .iter()
                            .any(|provider| provider.id == rule.provider
                                && provider.station == f.station
                                && provider.maintenance.is_none()
                                && provider.outputs.is_empty()),
                    "{}: maintenance must reference a local, independent service",
                    f.id
                );
            }
            ensure!(
                f.cycle_ms > 0 && f.buffer_cycles > 0 && !f.inputs.is_empty(),
                "invalid location, timing, buffer or inputs for {}",
                f.id
            );
        }
        for site in [Site::NewSol, Site::Proxima] {
            let local = || self.facilities.iter().filter(|f| f.station == site);
            let mut products = Stock::new();
            let mut totals = Stock::new();
            let mut cost = 0u64;
            for f in local() {
                for (id, &qty) in &f.outputs {
                    ensure!(
                        valid(id, id)
                            && items.get(id).is_none_or(|i| i.manufactured)
                            && qty > 0
                            && qty.checked_mul(f.funded_cycles).is_some(),
                        "{}: invalid product {id}",
                        f.id
                    );
                    let cap = qty
                        .checked_mul(f.buffer_cycles)
                        .ok_or_else(|| anyhow::anyhow!("{}: buffer overflow", f.id))?;
                    if let Some(item) = items.get(id) {
                        ensure!(
                            cap <= item.depot_demand && qty.is_multiple_of(item.sale_lot),
                            "{id}: invalid manufactured buffer"
                        );
                    }
                    ensure!(
                        products.insert(id.clone(), cap).is_none(),
                        "multiple producers of {id} at {site:?}"
                    );
                }
            }
            for f in local() {
                for (id, &qty) in &f.inputs {
                    ensure!(qty > 0, "{}: zero input {id}", f.id);
                    if let Some(item) = items.get(id) {
                        ensure!(
                            qty <= item.depot_demand && qty.is_multiple_of(item.sale_lot),
                            "{}: {id} must fit and use whole sale lots",
                            f.id
                        );
                        let units = u64::from(qty) * u64::from(f.funded_cycles);
                        ensure!(
                            units <= u64::from(u32::MAX),
                            "{}: allocation overflow",
                            f.id
                        );
                        cost = cost
                            .checked_add(units * u64::from(item.credits_per_unit))
                            .ok_or_else(|| anyhow::anyhow!("budget overflow"))?;
                    } else {
                        ensure!(
                            products.get(id).is_some_and(|cap| *cap >= qty),
                            "{}: missing or undersized local product {id}",
                            f.id
                        );
                    }
                    let total = totals.entry(id.clone()).or_default();
                    *total = qty
                        .checked_mul(f.funded_cycles)
                        .and_then(|n| total.checked_add(n))
                        .ok_or_else(|| anyhow::anyhow!("{id}: allocation overflow"))?;
                }
            }
            let mut reachable: BTreeSet<_> = items
                .iter()
                .filter(|(id, item)| {
                    !item.manufactured
                        || !products.contains_key(*id)
                            && self
                                .managers
                                .iter()
                                .any(|m| m.station == site && m.bids.contains_key(*id))
                })
                .map(|(id, _)| id)
                .collect();
            for f in local() {
                for id in f.inputs.keys() {
                    ensure!(
                        reachable.contains(id) || products.contains_key(id),
                        "{}: no local producer or import bid for {id}",
                        f.id
                    );
                }
            }
            loop {
                let before = reachable.len();
                for f in local() {
                    if f.inputs.keys().all(|k| reachable.contains(k)) {
                        reachable.extend(f.outputs.keys());
                    }
                }
                if reachable.len() == before {
                    break;
                }
            }
            ensure!(
                products.keys().all(|id| reachable.contains(id)),
                "cyclic production chain at {site:?}"
            );
        }
        let mut managed = BTreeSet::new();
        for m in &self.managers {
            ensure!(
                managed.insert(m.station),
                "multiple managers for {:?}",
                m.station
            );
            m.validate(items, &self.facilities)?;
        }
        Ok(())
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Industry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frontier: Option<Box<crate::frontier::Galaxy>>,
    pub port: Stock,
    pub balances: BTreeMap<Site, u64>,
    pub completed: Stock,
    pub due: BTreeSet<(u64, String)>,
    // Derived from completed cycles at load, constant-time ore accounting on pilot events.
    pub consumed_ore: u32,
}

impl World {
    pub(crate) fn consumed(&self) -> u32 {
        self.industry.consumed_ore
    }
    pub(crate) fn completed(&self, f: &Facility) -> u32 {
        self.industry.completed.get(&f.id).copied().unwrap_or(0)
    }
    fn deadline(&self, f: &Facility) -> Option<u64> {
        self.industry
            .due
            .iter()
            .find(|(_, id)| *id == f.id)
            .map(|(at, _)| *at)
    }
    pub(crate) fn facility_due(&self) -> Option<u64> {
        self.industry.due.first().map(|x| x.0)
    }
    pub(crate) fn facility_first(&self) -> bool {
        self.facility_due()
            .is_some_and(|at| self.next_due_ms().is_none_or(|pilot| at <= pilot))
    }
    pub(crate) fn raw(&self, site: Site, id: &str) -> u32 {
        if site == Site::NewSol {
            self.depot[id]
        } else {
            self.industry.port.get(id).copied().unwrap_or(0)
        }
    }
    pub(crate) fn raw_mut(&mut self, site: Site, id: &str) -> &mut u32 {
        if site == Site::NewSol {
            self.depot.get_mut(id).unwrap()
        } else {
            self.industry.port.entry(id.to_owned()).or_default()
        }
    }
    pub(crate) fn allocation(&self, site: Site, id: &str) -> Option<u32> {
        self.catalog
            .stations
            .facilities
            .iter()
            .filter(|f| f.station == site)
            .filter_map(|f| {
                f.inputs
                    .get(id)
                    .map(|q| q * (f.funded_cycles - self.completed(f)))
            })
            .reduce(|a, b| a + b)
    }
    pub(crate) fn reserved(&self, site: Site, id: &str) -> u32 {
        self.catalog
            .stations
            .facilities
            .iter()
            .filter(|f| f.station == site && self.deadline(f).is_some())
            .filter_map(|f| f.inputs.get(id))
            .sum()
    }
    // Intermediate stock is implied by immutable recipes and completion counters.
    pub(crate) fn products(&self, site: Site) -> Result<Stock> {
        let local = || {
            self.catalog
                .stations
                .facilities
                .iter()
                .filter(|f| f.station == site)
        };
        let mut stock = Stock::new();
        for f in local() {
            for (id, q) in &f.outputs {
                let n = if self.catalog.items.contains_key(id) {
                    self.raw(site, id)
                } else {
                    q * self.completed(f)
                };
                stock.insert(id.clone(), n);
            }
        }
        for f in local() {
            for (id, q) in &f.inputs {
                if self.catalog.items.contains_key(id) {
                    continue;
                }
                if let Some(n) = stock.get_mut(id) {
                    *n = n
                        .checked_sub(q * self.completed(f))
                        .ok_or_else(|| anyhow::anyhow!("negative {id} stock"))?;
                }
            }
        }
        Ok(stock)
    }
    fn available(&self, site: Site, products: &Stock) -> Result<Stock> {
        let mut free = products.clone();
        for id in self.catalog.items.keys() {
            free.insert(id.clone(), self.raw(site, id));
        }
        for f in self
            .catalog
            .stations
            .facilities
            .iter()
            .filter(|f| f.station == site && self.deadline(f).is_some())
        {
            for (id, q) in &f.inputs {
                let n = free.get_mut(id).unwrap();
                *n = n
                    .checked_sub(*q)
                    .ok_or_else(|| anyhow::anyhow!("overcommitted {id}"))?;
            }
        }
        Ok(free)
    }
    pub(crate) fn runs_left(&self, f: &Facility) -> u32 {
        let capacity = f.maintenance.as_ref().map_or(f.funded_cycles, |rule| {
            let services = self
                .industry
                .completed
                .get(&rule.provider)
                .copied()
                .unwrap_or(0);
            rule.initial_cycles
                .saturating_add(services.saturating_mul(rule.cycles_per_service))
        });
        capacity
            .min(f.funded_cycles)
            .saturating_sub(self.completed(f))
    }
    fn status(&self, f: &Facility, free: &Stock, products: &Stock) -> &'static str {
        if self.deadline(f).is_some() {
            "running"
        } else if self.completed(f) == f.funded_cycles {
            "finished"
        } else if self.runs_left(f) == 0 {
            "needs_maintenance"
        } else if f
            .outputs
            .iter()
            .any(|(id, q)| products[id] > q * (f.buffer_cycles - 1))
        {
            "output_full"
        } else if !self.viable(f, products) {
            "below_export_floor"
        } else if f.inputs.iter().any(|(id, q)| free[id] < *q) {
            "waiting_inputs"
        } else {
            "ready"
        }
    }
    pub(crate) fn dispatch(&mut self, site: Site) {
        let products = self.products(site).unwrap();
        let mut free = self.available(site, &products).unwrap();
        for f in self
            .catalog
            .stations
            .facilities
            .iter()
            .filter(|f| f.station == site)
        {
            if self.status(f, &free, &products) == "ready" {
                for (id, q) in &f.inputs {
                    *free.get_mut(id).unwrap() -= q;
                }
                self.industry
                    .due
                    .insert((self.now + u64::from(f.cycle_ms), f.id.clone()));
            }
        }
    }
    pub(crate) fn finish_facility(&mut self) -> usize {
        let (at, id) = self.industry.due.pop_first().unwrap();
        self.now = at;
        let catalog = self.catalog.clone();
        let index = catalog
            .stations
            .facilities
            .iter()
            .position(|f| f.id == id)
            .unwrap();
        let f = &catalog.stations.facilities[index];
        for (item, q) in &f.inputs {
            if catalog.items.contains_key(item) {
                *self.raw_mut(f.station, item) -= q;
                if !catalog.items[item].manufactured
                    && let (Some(g), Some(r)) = (&mut self.industry.frontier, &catalog.frontier)
                {
                    g.schedule_return(at, r, item, *q);
                }
            }
        }
        for (item, q) in &f.outputs {
            if catalog.items.contains_key(item) {
                *self.raw_mut(f.station, item) += q;
            }
        }
        self.industry.consumed_ore += f.inputs.get("ore").copied().unwrap_or(0);
        *self.industry.completed.entry(id).or_default() += 1;
        self.dispatch(f.station);
        index
    }
    pub(crate) fn check_industry(&mut self) -> Result<()> {
        self.catalog.stations.validate(&self.catalog.items)?;
        let defs = &self.catalog.stations.facilities;
        let mut active = BTreeSet::new();
        for (at, id) in &self.industry.due {
            ensure!(
                active.insert(id)
                    && defs.iter().any(|f| f.id == *id
                        && self.runs_left(f) > 0
                        && *at >= self.now
                        && *at - self.now <= u64::from(f.cycle_ms)),
                "invalid deadline for {id}"
            );
        }
        for (id, n) in &self.industry.completed {
            ensure!(
                defs.iter().any(|f| f.id == *id && *n <= f.funded_cycles),
                "invalid count for {id}"
            );
        }
        ensure!(
            self.industry
                .port
                .keys()
                .all(|id| self.catalog.items.contains_key(id)),
            "unknown Proxima stock"
        );
        for site in [Site::Proxima, Site::NewSol] {
            let products = self.products(site)?;
            let free = self.available(site, &products)?;
            for (id, item) in &self.catalog.items {
                if item.manufactured && products.contains_key(id) {
                    continue;
                }
                let limit = self
                    .allocation(site, id)
                    .unwrap_or(if site == Site::NewSol {
                        item.depot_demand
                    } else {
                        0
                    });
                ensure!(
                    self.raw(site, id) <= limit.min(item.depot_demand),
                    "invalid {site:?} stock of {id}"
                );
            }
            for f in defs.iter().filter(|f| f.station == site) {
                ensure!(
                    self.status(f, &free, &products) != "ready",
                    "missing deadline for {}",
                    f.id
                );
                for (id, q) in &f.outputs {
                    ensure!(
                        products[id]
                            <= q * (f.buffer_cycles - u32::from(self.deadline(f).is_some())),
                        "buffer overflow for {id}"
                    );
                }
            }
        }
        let consumed: u64 = defs
            .iter()
            .map(|f| {
                u64::from(f.inputs.get("ore").copied().unwrap_or(0)) * u64::from(self.completed(f))
            })
            .sum();
        ensure!(
            consumed + u64::from(self.depot["ore"]) + u64::from(self.raw(Site::Proxima, "ore"))
                <= u64::from(self.catalog.items["ore"].field_stock - self.field["ore"])
                    + self
                        .galaxy()
                        .map_or(0, |g| g.regional_ore + g.recovery.home_ore),
            "inconsistent ore balances"
        );
        self.industry.consumed_ore = consumed as u32;
        Ok(())
    }
    pub fn stations(&self) -> Value {
        let mut result = json!({});
        for site in [Site::Proxima, Site::NewSol] {
            result[format!("{site:?}")] = self.station_view(site, None);
        }
        result
    }

    // A fill affects only local stock, funds and dispatch. Facility completions
    // reset the store's baseline before the next fill.
    pub(crate) fn update_station(&self, previous: &mut Value, site: Site) -> Value {
        let key = format!("{site:?}");
        let patch = self.station_view(site, Some(&mut previous[&key]));
        let mut delta = json!({});
        if patch.as_object().is_some_and(|o| !o.is_empty()) {
            delta[&key] = patch;
        }
        delta
    }

    // Share the projection between full snapshots and fill deltas. Between
    // completions, recipes and completion counters cannot change. A fill can
    // still reprice other items, exhaust funds or start multiple jobs.
    fn station_view(&self, site: Site, mut baseline: Option<&mut Value>) -> Value {
        let full = baseline.is_none();
        let mut view = json!({});
        // Only allocate paths in the patch for changed leaves. Null is a
        // real value, so a full snapshot always emits even nullable fields.
        macro_rules! emit {
            ($value:expr, $($key:expr),+) => {{
                let value = Value::from($value);
                if let Some(old) = baseline.as_deref_mut() {
                    if old$([$key])+ != value {
                        old$([$key])+ = value.clone();
                        view$([$key])+ = value;
                    }
                } else {
                    view$([$key])+ = value;
                }
            }};
        }
        let products = self.products(site).unwrap();
        let free = self.available(site, &products).unwrap();
        if full {
            view["facilities"] = json!({});
            view["market"] = json!({});
        }
        let mut production = Stock::new();
        let mut usage = Stock::new();
        let mut credits = 0u64;
        for (id, item) in &self.catalog.items {
            let stock = self.raw(site, id);
            let bid = self.bid_with_stock(site, id, &products);
            let ask = self.ask(site, id);
            if bid.is_none() && ask.is_none() {
                continue;
            }
            if self.manager(site).is_none()
                && let Some(units) = self.allocation(site, id)
            {
                credits += u64::from(units - stock) * u64::from(item.credits_per_unit);
            }
            let (demand, buy) = bid.unwrap_or_default();
            let (supply, sell) = ask.unwrap_or_default();
            let lot_price = if bid.is_some() { buy } else { sell };
            // The lot is authoritative. Display the unit quote to the nearest cent.
            let unit =
                (u128::from(lot_price) + u128::from(item.sale_lot / 2)) / u128::from(item.sale_lot);
            let unit = unit as u64;
            emit!(stock, "market", id, "stock");
            emit!(demand, "market", id, "demand");
            emit!(supply, "market", id, "supply");
            emit!(lot_price, "market", id, "lot_credits");
            emit!(unit, "market", id, "credits_per_unit");
            emit!(bid.map(|_| unit), "market", id, "bid");
            emit!(ask.map(|_| unit), "market", id, "ask");
            if full {
                view["market"][id]["lot"] = item.sale_lot.into();
            }
        }
        for f in self
            .catalog
            .stations
            .facilities
            .iter()
            .filter(|f| f.station == site)
        {
            emit!(
                self.status(f, &free, &products),
                "facilities",
                &f.id,
                "status"
            );
            emit!(self.deadline(f), "facilities", &f.id, "due_ms");
            if full {
                for (id, n) in &f.inputs {
                    *usage.entry(id.clone()).or_default() += self.completed(f) * n;
                }
                for (id, n) in &f.outputs {
                    production.insert(id.clone(), self.completed(f) * n);
                }
                let row = &mut view["facilities"][&f.id];
                row["completed"] = self.completed(f).into();
                row["funded_cycles"] = f.funded_cycles.into();
                row["runs_left"] = self.runs_left(f).into();
            }
        }
        if let Some(m) = self.manager(site) {
            credits = self.funds(m);
        }
        emit!(credits, "credits_remaining");
        if full {
            view["fuel_price"] = serde_json::json!(self.catalog.fuel_price);
            view["produced"] = json!(production);
            view["used"] = json!(usage);
            view["products"] = json!(products);
        } else {
            for (id, n) in &products {
                emit!(*n, "products", id);
            }
        }
        if site == Site::NewSol {
            if full || !view["market"]["ore"].is_null() {
                view["ore"] = view["market"]["ore"].clone();
                if let Some(old) = baseline.as_deref_mut() {
                    old["ore"] = old["market"]["ore"].clone();
                }
            }
            if let Some(f) = self.catalog.stations.facilities.iter().find(|f| {
                f.station == site && f.id == "repair_yard" && f.inputs.contains_key("ore")
            }) {
                let q = f.inputs["ore"];
                let units =
                    ((f.funded_cycles - self.completed(f)) * q).saturating_sub(self.depot["ore"]);
                emit!(self.deadline(f), "repair_yard", "due_ms");
                emit!(
                    u64::from(units) * u64::from(self.catalog.items["ore"].credits_per_unit),
                    "repair_yard",
                    "credits_remaining"
                );
                if full {
                    let yard = &mut view["repair_yard"];
                    yard["completed"] = self.completed(f).into();
                    yard["funded_repairs"] = f.funded_cycles.into();
                    yard["ore_per_repair"] = q.into();
                    yard["cycle_ms"] = f.cycle_ms.into();
                    yard["consumed"] = (q * self.completed(f)).into();
                }
            }
        }
        view
    }
}

// Version 5 data packs and pinned saves used a single contract.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyYard {
    ore_per_repair: u32,
    cycle_ms: u32,
    funded_repairs: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StationFile {
    #[serde(default)]
    managers: Vec<crate::market::Manager>,
    #[serde(default)]
    facilities: Vec<Facility>,
    depot_repair_yard: Option<LegacyYard>,
}
impl From<StationFile> for Stations {
    fn from(file: StationFile) -> Self {
        let mut facilities = file.facilities;
        if let Some(old) = file.depot_repair_yard {
            facilities.push(Facility {
                id: "repair_yard".into(),
                name: "Repair yard".into(),
                station: Site::NewSol,
                inputs: Stock::from([("ore".into(), old.ore_per_repair)]),
                maintenance: None,
                outputs: Stock::new(),
                buffer_cycles: 1,
                cycle_ms: old.cycle_ms,
                funded_cycles: old.funded_repairs,
            });
        }
        Self {
            facilities,
            managers: file.managers,
        }
    }
}

// Pinned definitions keep the projection's keys stable. Null is a real value
// (a cleared deadline), so this is a recursive overlay, not JSON Merge Patch.
pub fn changes(previous: &Value, current: &Value) -> Value {
    match (previous.as_object(), current.as_object()) {
        (Some(old), Some(new)) => Value::Object(
            new.iter()
                .filter(|(k, v)| old.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), changes(&previous[k], v)))
                .collect(),
        ),
        _ => current.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    #[test]
    fn one_load_cannot_start_two_jobs() {
        let mut c = Catalog::bundled();
        c.stations=serde_json::from_value(json!({"facilities":[
            {"id":"a","station":"NewSol","name":"A","inputs":{"ore":10},"cycle_ms":10,"funded_cycles":1},
            {"id":"b","station":"NewSol","name":"B","inputs":{"ore":10},"cycle_ms":10,"funded_cycles":1}
        ]})).unwrap();
        c.stations.validate(&c.items).unwrap();
        let mut w = World::with_catalog(vec![], c);
        for id in ["a", "b"] {
            *w.field.get_mut("ore").unwrap() -= 10;
            *w.raw_mut(Site::NewSol, "ore") += 10;
            w.dispatch(Site::NewSol);
            assert_eq!(w.industry.due.len(), 1);
            assert_eq!(w.industry.due.first().unwrap().1, id);
            w.finish_facility();
            assert_eq!(w.facility_due(), None);
        }
        assert_eq!(w.consumed(), 20);
        assert_eq!(w.bid(Site::NewSol, "ore").unwrap().0, 0);
    }

    #[test]
    fn full_buffer_suspends_processing_until_maintenance_finishes() {
        let mut c = Catalog::bundled();
        c.stations =
            serde_json::from_str(include_str!("../tests/fixtures/pre-market.json")).unwrap();
        let mut w = World::with_catalog(vec![], c);
        *w.field.get_mut("ice").unwrap() -= 40;
        *w.raw_mut(Site::NewSol, "ice") = 40;
        w.dispatch(Site::NewSol);
        let mut blocked = false;
        while w.facility_due().is_some() {
            w.finish_facility();
            let view = w.stations();
            let depot = &view["NewSol"];
            assert!(depot["products"]["coolant"].as_u64().unwrap() <= 6);
            blocked |= depot["facilities"]["ice_processor"]["status"] == "output_full";
            w.check_industry().unwrap();
        }
        assert!(blocked);
        assert_eq!(w.industry.completed["station_maintenance"], 10);
        assert_eq!(w.industry.completed["ice_processor"], 10);
    }
}
