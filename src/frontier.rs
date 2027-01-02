//! Persistent, sparsely populated systems. Only visited stations allocate books.
use super::*;
mod civic;
mod containers;
mod economy;
pub use containers::Source;
pub(crate) mod combat;
mod fuel;
mod hives;

pub(crate) mod geography;
mod lines;
mod resources;
mod services;
pub use lines::Policy;
mod skills;
mod topology;
use anyhow::ensure;
pub use combat::{Aim, Course, Mode, WeaponEvent};
pub use geography::Geography;
use serde_json::{Value, json};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(default)]
    pub geography: Geography,
    #[serde(skip)]
    network: std::sync::OnceLock<topology::Network>,
    pub seed: u64,
    pub systems: u32,
    pub core: u32,
    pub slots: u32,
    pub recovery_ms: u64,
    pub surplus_percent: u32,
    pub growth_limit_percent: u32,
    #[serde(skip)]
    geology: std::sync::OnceLock<resources::Geology>,
    pub goods: Stock,
    pub recipes: BTreeMap<String, Recipe>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    facility: String,
    inputs: Stock,
    outputs: Stock,
    fee: u64,
    ms: u64,
}
impl Recipe {
    fn is_bulk(&self) -> bool {
        !self.outputs.keys().any(|k| {
            matches!(
                k.as_str(),
                "laser" | "scanner" | "strip_miner" | "atlas_hull" | "excavator_hull"
            )
        })
    }
}
impl Rules {
    pub fn validate(&self, c: &Catalog) -> anyhow::Result<()> {
        ensure!(
            (2..=100_000).contains(&self.systems)
                && self.core > 0
                && self.core < self.systems
                && (1..=64).contains(&self.slots)
                && self.surplus_percent <= 100
                && self.growth_limit_percent <= 100
                && (1000..=86400000).contains(&self.recovery_ms),
            "invalid galaxy"
        );
        self.geography.validate()?;

        for (name, input, output) in [
            ("fuel", "ice", "fuel"),
            ("refine", "ore", "plate"),
            ("parts", "plate", "parts"),
        ] {
            ensure!(
                self.recipes.get(name).is_some_and(|v| v.fee <= 100_000_000
                    && v.inputs.len() == 1
                    && v.inputs.get(input).is_some_and(|n| (1..=1000).contains(n))
                    && v.outputs.len() == 1
                    && v.outputs
                        .get(output)
                        .is_some_and(
                            |n| (1..=if output == "fuel" { 100000 } else { 1000 }).contains(n)
                        )),
                "invalid supply recipe {name}"
            );
        }
        for k in ["ore", "copper", "titanium", "ice"] {
            ensure!(
                c.items.get(k).is_some_and(|v| !v.manufactured),
                "missing raw material {k}"
            );
        }
        for k in ["fuel_tank", "empty_tank"] {
            ensure!(
                c.items.get(k).is_some_and(|v| v.manufactured),
                "missing portable tank {k}"
            );
        }
        let mut names = std::collections::BTreeSet::new();
        ensure!(
            (0..self.systems).all(|s| names.insert(self.name(s))),
            "duplicate system names"
        );
        ensure!(self.goods.contains_key("plate"), "missing salvage plate");
        ensure!(
            self.goods.contains_key("circuit"),
            "missing station circuits"
        );
        for (id, n) in &self.goods {
            ensure!(
                catalog::valid(id, id) && *n > 0 && !c.items.contains_key(id),
                "invalid freight {id}"
            );
        }
        for (id, r) in &self.recipes {
            ensure!(
                catalog::valid(id, id)
                    && !r.facility.is_empty()
                    && (1..=86400000).contains(&r.ms)
                    && !r.inputs.is_empty()
                    && !r.outputs.is_empty()
                    && r.fee > 0
                    && r.inputs.iter().all(|(k, n)| *n > 0
                        && (self.goods.contains_key(k)
                            || c.items.get(k).is_some_and(|i| !i.manufactured)))
                    && r.outputs.iter().all(|(k, n)| *n > 0
                        && (self.goods.contains_key(k)
                            || c.items.get(k).is_some_and(|i| i.manufactured))),
                "invalid recipe {id}"
            );
        }
        Ok(())
    }
    fn hash(&self, s: u32) -> u64 {
        let mut x = self
            .seed
            .wrapping_add(u64::from(s).wrapping_mul(0x9e3779b97f4a7c15));
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        x ^ (x >> 27)
    }
    pub fn lanes(&self, s: u32) -> &[u32] {
        &self.network().lanes[s as usize]
    }
    pub fn resource(&self, s: u32) -> &'static str {
        if s >= self.systems {
            return ["ice", "copper", "titanium", "prism"][(self.hash(s) % 4) as usize];
        }
        if s != 0 {
            let (x, y) = self.network().positions[s as usize];
            return match self.hash(s) % 10 {
                0 => "prism",
                1..=3 => "ice",
                4 => "copper",
                5 => "titanium",
                _ if x < 0 => "copper",
                _ if y < 0 => "titanium",
                _ => "ice",
            };
        }
        match self.hash(s) % 10 {
            0 => "prism",
            1..=4 => "ice",
            _ => "ore",
        }
    }
    pub fn star(&self, s: u32) -> Value {
        json!({"id":s,"name":self.name(s),"lanes":self.lanes(s),"core":s<self.core,"specialty":self.resource(s),"capacity":self.capacity(s),"layout":self.layout(s)})
    }
    fn capacity(&self, s: u32) -> u32 {
        let scale = if self.rich(s) {
            15
        } else if s % self.systems >= self.core {
            3
        } else if s >= self.systems {
            2
        } else {
            1
        };
        (100 + (self.hash(s) >> 16) as u32 % 201) * scale
    }
    fn rich(&self, site: u32) -> bool {
        let system = site % self.systems;
        system >= self.core
            && self.hash(site ^ 0x8000_0000).is_multiple_of(20)
            && self.network().deep[system as usize]
    }
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Command {
    EstablishStation,
    SetMarketLevy(u32),
    InvestStation(u64),
    CollectLevy,
    EstablishDepot,
    BuyFuel {
        units: u32,
        max_price: u32,
    },
    SupplyFuel {
        units: u32,
        min_price: u32,
    },
    SetFuelPrice(Option<u32>),
    CollectFuel,
    FillTanks(u32),
    EmptyTanks(u32),
    Unfit,
    Jump(u32),
    Survey,
    SelectDeposit(u32),
    Traverse,
    Unload {
        item: String,
        units: u32,
    },
    Load {
        item: String,
        units: u32,
    },
    Limit {
        item: String,
        buy: bool,
        units: u32,
        price: u32,
    },
    Cancel(u64),
    Collect,
    OpenLine {
        facility: String,
    },
    UpgradeLine,
    ServiceLine,
    SetRent(Option<u32>),
    FundLine(u64),
    Automate(Option<Policy>),
    BuildAt {
        owner: usize,
        recipe: String,
        max_rent: u32,
    },
    Build(String),
    WaitForIndustry,
    Fit(String),
    Commission,
    CommissionHull(String),
    Recruit(String),
    Insure,
    Repair,
    RepairHull,
    RepairWear,
    Target(Option<Aim>),
    Maneuver(Option<Course>),
    Salvage,
}
#[derive(PartialEq, Eq, Serialize, Deserialize, Default, Debug, Clone)]
#[serde(default)]
pub(crate) struct Profile {
    pub system: u32,
    pub freight: Stock,
    pub fitted: Option<String>,
    pub skills: Stock,
    #[serde(skip_serializing_if = "Option::is_none")]
    training_until: Option<u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    practice: BTreeMap<String, skills::Practice>,
    #[serde(skip_serializing_if = "is_zero")]
    pub vein: u32,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Aim>,
    pub weapon_ready_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flight: Option<Box<combat::flight::Flight>>,
    #[serde(skip_serializing_if = "is_zero")]
    pub wear: u32,
    pub damage: u32,
    pub insured: bool,
    pub clones: u32,
}
fn is_zero(v: &u32) -> bool {
    *v == 0
}
impl PilotRecord {
    pub(crate) fn system(&self) -> u32 {
        self.profile.as_deref().map_or(0, |p| p.system)
    }
    pub(crate) fn profile_mut(&mut self) -> &mut Profile {
        self.profile.get_or_insert_with(Default::default)
    }
    pub(crate) fn level(&self, key: &str) -> u32 {
        self.profile
            .as_ref()
            .and_then(|p| p.skills.get(key))
            .copied()
            .unwrap_or(0)
    }
    pub(crate) fn fitting(&self) -> &str {
        self.profile
            .as_ref()
            .and_then(|p| p.fitted.as_deref())
            .unwrap_or_default()
    }
    pub(crate) fn scanner(&self) -> bool {
        self.fitting() == "scanner"
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Order {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    civic: bool,
    id: u64,
    owner: Option<usize>,
    item: String,
    buy: bool,
    units: u32,
    price: u32,
}
#[derive(Clone, Serialize, Deserialize)]
struct Trade {
    at: u64,
    item: String,
    price: u32,
    units: u32,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Account {
    #[serde(default)]
    ready_ms: u64,
    goods: Stock,
    credits: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Exchange {
    #[serde(skip)]
    changed_accounts: std::collections::BTreeSet<usize>,
    #[serde(skip)]
    book_changed: bool,
    #[serde(skip)]
    supplies_changed: bool,
    #[serde(skip)]
    civic_changed: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    lines: BTreeMap<usize, lines::Line>,
    #[serde(skip)]
    lines_changed: bool,
    #[serde(skip)]
    updates: Vec<(u64, Option<Order>)>,
    #[serde(skip)]
    executions: Vec<Trade>,
    #[serde(default, skip_serializing_if = "Stock::is_empty")]
    supplies: Stock,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    district: Option<civic::District>,

    orders: Vec<Order>,
    history: VecDeque<Trade>,
    accounts: BTreeMap<usize, Account>,
    slots: BTreeMap<String, Vec<u64>>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Job {
    Produce {
        station: String,
        pilot: usize,
        recipe: String,
    },
    Review {
        station: String,
    },
    Freight {
        station: String,
        item: String,
        units: u32,
    },
    Supply {
        station: String,
        recipe: String,
    },
    Renew,
    Hive(u32),
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Galaxy {
    #[serde(skip)]
    touched: std::collections::BTreeSet<String>,
    #[serde(skip)]
    deadlines: Vec<(u64, Option<Job>)>,
    #[serde(skip)]
    pub dirty_books: std::collections::BTreeSet<String>,
    #[serde(skip)]
    pub dirty_jobs: std::collections::BTreeSet<u64>,
    #[serde(skip)]
    pub containers: containers::Containers,
    #[serde(skip)]
    pub dirty_containers: std::collections::BTreeSet<(u32, Place, Source)>,
    pub depots: BTreeMap<u32, fuel::Depot>,
    #[serde(skip)]
    changed_depot: Option<u32>,
    #[serde(skip)]
    pub dirty_depots: std::collections::BTreeSet<u32>,
    pub exchanges: BTreeMap<String, Exchange>,
    serial: u64,
    pub jobs: BTreeMap<u64, VecDeque<Job>>,
    #[serde(default)]
    pub regional_ore: u64,
    pub recovery: resources::Recovery,
    #[serde(skip)]
    pub changed_sites: std::collections::BTreeSet<u32>,
    #[serde(skip)]
    pub dirty_reserves: std::collections::BTreeSet<u32>,
    pub reserves: BTreeMap<u32, [u32; 2]>,
    #[serde(default)]
    combat: BTreeMap<u32, u64>,
    #[serde(default)]
    surveys: BTreeMap<usize, std::collections::BTreeSet<u32>>,
    wrecks: BTreeMap<u32, u32>,
    #[serde(skip)]
    pub hives: hives::Hives,
    pub destroyed: BTreeMap<String, u64>,
    #[serde(default)]
    crafted: BTreeMap<String, u64>,
}
impl Galaxy {
    pub(crate) fn manufactured_balance(&self, id: &str) -> i128 {
        let mut balance = i128::from(self.crafted.get(id).copied().unwrap_or(0))
            - i128::from(self.destroyed.get(id).copied().unwrap_or(0));
        balance -= self.hives.carried(id);
        for bin in self.containers.values().flat_map(|bins| bins.values()) {
            balance -= i128::from(bin.get(id).copied().unwrap_or(0));
        }
        for x in self.exchanges.values() {
            for a in x.accounts.values() {
                balance -= i128::from(a.goods.get(id).copied().unwrap_or(0));
            }
            for o in &x.orders {
                if o.owner.is_some() && !o.buy && o.item == id {
                    balance -= i128::from(o.units);
                }
            }
        }
        balance
    }
    pub fn due(&self) -> Option<u64> {
        self.jobs.first_key_value().map(|(t, _)| *t)
    }
    fn enqueue(&mut self, at: u64, job: Job) {
        self.deadlines.push((at, Some(job.clone())));
        self.jobs.entry(at).or_default().push_back(job);
    }
}
fn station(p: &PilotRecord) -> String {
    format!("{}/Port", p.system())
}
fn require(ok: bool, msg: &str) -> Result<(), Failure> {
    if ok {
        Ok(())
    } else {
        Err(Failure::Frontier(msg.into()))
    }
}
fn take(stock: &mut Stock, item: &str, units: u32) -> Result<(), Failure> {
    let n = stock.get(item).copied().unwrap_or(0);
    if n < units {
        return Err(Failure::InsufficientStock {
            item: item.into(),
            available: n,
        });
    }
    if n == units {
        stock.remove(item);
    } else {
        stock.insert(item.into(), n - units);
    }
    Ok(())
}
fn pay(p: &mut PilotRecord, price: u64) -> Result<(), Failure> {
    p.credits = p
        .credits
        .checked_sub(price)
        .ok_or(Failure::InsufficientCredits {
            required: price,
            available: p.credits,
        })?;
    Ok(())
}
impl Exchange {
    const HISTORY_LIMIT: usize = 128;

    // Store the first trade time and successive gaps. Keep public history
    // absolute, including multiple executions at the same millisecond.
    pub(crate) fn storage_packet(&mut self) -> anyhow::Result<Vec<u8>> {
        ensure!(self.history.len() <= Self::HISTORY_LIMIT, "too many trades");
        let history = std::mem::take(&mut self.history);
        let result = (|| {
            let mut rows = Vec::with_capacity(history.len());
            let mut prior = 0;
            for trade in &history {
                ensure!(trade.at >= prior, "out-of-order trade");
                rows.push((trade.at - prior, &trade.item, trade.price, trade.units));
                prior = trade.at;
            }
            crate::wire::encode_typed(&(&*self, rows))
        })();
        self.history = history;
        result
    }

    pub(crate) fn from_storage_packet(bytes: &[u8]) -> anyhow::Result<Self> {
        type Row = (u64, String, u32, u32);
        let (mut book, rows): (Self, Vec<Row>) =
            serde_json::from_value(crate::wire::decode(bytes)?)?;
        ensure!(
            book.history.is_empty() && rows.len() <= Self::HISTORY_LIMIT,
            "invalid trade history"
        );
        let mut at = 0u64;
        for (gap, item, price, units) in rows {
            at = at
                .checked_add(gap)
                .ok_or_else(|| anyhow::anyhow!("trade time overflow"))?;
            book.history.push_back(Trade {
                at,
                item,
                price,
                units,
            });
        }
        Ok(book)
    }

    fn seed(r: &Rules, system: u32) -> Self {
        let mut x = Self::default();
        for (i, item) in ["ore", "ice", "prism"].into_iter().enumerate() {
            let price = [200, 300, 1600][i] + u32::from(r.resource(system) != item) * 200;
            x.orders.push(Order {
                civic: false,
                id: i as u64 + 1,
                owner: None,
                item: item.into(),
                buy: true,
                units: 30,
                price,
            });
        }
        for (i, item) in ["laser", "scanner", "atlas_hull"].into_iter().enumerate() {
            if r.goods.contains_key(item) {
                x.orders.push(Order {
                    civic: false,
                    id: 4 + i as u64,
                    owner: None,
                    item: item.into(),
                    buy: false,
                    units: 2,
                    price: [3500, 4500, 12000][i],
                });
            }
        }
        if system != 0 {
            x.seed_services(r, system);
        }

        if system == 0 {
            x.supplies = Self::home_supplies();
        }
        let district = civic::District::new(None, 25000);
        x.district = Some(district);

        x
    }
    fn settle(&mut self, order: &Order, qty: u32, price: u32) {
        if let Some(id) = order.owner {
            self.changed_accounts.insert(id);
            let a = self.accounts.entry(id).or_default();
            if order.buy {
                *a.goods.entry(order.item.clone()).or_default() += qty;
                a.credits += u64::from(order.price - price) * u64::from(qty);
            } else {
                a.credits += u64::from(price) * u64::from(qty);
            }
        }
    }
    // Seller inventory and the buyer's maximum spend have already been escrowed.
    fn cross(&mut self, mut order: Order, now: u64) -> u32 {
        let mut consumed = 0;
        while order.units > 0 {
            let Some(i) = self
                .orders
                .iter()
                .enumerate()
                .filter(|(_, o)| {
                    o.owner != order.owner
                        && o.item == order.item
                        && o.buy != order.buy
                        && if order.buy {
                            o.price <= order.price
                        } else {
                            o.price >= order.price
                        }
                })
                .min_by_key(|(_, o)| {
                    (
                        if order.buy {
                            o.price
                        } else {
                            u32::MAX - o.price
                        },
                        o.id,
                    )
                })
                .map(|(i, _)| i)
            else {
                break;
            };
            let maker = self.orders[i].clone();
            let qty = maker.units.min(order.units);
            // Leave unmatched quantities escrowed if a settlement account is full.
            // Collecting its balance or cancelling the order frees it for later use.
            let (buyer, seller) = if order.buy {
                (&order, &maker)
            } else {
                (&maker, &order)
            };
            let fits = |owner: Option<usize>, per_unit: u32| {
                owner.is_none_or(|id| {
                    self.accounts[&id]
                        .credits
                        .checked_add(u64::from(per_unit) * u64::from(qty))
                        .is_some()
                })
            };
            if !fits(seller.owner, maker.price) || !fits(buyer.owner, buyer.price - maker.price) {
                break;
            }
            let fee = if let Some(c) = &mut self.district {
                if maker.owner.is_some() {
                    c.economy.observe(&order.item, maker.price, qty);
                    self.civic_changed = true;
                }
                self.civic_changed |= c.economy.levy_bps > 0;
                if seller.owner.is_some() {
                    c.economy.toll(u64::from(maker.price) * u64::from(qty))
                } else {
                    0
                }
            } else {
                0
            };
            self.settle(&maker, qty, maker.price);
            self.settle(&order, qty, maker.price);
            if let Some(id) = seller.owner {
                self.accounts.get_mut(&id).unwrap().credits -= fee;
            }
            if buyer.civic {
                let c = self.district.as_mut().expect("station budget");
                c.pay_bid(qty, buyer.price, maker.price);
                self.civic_changed = true;
            } else if order.buy
                && order.owner.is_none()
                && order.price > maker.price
                && let Some(c) = &mut self.district
            {
                // An unused portion of a repair bill is service revenue.
                c.sales_income(u64::from(order.price - maker.price) * u64::from(qty));
                self.civic_changed = true;
            }
            if seller.owner.is_none()
                && let Some(c) = &mut self.district
            {
                c.sales_income(u64::from(maker.price) * u64::from(qty));
                self.civic_changed = true;
            }
            if maker.owner.is_none() && maker.buy {
                consumed += qty;
            }
            self.history.push_back(Trade {
                at: now,
                item: order.item.clone(),
                price: maker.price,
                units: qty,
            });
            self.executions.push(self.history.back().unwrap().clone());
            if self.history.len() > Self::HISTORY_LIMIT {
                self.history.pop_front();
            }
            order.units -= qty;
            self.orders[i].units -= qty;
            if self.orders[i].units == 0 {
                self.orders.swap_remove(i);
                self.updates.push((maker.id, None));
            } else {
                self.updates.push((maker.id, Some(self.orders[i].clone())));
            }
        }
        if order.units > 0 {
            self.updates.push((order.id, Some(order.clone())));
            self.orders.push(order);
        }
        consumed
    }
}

impl World {
    pub fn star(&self, id: u32) -> Option<Value> {
        let r = self.catalog.frontier.as_ref().filter(|r| id < r.systems)?;
        let mut data = r.star(id);
        if id != 0 && r.has_belt(id) {
            data["deposit"] = r.deposit(id);
        }
        if id == 0 || !r.has_belt(id) {
            data["capacity"] = Value::Null;
        }
        let mut positions = r.points(r.layout(id));
        for p in [
            Place::Field,
            Place::Outpost,
            Place::Shipyard,
            Place::FuelDepot,
        ] {
            if !r.present(id, p, self.galaxy()?) {
                positions.remove(&format!("{p:?}"));
            }
        }
        if r.present(id, Place::FuelDepot, self.galaxy()?) {
            data["fuelDepot"] = self
                .galaxy()?
                .depots
                .get(&id)
                .cloned()
                .unwrap_or_else(|| fuel::Depot::npc(id, self.catalog.fuel_price))
                .public();
        }
        data["positions"] = json!(positions);
        data["markets"] = json!({});
        if r.can_dock(id, Place::Port, self.galaxy()?) {
            let place = Place::Port;
            let key = format!("{id}/{place:?}");
            let orders = self
                .galaxy()
                .and_then(|g| g.exchanges.get(&key))
                .map_or_else(|| Exchange::seed(r, id).orders, |x| x.orders.clone());
            data["markets"][format!("{place:?}")] = json!(orders);
        }
        Some(data)
    }
    pub(crate) fn initialize_frontier(&mut self) {
        if let Some(r) = self.catalog.frontier.as_ref() {
            let g = self.industry.frontier.get_or_insert_with(Default::default);
            g.exchanges
                .entry("0/Port".into())
                .or_insert_with(|| Exchange::seed(r, 0));
        }
    }
    pub(crate) fn validate_frontier(&mut self) -> anyhow::Result<()> {
        let Some(r) = self.catalog.frontier.as_ref() else {
            ensure!(self.galaxy().is_none(), "frontier without rules");
            return Ok(());
        };
        r.validate(&self.catalog)?;
        let gathered = self.gathered_ore();
        let g = self.industry.frontier.as_mut().unwrap();
        ensure!(
            g.depots
                .iter()
                .all(|(&s, d)| d.validate(s, r, self.pilots.len())),
            "invalid fuel depot"
        );
        g.hives.validate(r, g)?;
        g.validate_resources(r, &self.catalog.items, self.now)?;
        ensure!(
            (u64::from(self.industry.consumed_ore)..=gathered).contains(&g.recovery.ore_consumed()),
            "ore scheduled twice"
        );
        ensure!(
            g.surveys.iter().all(
                |(org, sites)| self.pilots.iter().any(|p| p.record.org == *org)
                    && sites.iter().all(|s| *s < r.systems)
            ),
            "invalid survey"
        );
        for p in &self.pilots {
            ensure!(
                p.record.system() < r.systems
                    && r.present(p.record.system(), p.record.place, g)
                    && p.record.fuel <= p.record.tank_capacity(&self.catalog.ships[&p.record.ship])
                    && (!p.record.docked || r.can_dock(p.record.system(), p.record.place, g))
                    && p.record.profile.as_ref().is_none_or(|v| v.wear <= 100
                        && v.vein <= 2
                        && v.freight
                            .keys()
                            .all(|k| k != "fuel" && r.goods.contains_key(k))),
                "invalid regional pilot"
            );
            ensure!(
                p.volume(&self.catalog)
                    <= u64::from(self.catalog.ships[&p.record.ship].cargo_volume),
                "overloaded ship"
            );
        }
        let mut pipeline: BTreeMap<&str, Stock> = BTreeMap::new();
        let mut reviews = std::collections::BTreeSet::new();
        for (at, jobs) in &g.jobs {
            ensure!(*at >= self.now && !jobs.is_empty(), "invalid job time");
            for job in jobs {
                match job {
                    Job::Produce {
                        station,
                        pilot,
                        recipe,
                    } => ensure!(
                        g.exchanges.contains_key(station)
                            && *pilot < self.pilots.len()
                            && r.recipes.contains_key(recipe),
                        "invalid build job"
                    ),
                    Job::Review { station } => ensure!(
                        reviews.insert(station)
                            && g.exchanges.get(station).is_some_and(|x| x.has_review(*at)),
                        "invalid district review"
                    ),
                    Job::Freight {
                        station,
                        item,
                        units,
                    } => ensure!(
                        *units == if item == "fuel" { 500 } else { 5 }
                            && g.exchanges
                                .get(station)
                                .is_some_and(|x| x.district.is_some())
                            && matches!(item.as_str(), "ore" | "parts" | "plate" | "fuel"),
                        "invalid freight"
                    ),
                    Job::Supply { station, recipe } => ensure!(
                        g.exchanges.contains_key(station)
                            && matches!(recipe.as_str(), "fuel" | "refine" | "parts"),
                        "invalid supply job"
                    ),
                    Job::Hive(s) => ensure!(*s >= r.core && *s < r.systems, "invalid hive system"),
                    Job::Renew => {}
                }
                let (station, k, n) = match job {
                    Job::Supply { station, recipe } => {
                        let (k, n) = r.recipes[recipe].outputs.first_key_value().unwrap();
                        (station, k, *n)
                    }
                    Job::Freight {
                        station,
                        item,
                        units,
                    } => (station, item, *units),
                    _ => continue,
                };
                let count = pipeline
                    .entry(station)
                    .or_default()
                    .entry(k.clone())
                    .or_default();
                *count = count
                    .checked_add(n)
                    .ok_or_else(|| anyhow::anyhow!("overflowing inbound stock"))?;
            }
        }
        for (key, x) in &g.exchanges {
            ensure!(
                key.strip_suffix("/Port")
                    .and_then(|s| s.parse::<u32>().ok())
                    .is_some_and(|s| s < r.systems),
                "invalid station"
            );
            ensure!(x.valid_procurement(), "invalid station procurement");
            ensure!(
                x.district.as_ref().is_some_and(|d| d.balanced()
                    && d.scheduled() == reviews.contains(key)
                    && d.economy
                        .valid(&pipeline.remove(key.as_str()).unwrap_or_default())
                    && d.economy.founder.is_none_or(|id| id < self.pilots.len())),
                "invalid district accounts"
            );
            ensure!(x.valid_lines(r), "invalid workshop");
            ensure!(
                x.accounts.keys().all(|id| *id < self.pilots.len())
                    && x.orders
                        .iter()
                        .all(|o| o.owner.is_none_or(|id| id < self.pilots.len())
                            && o.price > 0
                            && o.units > 0),
                "invalid book"
            );
            ensure!(
                x.slots.values().all(|v| v.len() == r.slots as usize),
                "invalid production slots"
            );
        }
        Ok(())
    }
    pub(crate) fn galaxy(&self) -> Option<&Galaxy> {
        self.industry.frontier.as_deref()
    }
    // Send each job once, even when thousands share a deadline. A null job pops the FIFO.
    pub(crate) fn frontier_patch(&mut self) -> Value {
        let g = self.industry.frontier.as_mut().unwrap();
        let mut patch = json!({"serial":g.serial,"regional_ore":g.regional_ore,"wrecks":g.wrecks,"destroyed":g.destroyed,"crafted":g.crafted});
        if let Some(s) = g.changed_depot.take() {
            g.dirty_depots.insert(s);
            patch["depot"] = json!([s, g.depots[&s]]);
        }
        if !g.changed_sites.is_empty() {
            let sites = std::mem::take(&mut g.changed_sites);
            g.dirty_reserves.extend(sites.iter().copied());
            patch["reserves"] = json!(
                sites
                    .into_iter()
                    .map(|s| (s, g.reserves[&s]))
                    .collect::<BTreeMap<_, _>>()
            );
        }
        if std::mem::take(&mut g.recovery.dirty) {
            patch["recovery"] = json!(g.recovery);
        }
        g.dirty_books.extend(g.touched.iter().cloned());
        g.dirty_jobs.extend(g.deadlines.iter().map(|(at, _)| *at));
        for key in std::mem::take(&mut g.touched) {
            let x = g.exchanges.get_mut(&key).unwrap();
            let mut changes = json!({"slots":x.slots});
            if std::mem::take(&mut x.supplies_changed) {
                changes["supplies"] = json!(x.supplies);
            } else if x.book_changed && !x.supplies.is_empty() {
                // The fleet chart already contains opening stock. A regular
                // replay still needs a complete book on first encounter.
                changes["supplies"] = json!(x.supplies);
            }
            if x.district.is_some() && (changes.get("supplies").is_some() || x.civic_changed) {
                changes["district"] = json!(x.district);
                x.civic_changed = false;
            }
            if std::mem::take(&mut x.lines_changed) || (x.book_changed && !x.lines.is_empty()) {
                changes["lines"] = json!(x.lines);
                x.changed_accounts.extend(x.lines.keys().copied());
            }
            if std::mem::take(&mut x.book_changed) {
                changes["orders"] = json!(x.orders);
                changes["history"] = json!(x.history);
                x.updates.clear();
                x.executions.clear();
            } else {
                if !x.updates.is_empty() {
                    changes["updates"] = json!(std::mem::take(&mut x.updates));
                }
                if !x.executions.is_empty() {
                    changes["executions"] = json!(std::mem::take(&mut x.executions));
                }
            }
            for owner in std::mem::take(&mut x.changed_accounts) {
                changes["accounts"][owner.to_string()] = json!(x.accounts[&owner]);
            }
            patch["exchanges"][&key] = changes;
        }
        if !g.deadlines.is_empty() {
            patch["jobs"] = json!(std::mem::take(&mut g.deadlines));
        }
        patch
    }
    pub fn frontier_state(&self) -> Value {
        json!(self.galaxy())
    }
    pub(crate) fn frontier_due(&self) -> Option<u64> {
        self.galaxy().and_then(Galaxy::due)
    }
    pub(crate) fn complete_job(&mut self) -> Job {
        let g = self.industry.frontier.as_mut().unwrap();
        let mut first = g.jobs.first_entry().unwrap();
        self.now = *first.key();
        g.deadlines.push((self.now, None));
        let job = first.get_mut().pop_front().unwrap();
        if first.get().is_empty() {
            first.remove();
        }
        let rules = self.catalog.frontier.as_ref().unwrap();
        match &job {
            Job::Hive(s) => {
                self.hive_job(*s);
                return job;
            }
            Job::Review { station } => {
                self.civic_review(station);
                return job;
            }
            Job::Freight {
                station,
                item,
                units,
            } => {
                let x = g.exchanges.get_mut(station).unwrap();
                *x.supplies.entry(item.clone()).or_default() += units;
                x.district.as_mut().unwrap().economy.delivered(item, *units);
                x.receive(*units);
                x.supplies_changed = true;
                g.touched.insert(station.clone());
                g.manufacture(station, rules, self.now);
                g.wake_lines(station, rules, self.now);
            }
            Job::Produce {
                station,
                pilot,
                recipe,
            } => {
                g.touched.insert(station.clone());
                let x = g.exchanges.get_mut(station).unwrap();
                let recipe = &rules.recipes[recipe];
                x.changed_accounts.insert(*pilot);
                let account = x.accounts.entry(*pilot).or_default();
                for (k, n) in &recipe.outputs {
                    if self.catalog.items.contains_key(k) {
                        *g.crafted.entry(k.clone()).or_default() += u64::from(*n);
                    }
                    *account.goods.entry(k.clone()).or_default() += n;
                }
                for (k, n) in &recipe.inputs {
                    if self.catalog.items.get(k).is_some_and(|i| !i.manufactured) {
                        g.schedule_return(self.now, rules, k, *n);
                    }
                }
            }
            Job::Supply { station, recipe } => {
                g.touched.insert(station.clone());
                let x = g.exchanges.get_mut(station).unwrap();
                let def = &rules.recipes[recipe];
                for (k, n) in &def.outputs {
                    x.supplies_changed = true;
                    x.district.as_mut().unwrap().economy.delivered(k, *n);
                    *x.supplies.entry(k.clone()).or_default() += n;
                }
                for (k, n) in &def.inputs {
                    if self.catalog.items.get(k).is_some_and(|i| !i.manufactured) {
                        g.schedule_return(self.now, rules, k, *n);
                    }
                }
                g.manufacture(station, rules, self.now);
            }
            Job::Renew => {
                g.release_resources(self.now, rules, &self.catalog.items, &mut self.field)
            }
        }
        if let Job::Produce { station, .. } | Job::Supply { station, .. } = &job {
            g.wake_lines(station, rules, self.now);
        }
        job
    }

    fn commerce(&mut self, id: usize, c: &Command) -> Result<(), Failure> {
        use Command::*;
        let r = self.catalog.frontier.as_ref().unwrap();
        let pilot = &self.pilots[id];
        let key = station(&pilot.record);
        let system = pilot.record.system();
        let yard = match c {
            Commission | CommissionHull(_) => true,
            OpenLine { facility } => facility == "shipyard",
            Build(name) | BuildAt { recipe: name, .. } => r
                .recipes
                .get(name)
                .is_some_and(|v| v.facility == "shipyard"),
            _ => false,
        };
        require(
            pilot.record.docked
                && pilot.record.place == if yard { Place::Shipyard } else { Place::Port },
            if yard {
                "dock at a shipyard"
            } else {
                "dock at a station"
            },
        )?;
        let pilot_volume = pilot.volume(&self.catalog);
        let free = u64::from(self.catalog.ships[&pilot.record.ship].cargo_volume)
            .saturating_sub(pilot_volume);
        let p = &mut self.pilots[id].record;
        let g = self.industry.frontier.get_or_insert_with(Default::default);
        let x = g.exchanges.entry(key.clone()).or_insert_with(|| {
            let mut x = Exchange::seed(r, system);
            x.book_changed = true;
            x
        });
        let a = x.accounts.entry(id).or_default();
        match c {
            Load { item, units } | Unload { item, units } | Limit { item, units, .. } => {
                let raw = self.catalog.items.get(item);
                let volume = raw
                    .map(|i| i.volume)
                    .or_else(|| r.goods.get(item).copied())
                    .ok_or(Failure::Frontier("unsupported commodity".into()))?;
                require(*units > 0 && *units <= 100000, "invalid quantity")?;
                if let Limit { buy, price, .. } = c {
                    require(
                        *price > 0 && *price <= 100_000_000 && x.orders.len() < 4096,
                        "invalid price or book full",
                    )?;
                    if *buy {
                        pay(p, u64::from(*units) * u64::from(*price))?;
                    } else {
                        take(&mut a.goods, item, *units)?;
                    }
                    g.serial += 1;
                    let trades_before = x.executions.len();
                    let used = x.cross(
                        Order {
                            civic: false,
                            id: g.serial + 32,
                            owner: Some(id),
                            item: item.clone(),
                            buy: *buy,
                            units: *units,
                            price: *price,
                        },
                        self.now,
                    );
                    let x_trades_empty = x.executions.len() == trades_before;
                    if used > 0 {
                        x.supplies_changed = true;
                        *x.supplies.entry(item.clone()).or_default() += used;
                        if matches!(item.as_str(), "ore" | "ice") {
                            g.manufacture(&key, r, self.now);
                        }
                    }
                    if used > 0 || !x_trades_empty || economy::traded(item) {
                        g.activate(&key, self.now);
                    }
                    if used > 0 || !x_trades_empty {
                        p.work(self.now, "trade", "brokerage", 20, 250);
                    }
                } else if item == "fuel" {
                    let amount = *units;
                    if matches!(c, Load { .. }) {
                        p.check_fill(&self.catalog.ships[&p.ship], amount)?;
                        take(&mut a.goods, item, *units)?;
                        p.fuel += amount;
                    } else {
                        let fuel = p.fuel.checked_sub(amount).ok_or(Failure::NoFuel)?;
                        let old = a.goods.get(item).copied().unwrap_or(0);
                        a.goods.insert(
                            item.clone(),
                            old.checked_add(*units).ok_or(Failure::StockOverflow)?,
                        );
                        p.fuel = fuel;
                    }
                } else {
                    if matches!(c, Load { .. }) && u64::from(*units) * u64::from(volume) > free {
                        return Err(Failure::HoldFull);
                    }
                    if raw.is_none() && matches!(c, Unload { .. }) && p.profile.is_none() {
                        return Err(Failure::InsufficientCargo);
                    }
                    if matches!(c, Load { .. }) && a.goods.get(item).copied().unwrap_or(0) < *units
                    {
                        return Err(Failure::InsufficientStock {
                            item: item.clone(),
                            available: a.goods.get(item).copied().unwrap_or(0),
                        });
                    }
                    let cargo = if raw.is_some() {
                        &mut p.cargo
                    } else {
                        &mut p.profile_mut().freight
                    };
                    if matches!(c, Load { .. }) {
                        take(&mut a.goods, item, *units)?;
                        *cargo.entry(item.clone()).or_default() += units;
                    } else {
                        take(cargo, item, *units)?;
                        *a.goods.entry(item.clone()).or_default() += units;
                    }
                }
            }
            Cancel(order) => {
                let i = x
                    .orders
                    .iter()
                    .position(|o| o.id == *order && o.owner == Some(id))
                    .ok_or(Failure::Frontier("order not owned here".into()))?;
                let pending = &x.orders[i];
                if pending.buy {
                    a.credits = a
                        .credits
                        .checked_add(u64::from(pending.price) * u64::from(pending.units))
                        .ok_or(Failure::CreditOverflow)?;
                }
                let o = x.orders.swap_remove(i);
                x.updates.push((o.id, None));
                if !o.buy {
                    *a.goods.entry(o.item).or_default() += o.units;
                }
            }
            Collect => {
                p.credits = p
                    .credits
                    .checked_add(a.credits)
                    .ok_or(Failure::CreditOverflow)?;
                a.credits = 0;
            }
            OpenLine { .. }
            | UpgradeLine
            | ServiceLine
            | SetRent(_)
            | FundLine(_)
            | Automate(_) => {
                x.configure(id, p, r, self.now, c)?;
            }
            Build(name) | BuildAt { recipe: name, .. } => {
                let recipe = r
                    .recipes
                    .get(name)
                    .ok_or(Failure::Frontier("unknown blueprint".into()))?;
                let rental = if let BuildAt {
                    owner, max_rent, ..
                } = c
                {
                    Some((
                        *owner,
                        x.quote_line(*owner, id, recipe, self.now, *max_rent)?,
                    ))
                } else {
                    None
                };
                let a = x.accounts.get_mut(&id).unwrap();
                for (k, n) in &recipe.inputs {
                    require(a.goods.get(k).copied().unwrap_or(0) >= *n, "missing inputs")?;
                }
                pay(
                    p,
                    recipe
                        .fee
                        .checked_add(u64::from(rental.map_or(0, |(_, price)| price)))
                        .ok_or(Failure::CreditOverflow)?,
                )?;
                for (k, n) in &recipe.inputs {
                    take(&mut a.goods, k, *n)?;
                }
                if let Some(c) = &mut x.district {
                    c.tax(recipe.fee);
                    x.civic_changed = true;
                }
                let skill = p.proficiency("industry", &recipe.facility, self.now);
                let duration = (recipe.ms * 100).div_ceil(100 + u64::from(skill));
                let at = if let Some((owner, price)) = rental {
                    x.rent_line(owner, price, self.now, duration)
                } else {
                    x.reserve_slot(recipe, r.slots, self.now, duration)
                };
                let a = x.accounts.get_mut(&id).unwrap();
                a.ready_ms = a.ready_ms.max(at);
                g.enqueue(
                    at,
                    Job::Produce {
                        station: key,
                        pilot: id,
                        recipe: name.clone(),
                    },
                );
                let work = {
                    let until = p.profile_mut().training_until.get_or_insert(0);
                    let end = self.now + duration;
                    let credit = end.saturating_sub((*until).max(self.now));
                    *until = (*until).max(end);
                    credit
                };
                p.work(
                    self.now,
                    "industry",
                    &recipe.facility,
                    if recipe.is_bulk() { 20 } else { 75 },
                    work,
                );
            }
            Unfit => {
                require(
                    p.fuel <= self.catalog.ships[&p.ship].fuel_capacity && !p.fitting().is_empty(),
                    "empty excess fuel or fit a module first",
                )?;
                let old = p.profile_mut().fitted.take().unwrap();
                *a.goods.entry(old).or_default() += 1;
            }
            Fit(name) => {
                let hull = &self.catalog.ships[&p.ship];
                require(p.fitting() != name, "already fitted")?;
                if name == "tanker" && free < u64::from(hull.cargo_volume / 2) {
                    return Err(Failure::HoldFull);
                }
                if name != "tanker" && p.fuel > hull.fuel_capacity {
                    return Err(Failure::FuelCapacityExceeded);
                }
                require(
                    matches!(
                        name.as_str(),
                        "laser" | "scanner" | "strip_miner" | "tanker"
                    ),
                    "unknown fitting",
                )?;
                take(&mut a.goods, name, 1)?;
                if let Some(old) = p.profile_mut().fitted.replace(name.clone()) {
                    *a.goods.entry(old).or_default() += 1;
                }
            }
            Commission | CommissionHull(_) => {
                require(
                    !matches!(p.ship.as_str(), "atlas" | "excavator"),
                    "invalid ship",
                )?;
                let item = if let CommissionHull(item) = c {
                    item.as_str()
                } else {
                    "atlas_hull"
                };
                let hull = match item {
                    "atlas_hull" => "atlas",
                    "excavator_hull" => "excavator",
                    _ => return Err(Failure::Frontier("invalid hull".into())),
                };
                require(
                    self.catalog.ships.contains_key(hull)
                        && p.fitting() != "tanker"
                        && pilot_volume <= u64::from(self.catalog.ships[hull].cargo_volume)
                        && p.fuel <= self.catalog.ships[hull].fuel_capacity,
                    "invalid hull capacity",
                )?;
                take(&mut a.goods, item, 1)?;
                p.profile_mut().wear = 0;
                p.ship = hull.into();
                p.profile_mut().damage = 0;
            }
            Insure => {
                require(p.ship == "atlas", "insurance requires owned hull")?;
                require(
                    !p.profile.as_ref().is_some_and(|s| s.insured),
                    "already insured",
                )?;
                pay(p, 500)?;
                p.profile_mut().insured = true;
            }
            _ => unreachable!(),
        }
        Ok(())
    }
    // Returns true on destruction. Resolve rewards only after return fire.
    fn hit(&mut self, id: usize, amount: u32) -> bool {
        let p = &mut self.pilots[id];
        let system = p.record.system();
        let owned = matches!(p.record.ship.as_str(), "atlas" | "excavator");
        let hp = if owned { 160 } else { 100 };
        let wild = system >= self.catalog.frontier.as_ref().unwrap().core;
        let at_field = p.record.place == Place::Field;
        let profile = p.record.profile_mut();
        if profile.damage + amount < hp {
            profile.damage += amount;
            return false;
        }
        let g = self.industry.frontier.get_or_insert_with(Default::default);
        // Insurance tows the existing hull back with its prior damage and wear.
        // A free replacement, police seizure or recovered hull yields no scrap.
        let recovered = wild && owned && profile.insured;
        if wild && at_field && owned && !recovered {
            *g.wrecks.entry(system).or_default() += 1;
        }
        if let Some(due) = profile.combat_due() {
            self.weapons.remove(&combat::weapon_key(due, id));
        }
        profile.flight = None;
        profile.target = None;
        profile.insured = false;
        profile.clones += 1;
        if !recovered {
            profile.damage = 0;
            profile.wear = 0;
        }
        profile.vein = 0;
        profile.fitted = None;
        g.wreck_hold(&mut p.record);
        p.record.profile_mut().system = 0;
        if !recovered {
            p.record.ship = self.catalog.starter.clone();
        }
        p.record.fuel = 0;
        p.record.place = Place::Port;
        p.record.docked = true;
        if let Some((at, seq)) = p.deadline.take() {
            self.due.remove(&Reverse((at, seq, id)));
        }
        p.record.paused = !p.queue.is_empty();
        p.record.pause_after = false;
        self.refresh_spacing(id);
        true
    }
    pub(crate) fn industry_wait(&self, id: usize) -> u64 {
        let key = station(&self.pilots[id].record);
        self.galaxy()
            .and_then(|g| g.exchanges.get(&key))
            .and_then(|x| x.accounts.get(&id))
            .map_or(1, |a| a.ready_ms.saturating_sub(self.now).max(1))
    }
    // Only recruitment scans the roster. No midnight timers or counters to
    // reset. Earlier hires at the same deadline already occupy their slots.
    fn check_recruitment(&self, org: usize) -> Result<(), Failure> {
        const DAY: u64 = 86_400_000;
        let mut count = 0;
        let mut start = self.now;
        let mut last_hire = None;
        for pilot in &self.pilots {
            if pilot.record.org != org {
                continue;
            }
            count += 1;
            require(count < 100, "100-pilot limit reached")?;
            match pilot.record.enrollment {
                Enrollment::Idle => {}
                Enrollment::Started(at) => start = start.min(at),
                Enrollment::Hired(at) => last_hire = last_hire.max(Some(at)),
            }
        }
        let day = (self.now - start) / DAY;
        if (day == 0 && count >= 5)
            || (day > 0 && last_hire.is_some_and(|at| at >= start + day * DAY))
        {
            return Err(Failure::Frontier(format!(
                "daily pilot limit reached; next hire at {} ms game time",
                start + (day + 1) * DAY
            )));
        }
        Ok(())
    }

    pub(crate) fn frontier_action(&mut self, id: usize, cmd: &Command) -> Result<(), Failure> {
        use Command::*;
        let r = self
            .catalog
            .frontier
            .as_ref()
            .ok_or(Failure::Frontier("no frontier rules".into()))?;
        let pilot = &self.pilots[id].record;
        let s = pilot.system();
        if pilot.docked && !r.can_dock(s, pilot.place, self.galaxy().unwrap()) {
            return Err(Failure::InvalidLocation);
        }
        match cmd {
            EstablishDepot
            | BuyFuel { .. }
            | SupplyFuel { .. }
            | SetFuelPrice(_)
            | CollectFuel
            | FillTanks(_)
            | EmptyTanks(_) => self.fuel_command(id, cmd)?,
            SetMarketLevy(_) | CollectLevy | InvestStation(_) => {
                require(
                    pilot.docked && pilot.place == Place::Port,
                    "dock at the station",
                )?;
                let key = station(pilot);
                let g = self.industry.frontier.as_mut().unwrap();
                let x = g.exchanges.get_mut(&key).ok_or(Failure::InvalidLocation)?;
                let d = x.district.as_mut().unwrap();
                require(
                    d.economy.founder == Some(id),
                    "only the station founder can manage the port",
                )?;
                let p = &mut self.pilots[id].record;
                match cmd {
                    SetMarketLevy(rate) => {
                        require(*rate <= 1000, "maximum levy is 10%")?;
                        d.economy.levy_bps = *rate;
                    }
                    CollectLevy => {
                        p.credits = p
                            .credits
                            .checked_add(d.economy.dividends)
                            .ok_or(Failure::CreditOverflow)?;
                        d.economy.dividends = 0;
                    }
                    InvestStation(amount) => {
                        require((1..=100_000_000).contains(amount), "invalid investment")?;
                        pay(p, *amount)?;
                        d.treasury += *amount;
                        d.economy.investment += *amount;
                    }
                    _ => unreachable!(),
                }
                x.civic_changed = true;
                if matches!(cmd, InvestStation(_)) {
                    g.activate(&key, self.now);
                }
                g.touched.insert(key);
            }
            EstablishStation => {
                let key = station(pilot);
                let g = self.industry.frontier.as_mut().unwrap();
                require(
                    !pilot.docked
                        && pilot.place == Place::Port
                        && s >= r.core
                        && !g.exchanges.contains_key(&key),
                    "requires an empty wild gate",
                )?;
                // Stage both withdrawals so a missing input or failed payment
                // leaves the entire shipment aboard.
                let founder = &mut self.pilots[id].record;
                let mut freight = founder
                    .profile
                    .as_ref()
                    .ok_or(Failure::InsufficientCargo)?
                    .freight
                    .clone();
                take(&mut freight, "plate", 8)?;
                take(&mut freight, "circuit", 4)?;
                pay(founder, 2000)?;
                founder.profile_mut().freight = freight;
                let x = Exchange {
                    district: Some(civic::District::new(Some(id), 0)),
                    civic_changed: true,
                    book_changed: true,
                    ..Default::default()
                };
                g.exchanges.insert(key.clone(), x);
                g.touched.insert(key);
            }
            WaitForIndustry => require(
                pilot.docked && matches!(pilot.place, Place::Port | Place::Shipyard),
                "dock at a station or shipyard",
            )?,
            SelectDeposit(index) => {
                require(
                    *index <= 2
                        && !pilot.docked
                        && pilot.place == Place::Field
                        && (*index == 0 || self.surveyed(pilot.org, s)),
                    "survey the system and fly to its field first",
                )?;
                self.pilots[id].record.profile_mut().vein = *index;
            }
            Survey => {
                require(
                    !pilot.docked && pilot.scanner(),
                    "survey requires an undocked scanner",
                )?;
                self.industry
                    .frontier
                    .get_or_insert_with(Default::default)
                    .surveys
                    .entry(pilot.org)
                    .or_default()
                    .insert(s);
            }
            Jump(_) | Traverse => {
                let destination = match cmd {
                    Jump(to) if r.lanes(s).contains(to) => *to,
                    Traverse if self.surveyed(pilot.org, s) => {
                        r.wormhole(s).ok_or(Failure::InvalidLocation)?
                    }
                    _ => return Err(Failure::InvalidLocation),
                };
                let to = &destination;
                require(
                    !pilot.docked && pilot.place == Place::Port,
                    "no lane or not at gate",
                )?;
                let pilot_ship = pilot.ship.clone();
                let cost = self.catalog.ships[&pilot.ship].travel().jump_fuel;
                let p = &mut self.pilots[id].record;
                p.fuel -= p.propulsion_cost(cost)?;
                p.profile_mut().system = *to;

                p.wear_by_use();
                p.profile_mut().vein = 0;
                p.work(
                    self.now,
                    "navigation",
                    "jump_drive",
                    35,
                    u64::from(self.catalog.ships[&pilot_ship].travel().flight_ms) * 3,
                );
                let g = self.industry.frontier.get_or_insert_with(Default::default);
                if *to < r.core {
                    let key = format!("{to}/Port");
                    if let std::collections::btree_map::Entry::Vacant(entry) =
                        g.exchanges.entry(key.clone())
                    {
                        let mut x = Exchange::seed(r, *to);
                        x.book_changed = true;
                        entry.insert(x);
                        g.touched.insert(key);
                    }
                }
            }
            Recruit(ship) => {
                require(
                    pilot.docked
                        && pilot.place == Place::Port
                        && self.catalog.ships.contains_key(ship)
                        && !matches!(ship.as_str(), "atlas" | "excavator"),
                    "invalid recruitment",
                )?;
                let org = pilot.org;
                self.check_recruitment(org)?;
                let mut new = Pilot::new(0);
                new.record.org = org;
                new.record.enrollment = Enrollment::Hired(self.now);
                new.record.place = pilot.place;
                new.record.ship = ship.clone();
                new.record.fuel = self.catalog.ships[ship].fuel_capacity;
                new.record.profile_mut().system = s;
                pay(&mut self.pilots[id].record, 2000)?;
                self.pilots.push(new);
            }
            Repair | RepairHull | RepairWear => {
                require(
                    pilot.docked && pilot.place == Place::Shipyard,
                    "dock at a shipyard",
                )?;
                self.service(id, !matches!(cmd, RepairWear), !matches!(cmd, RepairHull))?;
            }
            Target(t) => self.set_target(id, *t)?,
            Maneuver(order) => self.maneuver(id, *order)?,
            Salvage => {
                require(
                    !pilot.docked && pilot.place == Place::Field,
                    "visit the field",
                )?;
                let g = self.industry.frontier.get_or_insert_with(Default::default);
                let remaining = g
                    .wrecks
                    .get_mut(&s)
                    .filter(|n| **n > 0)
                    .ok_or(Failure::Frontier("no wreck".into()))?;
                if self.pilots[id].volume(&self.catalog) + u64::from(r.goods["plate"])
                    > u64::from(self.catalog.ships[&pilot.ship].cargo_volume)
                {
                    return Err(Failure::HoldFull);
                }
                *remaining -= 1;
                *self.pilots[id]
                    .record
                    .profile_mut()
                    .freight
                    .entry("plate".into())
                    .or_default() += 1;
            }
            _ => {
                let key = station(pilot);
                let known = self
                    .galaxy()
                    .and_then(|g| g.exchanges.get(&key))
                    .is_some_and(|x| x.accounts.contains_key(&id));
                if let Err(err) = self.commerce(id, cmd) {
                    if !known
                        && let Some(x) = self
                            .industry
                            .frontier
                            .as_mut()
                            .unwrap()
                            .exchanges
                            .get_mut(&key)
                    {
                        x.accounts.remove(&id);
                    }
                    return Err(err);
                }
                let g = self.industry.frontier.as_mut().unwrap();
                let x = g.exchanges.get_mut(&key).unwrap();
                x.changed_accounts.insert(id);

                g.wake_lines(&key, self.catalog.frontier.as_ref().unwrap(), self.now);
                g.touched.insert(key);
            }
        }
        Ok(())
    }
}
impl PilotRecord {
    fn firepower(&self, now: u64) -> u32 {
        let base = 25
            + 25 * u32::from(self.fitting() == "laser")
            + self.proficiency("combat", "gunnery", now) / 5;
        base * (100
            - self
                .profile
                .as_ref()
                .map_or(0, |p| p.wear.saturating_sub(25) / 3))
            / 100
    }
}

// Keep mutations in execution order, including multiple changes to one maker.
// A one-element row removes an order. Public rows never contain owner IDs.
#[derive(Default)]
struct BookChanges {
    rows: Vec<Value>,
    trades: usize,
}
impl BookChanges {
    fn encode(self, x: &Exchange) -> Value {
        let trades = x
            .history
            .iter()
            .skip(x.history.len().saturating_sub(self.trades))
            .map(|t| (t.at, &t.item, t.price, t.units))
            .collect::<Vec<_>>();
        json!({"changes":self.rows,"trades":trades})
    }
}

// Collapse a commit to one public projection per station and one settlement
// per affected pilot. A failed transaction drops the pending notifications.
#[derive(Default)]
pub(crate) struct FeedChanges {
    depots: std::collections::BTreeSet<u32>,
    books: BTreeMap<String, Option<BookChanges>>,
    accounts: std::collections::BTreeSet<(String, usize)>,
}
impl FeedChanges {
    pub fn restore(&mut self, g: &Galaxy) {
        self.depots.extend(g.depots.keys());
        for (key, x) in &g.exchanges {
            self.books.insert(key.clone(), None);
            self.accounts
                .extend(x.accounts.keys().map(|id| (key.clone(), *id)));
        }
    }
    pub fn observe(&mut self, patch: &Value) {
        if let Some(s) = patch["depot"][0].as_u64() {
            self.depots.insert(s as u32);
        }
        if let Some(books) = patch["exchanges"].as_object() {
            for (key, delta) in books {
                // Once a baseline is needed, the final snapshot covers the
                // rest of this transaction too.
                if delta.get("orders").is_some() {
                    self.books.insert(key.clone(), None);
                } else if (delta.get("updates").is_some() || delta.get("executions").is_some())
                    && let Some(change) = self
                        .books
                        .entry(key.clone())
                        .or_insert_with(|| Some(BookChanges::default()))
                {
                    for update in delta["updates"].as_array().into_iter().flatten() {
                        let id = &update[0];
                        let o = &update[1];
                        change.rows.push(if o.is_null() {
                            json!([id])
                        } else {
                            json!([
                                id,
                                o["item"],
                                o["buy"],
                                o["price"],
                                o["units"],
                                o["owner"].is_null()
                            ])
                        });
                    }
                    change.trades += delta["executions"].as_array().map_or(0, Vec::len);
                }
                if let Some(accounts) = delta["accounts"].as_object() {
                    self.accounts.extend(
                        accounts
                            .keys()
                            .map(|id| (key.clone(), id.parse().expect("numeric pilot key"))),
                    );
                }
            }
        }
    }
    pub fn updates(self, w: &World) -> Vec<crate::store::ExchangeUpdate> {
        let mut out = Vec::with_capacity(self.books.len() + self.accounts.len());
        let Some(g) = w.galaxy() else { return out };
        for s in self.depots {
            g.depots[&s].updates(w, s, &mut out);
        }
        let mut send = |org, key, value, delta| out.push((org, key, value, delta));
        for (key, changes) in self.books {
            let x = &g.exchanges[&key];
            let orders=x.orders.iter().map(|o|json!({"id":o.id,"item":o.item,"buy":o.buy,"price":o.price,"units":o.units,"npc":o.owner.is_none()})).collect::<Vec<_>>();
            let view = json!({"orders":orders,"history":x.history});
            send(
                None,
                format!("book/{key}"),
                view,
                changes.map(|c| c.encode(x)),
            );
        }
        for (key, id) in self.accounts {
            let x = &g.exchanges[&key];
            let mut account = json!(x.accounts[&id]);
            if let Some(line) = x.lines.get(&id) {
                account["line"] = json!(line);
            }
            account["orders"] = json!(
                x.orders
                    .iter()
                    .filter(|o| o.owner == Some(id))
                    .map(|o| o.id)
                    .collect::<Vec<_>>()
            );
            send(
                Some(w.pilots[id].record.org),
                format!("account/{key}/{id}"),
                account,
                None,
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Command::*;
    use super::*;
    use crate::store::{Batch, Store, Submission};

    fn start() -> World {
        let mut w = World::new(vec![Pilot::new(0), Pilot::new(0)]);
        for p in &mut w.pilots {
            p.record.credits = 50000;
        }
        w
    }
    fn order(buy: bool, item: &str, units: u32, price: u32) -> Command {
        Limit {
            buy,
            item: item.into(),
            units,
            price: price * 100,
        }
    }
    fn book(w: &World) -> &Exchange {
        &w.galaxy().unwrap().exchanges["0/Port"]
    }
    #[test]
    fn station_history_round_trips_and_rejects_invalid_times() -> anyhow::Result<()> {
        let mut x = book(&start()).clone();
        x.accounts.entry(99).or_default().credits = 12345;
        for i in 0..Exchange::HISTORY_LIMIT {
            x.history.push_back(Trade {
                at: (1 << 45) + (i as u64 / 2) * 7000,
                item: "ore".into(),
                price: 900,
                units: i as u32 + 1,
            });
        }
        let expected = json!(&x);
        let bytes = x.storage_packet()?;
        assert_eq!(json!(&x), expected);
        assert_eq!(json!(Exchange::from_storage_packet(&bytes)?), expected);
        assert!(Exchange::from_storage_packet(&bytes[..bytes.len() - 1]).is_err());
        x.history[1].at = 0;
        let invalid = json!(&x);
        assert!(x.storage_packet().is_err());
        assert_eq!(json!(&x), invalid);
        for rows in [
            vec![(u64::MAX, "ore", 1, 1), (1, "ice", 1, 1)],
            vec![(0, "ore", 1, 1); Exchange::HISTORY_LIMIT + 1],
        ] {
            let packet = crate::wire::encode_typed(&(Exchange::default(), rows))?;
            assert!(Exchange::from_storage_packet(&packet).is_err());
        }
        Ok(())
    }
    fn cmd(c: Command) -> Action {
        Action::Frontier(Box::new(c))
    }
    #[test]
    fn freight_remains_local_across_jumps() {
        let mut w = start();
        w.pilots[0].record.cargo.insert("ore".into(), 10);
        let unload = Unload {
            item: "ore".into(),
            units: 5,
        };
        w.frontier_action(0, &unload).unwrap();
        w.pilots[0].record.docked = false;
        let dest = w.catalog.frontier.as_ref().unwrap().lanes(0)[0];
        w.frontier_action(0, &Jump(dest)).unwrap();
        w.pilots[0].record.docked = true;
        assert!(
            w.frontier_action(
                0,
                &Load {
                    item: "ore".into(),
                    units: 5
                }
            )
            .is_err()
        );
        w.frontier_action(0, &unload).unwrap();
        assert_eq!(book(&w).accounts[&0].goods["ore"], 5);
        let local = &w.galaxy().unwrap().exchanges[&format!("{dest}/Port")];
        assert_eq!(local.accounts[&0].goods["ore"], 5);
        assert_ne!(
            w.storage_key(0, inventory::Storage::Org),
            w.storage_key(1, inventory::Storage::Org)
        );
    }
    #[test]
    fn scanner_respects_geography_and_local_quota() {
        let mut w = start();
        let r = w.catalog.frontier.as_ref().unwrap();
        let s = (1..r.systems).find(|i| r.resource(*i) == "ice").unwrap();
        let delay = r.recovery_ms;
        let p = &mut w.pilots[0].record;
        p.profile_mut().system = s;
        p.docked = false;
        p.place = Place::Field;
        let action = Action::GatherTarget("ice".into());
        let mut moved = Stock::new();
        assert!(w.gather(0, &action, &mut moved).is_err());
        w.pilots[0].record.profile_mut().fitted = Some("scanner".into());
        assert!(
            !w.gather(0, &Action::GatherTarget("prism".into()), &mut moved)
                .unwrap()
        );
        assert!(moved.is_empty());
        w.extract(s, "ice", w.mineral_stock(s, "ice") - 1);
        assert!(!w.gather(0, &action, &mut moved).unwrap());
        assert_eq!(moved["ice"], 1);
        assert_eq!(w.mineral_stock(s, "ice"), 0);
        let stock = w.field["ice"];
        w.now += delay;
        assert_eq!(w.mineral_stock(s, "ice"), 0);
        assert_eq!(w.field["ice"], stock);
    }
    #[test]
    fn independent_slots_and_kit_supply() {
        let mut w = start();
        let x = w
            .industry
            .frontier
            .as_mut()
            .unwrap()
            .exchanges
            .get_mut("0/Port")
            .unwrap();
        let a = x.accounts.entry(0).or_default();
        a.goods.insert("ore".into(), 15);
        a.goods.insert("circuit".into(), 1);
        for _ in 0..3 {
            w.frontier_action(0, &Build("refine".into())).unwrap();
        }
        let duration = w.industry_wait(0);
        assert!(duration > 4000 && duration <= 8000);
        for _ in 0..3 {
            w.complete_job();
        }
        assert_eq!(w.now, duration);
        w.frontier_action(0, &Build("kit".into())).unwrap();
        w.complete_job();
        w.audit_goods().unwrap();
        w.frontier_action(
            0,
            &Load {
                item: "maintenance_kit".into(),
                units: 1,
            },
        )
        .unwrap();
        w.audit_goods().unwrap();
        assert_eq!(w.pilots[0].quantity("maintenance_kit"), 1);
    }
    #[test]
    fn crossing_orders_use_best_price_then_arrival_order() {
        let mut w = World::new((0..4).map(|_| Pilot::new(0)).collect());
        w.pilots[3].record.credits = 4000;
        for (seller, price) in [9, 8, 8].into_iter().enumerate() {
            w.pilots[seller].record.cargo.insert("ore".into(), 3);
            w.frontier_action(
                seller,
                &Unload {
                    item: "ore".into(),
                    units: 3,
                },
            )
            .unwrap();
            w.frontier_action(seller, &order(false, "ore", 3, price))
                .unwrap();
        }
        w.frontier_action(3, &order(true, "ore", 4, 10)).unwrap();
        let accounts = &book(&w).accounts;
        assert_eq!(accounts[&0].credits, 0);
        assert_eq!(accounts[&1].credits, 2400);
        assert_eq!(accounts[&2].credits, 800);
        assert_eq!(accounts[&3].credits, 800);
        assert_eq!(accounts[&3].goods["ore"], 4);
    }
    #[test]
    fn maker_price_partial_cancel_and_collect() {
        let mut w = start();
        w.pilots[0].record.cargo.insert("ore".into(), 10);
        w.frontier_action(
            0,
            &Unload {
                item: "ore".into(),
                units: 10,
            },
        )
        .unwrap();
        w.frontier_action(0, &order(false, "ore", 10, 8)).unwrap();
        let oid = book(&w).orders.last().unwrap().id;
        assert!(w.frontier_action(1, &Cancel(oid)).is_err());
        w.frontier_action(1, &order(true, "ore", 4, 10)).unwrap();
        assert_eq!(book(&w).history[0].price, 800);
        assert_eq!(book(&w).accounts[&1].goods["ore"], 4);
        assert_eq!(book(&w).accounts[&1].credits, 800);
        w.frontier_action(0, &Cancel(oid)).unwrap();
        assert_eq!(book(&w).accounts[&0].goods["ore"], 6);
        for i in 0..2 {
            w.frontier_action(i, &Collect).unwrap();
        }
        assert_eq!(w.pilots[0].credits(), 53200);
        assert_eq!(w.pilots[1].credits(), 46800);
        assert!(w.frontier_action(0, &Cancel(oid)).is_err());
        w.frontier_action(1, &order(true, "ore", 3, 9)).unwrap();
        let bid = book(&w).orders.last().unwrap().id;
        w.frontier_action(1, &Cancel(bid)).unwrap();
        w.frontier_action(1, &Collect).unwrap();
        assert_eq!(w.pilots[1].credits(), 46800);
    }
    #[test]
    fn daily_recruitment_is_per_org_and_never_banks_unused_days() {
        let mut w = start();
        w.pilots[1].record.org = 1;
        w.pilots[0].record.credits = 250000;
        let recruit = Recruit("longhaul".into());
        let day = 86_400_000;
        w.now = 3 * day + 123;
        let start = w.now;
        w.submit(0, &[cmd(recruit.clone())]).unwrap();
        w.step().unwrap().outcome.unwrap();
        for _ in 0..3 {
            w.frontier_action(0, &recruit).unwrap();
        }
        w.now = start + day - 1;
        let credits = w.pilots[0].credits();
        assert!(w.frontier_action(0, &recruit).is_err());
        assert_eq!(w.pilots[0].credits(), credits);
        w.now += 1;
        w.frontier_action(0, &recruit).unwrap();
        w.pilots[2].record.credits = 2000;
        assert!(w.frontier_action(2, &recruit).is_err());
        w.now += 5 * day;
        assert!(w.frontier_action(3, &recruit).is_err());
        w.frontier_action(2, &recruit).unwrap();
        assert!(w.frontier_action(0, &recruit).is_err());
        for _ in 0..4 {
            w.frontier_action(1, &recruit).unwrap();
        }
        for _ in 7..100 {
            w.now += day;
            w.frontier_action(0, &recruit).unwrap();
        }
        w.now += day;
        assert!(w.frontier_action(0, &recruit).is_err());
        assert_eq!(w.pilots.len(), 105);
    }

    #[test]
    fn purchased_hull() {
        let mut w = start();
        w.frontier_action(0, &order(true, "atlas_hull", 1, 120))
            .unwrap();
        w.pilots[0].record.place = Place::Shipyard;
        w.frontier_action(0, &Commission).unwrap();
        w.pilots[0].record.place = Place::Port;
        assert_eq!(w.pilots[0].record.ship, "atlas");
        w.frontier_action(0, &Insure).unwrap();
        assert!(w.submit(1, &[Action::Swap("atlas".into())]).is_err());
        let before = w.pilots[0].credits();
        let p = &mut w.pilots[0].record;
        p.place = Place::Field;
        p.docked = false;
        let profile = p.profile_mut();
        profile.system = 100;
        profile.damage = 90;
        profile.wear = 40;
        assert!(w.hit(0, 100));
        let p = &w.pilots[0].record;
        let profile = p.profile.as_ref().unwrap();
        assert_eq!((p.ship.as_str(), p.credits, p.fuel), ("atlas", before, 0));
        assert_eq!(
            (profile.damage, profile.wear, profile.insured),
            (90, 40, false)
        );
        assert!(w.galaxy().unwrap().wrecks.is_empty());
        w.pilots[0].record.profile_mut().system = 100;
        w.pilots[0].record.place = Place::Field;
        w.pilots[0].record.docked = false;
        assert!(w.hit(0, 200));
        assert_eq!(w.pilots[0].credits(), before);
        assert_eq!(w.pilots[0].record.ship, w.catalog.starter);
        assert_eq!(w.galaxy().unwrap().wrecks[&100], 1);
    }
    #[test]
    fn dumping_fuel_and_provoking_police_cannot_restock_a_pilot() {
        use Action::{Dock, Fly, Undock};
        let mut w = World::new(vec![Pilot::new(0); 2]);
        let unload = Unload {
            item: "fuel".into(),
            units: 1200,
        };
        w.frontier_action(0, &unload).unwrap();
        w.pilots[1].record.docked = false;
        for death in 1..=3 {
            w.submit(0, &[Undock, cmd(Target(Some(Aim::Pilot(1))))])
                .unwrap();
            while let Some(r) = w.step() {
                r.outcome.unwrap();
            }
            let p = &w.pilots[0].record;
            assert_eq!(
                (p.fuel, p.credits, p.profile.as_ref().unwrap().clones),
                (0, 0, death)
            );
            assert_eq!(w.frontier_action(0, &unload), Err(Failure::NoFuel));
            assert_eq!(book(&w).accounts[&0].goods["fuel"], 1200);
            assert!(w.galaxy().unwrap().wrecks.is_empty());
        }
        w.submit(0, &[Undock, Fly(Place::FuelDepot), Dock]).unwrap();
        while let Some(r) = w.step() {
            r.outcome.unwrap();
        }
        assert_eq!(
            w.frontier_action(
                0,
                &SupplyFuel {
                    units: 1,
                    min_price: 1
                }
            ),
            Err(Failure::NoFuel)
        );
        assert_eq!(w.pilots[0].credits(), 0);
    }

    #[test]
    fn clone_can_reach_depot_without_tradeable_fuel() {
        let mut w = start();
        assert!(w.hit(0, 200));
        w.submit(
            0,
            &[
                Action::Undock,
                Action::Fly(Place::FuelDepot),
                Action::Dock,
                Action::Refuel,
            ],
        )
        .unwrap();
        while let Some(r) = w.step() {
            r.outcome.unwrap();
        }
        assert_eq!(w.pilots[0].record.fuel, 1200);
        assert_eq!(w.pilots[0].credits(), 48800);
    }

    #[test]
    fn police_void_insurance_without_a_payout_or_scrap() {
        let mut w = start();
        w.pilots[0].record.ship = "atlas".into();
        w.frontier_action(0, &Insure).unwrap();
        let before = w.pilots[0].credits();
        for p in &mut w.pilots {
            p.record.docked = false;
            p.record.place = Place::Field;
        }
        w.frontier_action(0, &Target(Some(Aim::Pilot(1)))).unwrap();
        w.step().unwrap().outcome.unwrap();
        let p = &w.pilots[0].record;
        assert_eq!(p.ship, w.catalog.starter);
        assert_eq!(p.credits, before);
        assert!(!p.profile.as_ref().unwrap().insured);
        assert!(w.galaxy().unwrap().wrecks.is_empty());
    }

    #[test]
    fn fatal_pirate_exchange_has_no_bounty_or_free_scrap() {
        let mut w = start();
        let p = &mut w.pilots[0].record;
        p.docked = false;
        p.place = Place::Field;
        p.profile_mut().system = 100;
        p.profile_mut().damage = 90;
        let before = p.credits;
        w.frontier_action(0, &Target(Some(Aim::Pirates))).unwrap();
        w.step().unwrap().outcome.unwrap();
        assert_eq!(w.pilots[0].credits(), before);
        assert_eq!(w.pilots[0].record.profile.as_ref().unwrap().clones, 1);
        assert!(w.galaxy().unwrap().wrecks.is_empty());
    }

    #[test]
    fn lanes_security_wreck_and_clone() {
        let mut w = start();
        w.frontier_action(0, &order(true, "laser", 1, 35)).unwrap();
        w.frontier_action(0, &Fit("laser".into())).unwrap();
        for p in &mut w.pilots {
            p.record.docked = false;
        }
        assert!(w.frontier_action(0, &Jump(2000)).is_err());
        assert_eq!(w.pilots[0].record.fuel, 1200);
        w.frontier_action(1, &Target(Some(Aim::Pilot(0)))).unwrap();
        w.step().unwrap();
        assert_eq!(w.pilots[1].record.profile.as_ref().unwrap().clones, 1);
        assert!(w.galaxy().unwrap().wrecks.is_empty());
        assert_eq!(w.pilots[1].record.fuel, 0);
        w.pilots[1].record.fuel = 1200;
        w.pilots[1].record.docked = false;
        let rules = w.catalog.frontier.as_ref().unwrap();
        let (gate, wild) = (0..rules.core)
            .find_map(|gate| {
                rules
                    .lanes(gate)
                    .iter()
                    .find(|&&to| to >= rules.core)
                    .map(|&to| (gate, to))
            })
            .unwrap();
        for i in 0..2 {
            w.pilots[i].record.profile_mut().system = gate;
            w.frontier_action(i, &Jump(wild)).unwrap();
            w.pilots[i].record.place = Place::Field;
        }
        w.submit(1, &[Action::Gather]).unwrap();
        w.frontier_action(0, &Target(Some(Aim::Pilot(1)))).unwrap();
        w.step().unwrap();
        w.step().unwrap();
        assert_eq!(w.pilots[1].record.system(), 0);
        assert!(w.pilots[1].paused());
        assert_eq!(w.next_due_ms(), None);
        assert!(w.frontier_action(0, &Salvage).is_err());
        w.pilots[0].record.profile_mut().system = 100;
        w.frontier_action(0, &Target(Some(Aim::Pirates))).unwrap();
        for _ in 0..2 {
            w.step().unwrap().outcome.unwrap();
        }
        assert!(w.frontier_action(0, &Target(Some(Aim::Pirates))).is_err());
        w.frontier_action(0, &Salvage).unwrap();
        assert!(w.frontier_action(0, &Salvage).is_err());
    }
    #[test]
    fn queued_build_recruit_recovery_and_recycling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("save");
        let mut store = Store::open(&path).unwrap();
        let batch = || Batch {
            request_id: "one".into(),
            pilot: 0,
            actions: vec![
                Action::Undock,
                Action::Fly(Place::Field),
                Action::Gather,
                Action::Fly(Place::Port),
                Action::Dock,
                cmd(Unload {
                    item: "ore".into(),
                    units: 10,
                }),
                cmd(order(false, "ore", 10, 1)),
                cmd(Collect),
                cmd(Recruit("kestrel".into())),
            ],
        };
        let accepted = store.submit(0, batch()).unwrap();
        assert!(matches!(accepted, Submission::Accepted(_)));
        store.advance(34000).unwrap();
        assert_eq!(store.state()["pilots"].as_array().unwrap().len(), 3);
        let b = Batch {
            request_id: "second".into(),
            pilot: 1,
            actions: vec![
                Action::Undock,
                Action::Fly(Place::Field),
                Action::Gather,
                Action::Fly(Place::Port),
                Action::Dock,
                cmd(Unload {
                    item: "ore".into(),
                    units: 10,
                }),
                cmd(order(false, "ore", 5, 1)),
                cmd(Collect),
                cmd(Build("refine".into())),
            ],
        };
        store.submit(34000, b).unwrap();
        store.advance(67000).unwrap();
        let before = store.state();
        drop(store);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.state(), before);
        assert_eq!(store.submit(67000, batch()).unwrap(), accepted);
        // Demand-driven public production waits for actual consumption.
        assert_eq!(before["ore_balance"]["consumed"], 0);
        assert_eq!(before["ore_balance"]["circulating"], 20);
        store.advance(71000).unwrap();
        assert_eq!(store.state()["ore_balance"]["consumed"], 5);
        assert_eq!(store.state()["ore_balance"]["circulating"], 15);
        store.advance(200000).unwrap();
        let after = store.state();
        assert_eq!(after["ore_balance"]["consumed"], 5);
        assert_eq!(after["ore_balance"]["circulating"], 15);
        assert_eq!(after["ore_balance"]["gathered"], 20);
        assert_eq!(
            after["frontier"]["exchanges"]["0/Port"]["accounts"]["1"]["goods"]["plate"],
            2
        );
        assert_eq!(after["field_ore"], 980);
        assert_eq!(after["frontier"]["recovery"]["paid"]["ore"], 5);
        assert_eq!(after["frontier"]["recovery"]["bonus"]["ore"], 0);
        assert_eq!(after["next_due_ms"], Value::Null);
        drop(store);
        assert_eq!(Store::open(path).unwrap().state(), after);
    }
}
