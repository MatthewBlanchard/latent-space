//! Deterministic simulation. All deadlines are simulation milliseconds.
#[cfg(feature = "scheduler-bench")]
pub mod scheduler;
#[cfg(feature = "scheduler-bench")]
use scheduler::Deadlines;
#[cfg(not(feature = "scheduler-bench"))]
type Deadlines = std::collections::BTreeSet<Reverse<(u64, u64, usize)>>;
pub mod catalog;
pub mod frontier;
mod gather;
pub mod inventory;
pub mod market;
pub mod station;
pub mod store;
pub mod wire;
use catalog::{Catalog, Ship};
use inventory::{Stock, StorageMove, Transfer};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};
use std::{cmp::Reverse, collections::VecDeque};

#[derive(
    schemars::JsonSchema, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord,
)]
pub enum Place {
    Port,
    Field,
    Outpost,
    FuelDepot,
    Shipyard,
    Orbit(u16),
}
#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Frontier(Box<frontier::Command>),
    Undock,
    Jettison,
    Scoop {
        source: frontier::Source,
        item: String,
        units: u32,
    },
    Fly(Place),
    Mine,
    Dock,
    Refuel,
    Sell,
    Gather,
    GatherTarget(String),
    Trade(String),
    Buy {
        item: String,
        max_lot_credits: u64,
    },
    SellAt {
        item: String,
        min_lot_credits: u64,
    },
    Swap(String),
    Deposit(StorageMove),
    Withdraw(StorageMove),
    Transfer(Transfer),
    #[serde(untagged)]
    Cycle(SingleCycle),
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SingleCycle {
    #[serde(rename = "Gather")]
    pub item: Cow<'static, str>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct OreBalance {
    pub gathered: u64,
    pub consumed: u64,
    pub stored_at_depot: u32,
    pub circulating: u64,
}

pub const STARTER_TRIP: [Action; 6] = [
    Action::Undock,
    Action::Fly(Place::Field),
    Action::Gather,
    Action::Fly(Place::Port),
    Action::Dock,
    Action::Sell,
];

// Original single-cycle fixture for replay and compatibility tests.
pub const TRIP: [Action; 7] = [
    Action::Undock,
    Action::Fly(Place::Field),
    Action::Cycle(SingleCycle {
        item: Cow::Borrowed("ore"),
    }),
    Action::Cycle(SingleCycle {
        item: Cow::Borrowed("ore"),
    }),
    Action::Fly(Place::Port),
    Action::Dock,
    Action::Sell,
];

#[derive(schemars::JsonSchema, Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
pub enum Failure {
    Frontier(String),
    InvalidLocation,
    NoTargetingModule {
        item: String,
    },
    NoFuel,
    #[serde(rename = "Emergency propulsion needs an empty hold")]
    EmergencyHoldNotEmpty,
    InsufficientCredits {
        required: u64,
        available: u64,
    },
    HoldFull,
    FieldEmpty,
    MissingModule {
        required: String,
    },
    FuelCapacityExceeded,
    CreditOverflow,
    PriceChanged {
        lot_credits: u64,
    },
    InsufficientCargo,
    InvalidRecipient,
    InsufficientStock {
        item: String,
        available: u32,
    },
    StockOverflow,
    DemandChanged {
        remaining: u32,
    },
}
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct FuelPurchase {
    pub units: u32,
    pub credits: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Receipt {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub motion: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encounter: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<market::Fill>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refuel: Option<FuelPurchase>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weapon: Option<frontier::WeaponEvent>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continuing: bool,
    pub at_ms: u64,
    pub pilot: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub moved: Stock,
    pub outcome: Result<(), Failure>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Pilot {
    #[serde(flatten)]
    record: PilotRecord,
    #[serde(default)]
    queue: VecDeque<Action>,
    #[serde(skip)]
    deadline: Option<(u64, u64)>,
}

// A starter begins the account clock on its first order. A recruit records
// the successful settlement time, even if it never receives an order.
#[derive(PartialEq, Eq, Serialize, Deserialize, Debug, Clone, Copy, Default)]
enum Enrollment {
    #[default]
    Idle,
    Started(u64),
    Hired(u64),
}

// Durable pilot state and result messages never serialize the pending FIFO.
#[derive(PartialEq, Eq, Serialize, Deserialize, Debug, Clone)]
struct PilotRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<Box<frontier::Profile>>,
    #[serde(default)]
    org: usize,
    #[serde(default)]
    enrollment: Enrollment,
    place: Place,
    docked: bool,
    fuel: u32,
    ship: String,
    cargo: BTreeMap<String, u32>,
    credits: u64,
    mining_bonus_percent: u16,
    paused: bool,
    #[serde(default)]
    revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_gather: Option<String>,
    #[serde(default)]
    pause_after: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<Failure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cancelled: Vec<std::ops::Range<u64>>,
    #[serde(default)]
    queue_cursor: u64,
    #[serde(default)]
    queue_end: u64,
}
impl PilotRecord {
    // Scheduling and execution use the same check. Installed fittings (including
    // tanker capacity) are equipment, while portable tanks are cargo.
    fn propulsion_cost(&self, normal: u32) -> Result<u32, Failure> {
        if self.fuel >= normal {
            Ok(normal)
        } else if self.cargo.values().any(|&n| n > 0)
            || self
                .profile
                .as_ref()
                .is_some_and(|p| p.freight.values().any(|&n| n > 0))
        {
            Err(Failure::EmergencyHoldNotEmpty)
        } else {
            Ok(0)
        }
    }

    fn flight(&self, c: &Catalog, to: Place) -> (u64, u32) {
        let travel = c.ships[&self.ship].travel();
        let ms = u64::from(travel.flight_ms);
        if c.frontier
            .as_ref()
            .is_some_and(|r| r.near(self.system(), self.place, to))
        {
            (ms.div_ceil(4), travel.fuel_cost.div_ceil(2))
        } else {
            (ms, travel.fuel_cost)
        }
    }

    fn travel_duration(&self, ms: u64, cost: u32) -> u64 {
        match self.propulsion_cost(cost) {
            Ok(0) => ms * 10,
            Ok(_) => ms,
            Err(_) => 250, // Report the blocked order without waiting for transit.
        }
    }
}

impl Pilot {
    pub fn new(mining_bonus_percent: u16) -> Self {
        Self {
            record: PilotRecord {
                profile: None,
                org: 0,
                enrollment: Enrollment::Idle,
                queue_cursor: 0,
                queue_end: 0,
                place: Place::Port,
                docked: true,
                fuel: 0,
                ship: String::new(),
                cargo: BTreeMap::new(),
                credits: 0,
                mining_bonus_percent,
                paused: false,
                revision: 0,
                last_gather: None,
                pause_after: false,
                failure: None,
                cancelled: vec![],
            },
            queue: VecDeque::new(),
            deadline: None,
        }
    }
    pub fn ore(&self) -> u32 {
        self.quantity("ore")
    }
    pub fn quantity(&self, id: &str) -> u32 {
        self.record.cargo.get(id).copied().unwrap_or(0)
    }
    fn volume(&self, c: &Catalog) -> u64 {
        u64::from(self.record.tank_space(&c.ships[&self.record.ship]))
            + self
                .record
                .cargo
                .iter()
                .map(|(id, n)| u64::from(*n) * u64::from(c.items[id].volume))
                .sum::<u64>()
            + self.record.profile.as_ref().map_or(0, |p| {
                p.freight
                    .iter()
                    .map(|(k, n)| u64::from(*n) * u64::from(c.frontier.as_ref().unwrap().goods[k]))
                    .sum()
            })
    }
    pub fn credits(&self) -> u64 {
        self.record.credits
    }
    pub fn pending(&self) -> usize {
        self.queue.len()
    }
    pub fn paused(&self) -> bool {
        self.record.paused
    }
    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        // Ranges are kept in descending order. Jump over a cleared tail
        // even when a later submission follows a very long cancelled range.
        let mut holes = self.record.cancelled.iter().rev().peekable();
        let mut next = self.record.queue_cursor;
        std::iter::from_fn(move || {
            while holes.peek().is_some_and(|r| r.start == next) {
                next = holes.next().unwrap().end;
            }
            if next >= self.record.queue_end {
                return None;
            }
            let id = next;
            next += 1;
            Some(id)
        })
    }
    fn pop_head(&mut self) {
        self.record.last_gather = None;
        self.queue.pop_front();
        self.record.queue_cursor += 1;
        while self
            .record
            .cancelled
            .last()
            .is_some_and(|r| r.start == self.record.queue_cursor)
        {
            self.record.queue_cursor = self.record.cancelled.pop().unwrap().end;
        }
    }
    fn duration(&self, action: &Action, catalog: &Catalog, now: u64) -> u64 {
        let ship = &catalog.ships[&self.record.ship];
        match action {
            Action::Mine | Action::Cycle(_) | Action::Gather | Action::GatherTarget(_) => {
                let rate = 100 + u64::from(self.record.mining_bonus_percent);
                ((u64::from(ship.gather_ms) * 100 + rate / 2) / rate).max(1)
            }
            Action::Frontier(cmd) => match cmd.as_ref() {
                frontier::Command::Jump(_) | frontier::Command::Traverse => {
                    let travel = ship.travel();
                    let ms = (u64::from(travel.flight_ms) * 300).div_ceil(
                        100 + u64::from(self.record.proficiency("navigation", "jump_drive", now)),
                    );
                    self.record.travel_duration(ms, travel.jump_fuel)
                }
                _ => 250,
            },
            Action::Fly(to) => {
                let (ms, cost) = self.record.flight(catalog, *to);
                self.record.travel_duration(ms, cost)
            }
            Action::Dock | Action::Undock => 1000,
            Action::Swap(_) => 1000,
            Action::Refuel
            | Action::Jettison
            | Action::Scoop { .. }
            | Action::Sell
            | Action::Buy { .. }
            | Action::SellAt { .. }
            | Action::Trade(_)
            | Action::Deposit(_)
            | Action::Withdraw(_)
            | Action::Transfer(_) => 250,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct World {
    #[serde(default)]
    industry: station::Industry,
    now: u64,
    sequence: u64,
    // The sequence breaks equal-deadline ties by scheduling order.
    due: Deadlines,
    #[serde(skip)]
    spacing: Option<frontier::combat::flight::Grid>,
    #[serde(default)]
    weapons: std::collections::BTreeSet<(u64, u64, usize)>,
    pilots: Vec<Pilot>,
    catalog: Arc<Catalog>,
    field: BTreeMap<String, u32>,
    depot: BTreeMap<String, u32>,
    #[serde(default)]
    storage: BTreeMap<String, Stock>,
}
impl Pilot {
    fn finish_action(&mut self, outcome: &Result<(), Failure>, continuing: bool) {
        self.record.revision += 1;
        self.record.failure = outcome.as_ref().err().cloned();
        if outcome.is_ok() && !continuing {
            self.pop_head();
        }
        self.record.paused =
            outcome.is_err() || (self.record.pause_after && !self.queue.is_empty());
        self.record.pause_after = false;
    }
    fn navigate(
        &mut self,
        action: &Action,
        catalog: &Catalog,
        galaxy: Option<&frontier::Galaxy>,
        now: u64,
    ) -> Result<(), Failure> {
        use Failure::*;
        let p = self;
        match action {
            Action::Undock if p.record.docked => p.record.docked = false,
            Action::Fly(to) if !p.record.docked && p.record.place != *to => {
                let s = p.record.system();
                let rules = catalog.frontier.as_ref();
                if !rules.map_or(!matches!(to, Place::Orbit(_)), |r| {
                    r.present(s, *to, galaxy.unwrap())
                }) {
                    return Err(InvalidLocation);
                }
                let (ms, cost) = p.record.flight(catalog, *to);
                p.record.fuel -= p.record.propulsion_cost(cost)?;
                if catalog.frontier.is_some()
                    && (p.record.system() != 0
                        || matches!(p.record.ship.as_str(), "atlas" | "excavator"))
                {
                    p.record.wear_by_use();
                    p.record.work(now, "navigation", "piloting", 10, ms);
                }
                p.record.place = *to;
            }
            Action::Dock
                if !p.record.docked
                    && p.record.place.structure()
                    && catalog.frontier.as_ref().is_none_or(|r| {
                        r.can_dock(p.record.system(), p.record.place, galaxy.unwrap())
                    }) =>
            {
                p.record.docked = true
            }
            _ => return Err(InvalidLocation),
        }
        Ok(())
    }
}

impl World {
    pub fn new(pilots: Vec<Pilot>) -> Self {
        Self::with_catalog(pilots, Catalog::bundled())
    }
    pub fn with_catalog(mut pilots: Vec<Pilot>, catalog: Catalog) -> Self {
        for p in &mut pilots {
            p.record.ship = catalog.starter.clone();
            p.record.fuel = catalog.ships[&p.record.ship].fuel_capacity;
        }
        let mut world = Self {
            industry: Default::default(),
            storage: BTreeMap::new(),
            now: 0,
            sequence: 0,
            due: Deadlines::default(),
            spacing: None,
            weapons: Default::default(),
            pilots,
            field: catalog
                .items
                .iter()
                .map(|(id, item)| (id.clone(), item.field_stock))
                .collect(),
            depot: catalog.items.keys().map(|id| (id.clone(), 0)).collect(),
            catalog: Arc::new(catalog),
        };
        world.initialize_frontier();
        world
    }
    pub fn pilots(&self) -> &[Pilot] {
        &self.pilots
    }
    pub fn delivered(&self) -> u32 {
        self.depot["ore"] + self.industry.port.get("ore").copied().unwrap_or(0) + self.consumed()
    }
    fn field_returns(&self, item: &str) -> u64 {
        self.galaxy()
            .and_then(|g| g.recovery.field_returns.get(item))
            .copied()
            .unwrap_or(0)
    }
    fn gathered_ore(&self) -> u64 {
        u64::from(self.catalog.items["ore"].field_stock) + self.field_returns("ore")
            - u64::from(self.field["ore"])
            + self.galaxy().map_or(0, |g| g.regional_ore)
    }
    pub fn ore_balance(&self) -> OreBalance {
        let gathered = self.gathered_ore();
        let consumed = self
            .galaxy()
            .map_or_else(|| u64::from(self.consumed()), |g| g.recovery.ore_consumed());
        OreBalance {
            gathered,
            consumed,
            stored_at_depot: self.depot["ore"],
            circulating: gathered - consumed,
        }
    }
    fn validate(&self, actions: &[Action]) -> Result<(), &'static str> {
        if actions.is_empty() {
            return Err("empty batch");
        }
        for action in actions {
            if let Some(lines) = action.lines() {
                self.validate_lines(lines)?;
            }
            match action {
                Action::GatherTarget(id) if !self.catalog.items.contains_key(id) => {
                    return Err("unknown item");
                }
                Action::Cycle(c) if !self.catalog.items.contains_key(c.item.as_ref()) => {
                    return Err("unknown item");
                }
                Action::Trade(id)
                | Action::Buy { item: id, .. }
                | Action::SellAt { item: id, .. }
                    if !self.catalog.items.contains_key(id) =>
                {
                    return Err("unknown item");
                }
                Action::Frontier(_) | Action::Jettison | Action::Scoop { .. }
                    if self.catalog.frontier.is_none() =>
                {
                    return Err("frontier unavailable");
                }
                Action::Swap(id)
                    if matches!(id.as_str(), "atlas" | "excavator")
                        || !self.catalog.ships.contains_key(id) =>
                {
                    return Err("unknown ship");
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn submit(&mut self, id: usize, actions: &[Action]) -> Result<(), &'static str> {
        self.validate(actions)?;
        let p = self.pilots.get_mut(id).ok_or("unknown pilot")?;
        let idle = p.queue.is_empty();
        p.record.queue_end = p
            .record
            .queue_end
            .checked_add(actions.len() as u64)
            .ok_or("queue position overflow")?;
        if p.record.enrollment == Enrollment::Idle {
            p.record.enrollment = Enrollment::Started(self.now);
        }
        p.record.revision += 1;
        p.queue.extend(actions.iter().cloned());
        if idle {
            self.schedule(id)
        }
        Ok(())
    }
    fn schedule(&mut self, id: usize) {
        let p = &self.pilots[id];
        if p.record.paused || p.deadline.is_some() {
            return;
        }
        if let Some(action) = p.queue.front() {
            let duration = if matches!(action,Action::Frontier(cmd) if **cmd==frontier::Command::WaitForIndustry)
            {
                self.industry_wait(id)
            } else {
                let ms = p.duration(action, &self.catalog, self.now);
                if matches!(action, Action::Gather | Action::GatherTarget(_))
                    && let Some(r) = self
                        .catalog
                        .frontier
                        .as_ref()
                        .filter(|r| p.record.site(r) != 0)
                {
                    (ms * 100).div_ceil(r.rate(
                        &p.record,
                        self.now,
                        match action {
                            Action::GatherTarget(item) => item,
                            _ => "ore",
                        },
                    ))
                } else {
                    ms
                }
            };
            self.pilots[id].deadline = Some((self.now + duration, self.sequence));
            self.due
                .insert(Reverse((self.now + duration, self.sequence, id)));
            self.sequence += 1;
        }
    }
    pub fn next_due_ms(&self) -> Option<u64> {
        self.queue_due()
            .into_iter()
            .chain(self.weapons.first().map(|v| v.0))
            .min()
    }
    fn queue_due(&self) -> Option<u64> {
        self.queue_head().map(|(at, _)| at)
    }
    fn queue_head(&self) -> Option<(u64, usize)> {
        #[cfg(feature = "scheduler-bench")]
        let key = self.due.last();
        #[cfg(not(feature = "scheduler-bench"))]
        let key = self.due.last().copied();
        key.map(|Reverse((at, _, id))| (at, id))
    }
    pub fn step(&mut self) -> Option<Receipt> {
        let next = self.next_due_ms()?;
        loop {
            let at = self
                .facility_due()
                .into_iter()
                .chain(self.frontier_due())
                .min();
            if at.is_none_or(|t| t > next) {
                break;
            }
            if at == self.facility_due() {
                self.finish_facility();
            } else {
                self.complete_job();
            }
        }
        // Movement and target changes at the same timestamp resolve before fire.
        if self.weapons.first().is_some_and(|v| v.0 == next) && self.queue_due() != Some(next) {
            return Some(self.fire_weapon());
        }
        let Reverse((at, _, id)) = self.due.pop_last()?;
        self.now = at;
        self.pilots[id].deadline = None;
        let action_id = self.pilots[id].record.queue_cursor;
        let action = self.pilots[id].queue[0].clone();
        let mut moved = Stock::new();
        let mut refuel = None;
        let mut fill = None;
        let mut continuing = false;
        let remote = self.pilots[id].record.system() != 0;
        let outcome = match &action {
            Action::Mine | Action::Cycle(_) | Action::Swap(_) if remote => {
                Err(Failure::InvalidLocation)
            }
            Action::Jettison => self.jettison(id).map(|items| moved = items),
            Action::Scoop {
                source,
                item,
                units,
            } => self
                .scoop(id, *source, item, *units)
                .map(|items| moved = items),
            Action::Frontier(cmd) => self.frontier_action(id, cmd),
            Action::Gather | Action::GatherTarget(_) => self
                .gather(id, &action, &mut moved)
                .map(|more| continuing = more),
            Action::Sell | Action::Trade(_) | Action::Buy { .. } | Action::SellAt { .. } => {
                self.trade(id, &action).map(|value| fill = Some(value))
            }
            Action::Refuel => self.refuel(id).map(|purchase| refuel = Some(purchase)),
            _ => match action.lines() {
                Some(items) => self
                    .move_items(id, &action, items)
                    .map(|stock| moved = stock),
                None => self.apply(id, &action),
            },
        };
        if outcome.is_ok()
            && (matches!(action, Action::Fly(_) | Action::Dock)
                || matches!(&action,Action::Frontier(cmd) if matches!(**cmd,frontier::Command::Jump(_)|frontier::Command::Traverse)))
        {
            self.clear_target(id);
        }
        let encounter = if outcome.is_ok() {
            self.encounter(id, &action, &moved)
        } else {
            None
        };
        if matches!(
            action,
            Action::Undock | Action::Fly(_) | Action::Dock | Action::Frontier(_)
        ) {
            self.refresh_spacing(id);
        }
        let destroyed = encounter.is_some() && self.pilots[id].record.docked;
        self.pilots[id].record.pause_after |= destroyed;
        self.pilots[id].finish_action(&outcome, continuing);
        self.schedule(id);
        Some(Receipt {
            motion: false,
            encounter,
            action_id: Some(action_id),
            weapon: None,
            continuing,
            refuel,
            fill,
            at_ms: at,
            pilot: id,
            action: Some(action),
            outcome,
            moved,
        })
    }
    fn refuel(&mut self, id: usize) -> Result<FuelPurchase, Failure> {
        let p = &mut self.pilots[id].record;
        if !p.docked || p.place != Place::FuelDepot {
            return Err(Failure::InvalidLocation);
        }
        let capacity = p.tank_capacity(&self.catalog.ships[&p.ship]);
        let units = capacity
            .checked_sub(p.fuel)
            .ok_or(Failure::FuelCapacityExceeded)?;
        if self.catalog.frontier.as_ref().is_some() {
            let credits = self.fill_tank(id, units)?;
            return Ok(FuelPurchase { units, credits });
        }
        let credits = u64::from(units) * u64::from(self.catalog.fuel_price);
        p.credits = p
            .credits
            .checked_sub(credits)
            .ok_or(Failure::InsufficientCredits {
                required: credits,
                available: p.credits,
            })?;
        p.fuel = capacity;
        Ok(FuelPurchase { units, credits })
    }

    fn apply(&mut self, id: usize, action: &Action) -> Result<(), Failure> {
        use Failure::*;
        let p = &mut self.pilots[id];
        match action {
            Action::Undock | Action::Fly(_) | Action::Dock => {
                return p.navigate(
                    action,
                    &self.catalog,
                    self.industry.frontier.as_deref(),
                    self.now,
                );
            }
            Action::Swap(id)
                if p.record.fitting() != "tanker"
                    && !matches!(id.as_str(), "atlas" | "excavator")
                    && !matches!(p.record.ship.as_str(), "atlas" | "excavator")
                    && p.record.docked
                    && p.record.place == Place::Port =>
            {
                let ship = &self.catalog.ships[id];
                if p.volume(&self.catalog) > u64::from(ship.cargo_volume) {
                    return Err(HoldFull);
                }
                if p.record.fuel > ship.fuel_capacity {
                    return Err(FuelCapacityExceeded);
                }
                p.record.ship = id.clone();
            }
            Action::Mine | Action::Cycle(_)
                if p.record.place == Place::Field && !p.record.docked =>
            {
                let key = if let Action::Cycle(c) = action {
                    c.item.as_ref()
                } else {
                    "ore"
                };
                let item = &self.catalog.items[key];
                if item.manufactured {
                    return Err(FieldEmpty);
                }
                let ship = &self.catalog.ships[&p.record.ship];
                if let Some(required) = &item.requires
                    && !ship.modules.contains(required)
                {
                    return Err(MissingModule {
                        required: required.clone(),
                    });
                }
                // Old catalogs have no targeting definitions.
                if self
                    .catalog
                    .modules
                    .values()
                    .any(|m| m.targets.as_deref() == Some(key))
                {
                    self.catalog.check_target(ship, key)?;
                }
                let remaining =
                    u64::from(ship.cargo_volume).saturating_sub(p.volume(&self.catalog));
                if u64::from(item.units_per_cycle) * u64::from(item.volume) > remaining {
                    return Err(HoldFull);
                }
                let stock = self.field.get_mut(key).unwrap();
                if *stock < item.units_per_cycle {
                    return Err(FieldEmpty);
                }
                *stock -= item.units_per_cycle;
                *p.record.cargo.entry(key.into()).or_default() += item.units_per_cycle;
            }
            _ => return Err(InvalidLocation),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuel_is_all_or_nothing_and_requires_docking() {
        for (docked, fuel, credits, error) in [
            (false, 1, 10, Failure::InvalidLocation),
            (
                true,
                1,
                2,
                Failure::InsufficientCredits {
                    required: 1199,
                    available: 2,
                },
            ),
        ] {
            let mut w = World::new(vec![Pilot::new(0)]);
            let p = &mut w.pilots[0].record;
            p.docked = docked;
            p.place = Place::FuelDepot;
            p.fuel = fuel;
            p.credits = credits;
            w.submit(0, &[Action::Refuel, Action::Undock]).unwrap();
            let r = w.step().unwrap();
            assert_eq!(r.outcome, Err(error));
            assert!(r.refuel.is_none());
            let p = &w.pilots[0];
            assert_eq!(
                (p.record.fuel, p.credits(), p.pending()),
                (fuel, credits, 2)
            );
            assert!(p.paused() && w.next_due_ms().is_none());
        }
    }

    #[test]
    fn refuel_uses_hull_capacity_and_only_charges_once() {
        let mut w = World::new(vec![Pilot::new(0)]);
        w.pilots[0].record.credits = 2825;
        w.submit(
            0,
            &[
                Action::Swap("longhaul".into()),
                Action::Undock,
                Action::Fly(Place::FuelDepot),
                Action::Dock,
                Action::Refuel,
                Action::Refuel,
            ],
        )
        .unwrap();
        for _ in 0..4 {
            w.step().unwrap().outcome.unwrap();
        }
        for cost in [2825, 0] {
            let r = w.step().unwrap();
            r.outcome.unwrap();
            let paid = r.refuel.unwrap();
            assert_eq!(paid.units, cost);
            assert_eq!(paid.credits, u64::from(cost));
            assert_eq!(w.pilots[0].record.fuel, 4008);
            assert_eq!(w.pilots[0].credits(), 0);
        }
    }

    #[test]
    fn fixed_flight_quote_matches_empty_and_full_holds() {
        for cargo in [0, 12] {
            let mut w = World::new(vec![Pilot::new(0)]);
            w.submit(
                0,
                &[
                    Action::Swap("burrower".into()),
                    Action::Undock,
                    Action::Fly(Place::Field),
                    Action::Fly(Place::Port),
                ],
            )
            .unwrap();
            w.step().unwrap().outcome.unwrap();
            w.pilots[0].record.cargo.insert("ore".into(), cargo);
            let quote = w.catalog.ships["burrower"].travel();
            assert_eq!((quote.flight_ms, quote.fuel_cost), (6500, 30));
            w.pilots[0].record.fuel = quote.fuel_cost + 1;
            w.step().unwrap().outcome.unwrap();
            let before = w.now;
            assert_eq!(w.next_due_ms(), Some(before + u64::from(quote.flight_ms)));
            w.step().unwrap().outcome.unwrap();
            assert_eq!(w.pilots[0].record.fuel, 1);
            if cargo == 0 {
                let before = w.now;
                w.step().unwrap().outcome.unwrap();
                assert_eq!(w.now - before, 10 * u64::from(quote.flight_ms));
                assert_eq!(w.pilots[0].record.place, Place::Port);
                assert_eq!(w.pilots[0].record.fuel, 1);
                continue;
            }
            assert_eq!(
                w.step().unwrap().outcome,
                Err(Failure::EmergencyHoldNotEmpty)
            );
            let p = &w.pilots[0];
            assert_eq!(
                (p.record.place, p.record.fuel, p.ore()),
                (Place::Field, 1, cargo)
            );
            assert!(p.paused());
        }
    }

    #[test]
    fn append_does_not_start_a_second_head() {
        let mut w = World::new(vec![Pilot::new(0)]);
        w.submit(0, &TRIP[..2]).unwrap();
        w.submit(0, &TRIP[2..]).unwrap();
        let receipts: Vec<_> = std::iter::from_fn(|| w.step()).collect();
        assert_eq!(receipts.len(), 7);
        assert_eq!(w.now, 32_250);
        let p = &w.pilots[0];
        assert_eq!(
            (
                p.pending(),
                p.ore(),
                p.record.credits,
                p.record.fuel,
                w.delivered()
            ),
            (0, 0, 2000, 1160, 10)
        );
    }
    #[test]
    fn simultaneous_sale_follows_scheduling_order() {
        for first in [0, 1] {
            let mut w = World::new(vec![Pilot::new(0), Pilot::new(0)]);
            w.submit(first, &TRIP).unwrap();
            w.submit(1 - first, &TRIP).unwrap();
            let last = std::iter::from_fn(|| w.step()).last().unwrap();
            assert_eq!(last.outcome, Err(Failure::DemandChanged { remaining: 0 }));
            assert_eq!(w.pilots[first].record.credits, 2000);
            let loser = &w.pilots[1 - first];
            assert!(loser.record.paused);
            assert_eq!(loser.queue.front(), Some(&Action::Sell));
            assert_eq!(
                (
                    loser.ore(),
                    loser.record.credits,
                    w.delivered(),
                    w.field["ore"]
                ),
                (10, 0, 10, 980)
            );
        }
    }
    #[test]
    fn cycle_timing_survives_late_wakeups() {
        for (bonus, expected) in [(0, 1_000_000), (1, 990_100)] {
            let mut p = Pilot::new(bonus);
            p.record.place = Place::Field;
            p.record.docked = false;
            let mut catalog = Catalog::bundled();
            catalog
                .ships
                .get_mut(&catalog.starter)
                .unwrap()
                .cargo_volume = 500;
            let mut w = World::with_catalog(vec![p], catalog);
            w.submit(0, &vec![Action::Mine; 100]).unwrap();
            for wake in (30_000..=1_020_000).step_by(30_000) {
                while w.next_due_ms().is_some_and(|due| due <= wake) {
                    w.step().unwrap().outcome.unwrap();
                }
            }
            assert_eq!(w.now, expected);
            assert_eq!(w.pilots[0].ore(), 500);
        }
    }
    #[test]
    fn full_hold_stops_before_departure() {
        let mut w = World::new(vec![Pilot::new(0)]);
        w.submit(0, &TRIP[..4]).unwrap();
        w.submit(0, &TRIP[3..]).unwrap();
        assert_eq!(
            std::iter::from_fn(|| w.step()).last().unwrap().outcome,
            Err(Failure::HoldFull)
        );
        assert_eq!(
            (w.field["ore"], w.pilots[0].pending(), w.pilots[0].ore()),
            (990, 4, 10)
        );
    }

    #[test]
    fn deliveries_preserve_ore_and_leave_flight_times_unchanged() {
        let mut c = Catalog::bundled();
        let ore = c.items.get_mut("ore").unwrap();
        ore.sale_lot = 5;
        ore.depot_demand = 20;
        c.stations.managers[0].bids.get_mut("ore").unwrap().target = 20;
        let mut w = World::with_catalog(vec![Pilot::new(0), Pilot::new(0)], c);
        w.submit(0, &TRIP).unwrap();
        while let Some(r) = w.step() {
            r.outcome.unwrap();
        }
        assert_eq!(
            w.ore_balance(),
            OreBalance {
                gathered: 10,
                consumed: 0,
                stored_at_depot: 5,
                circulating: 10,
            }
        );
        w.submit(0, &[Action::Sell]).unwrap();
        w.step().unwrap().outcome.unwrap();
        assert_eq!(w.ore_balance().circulating, 10);
        assert_eq!(w.ore_balance().stored_at_depot, 10);
        let start = w.now;
        w.submit(1, &TRIP).unwrap();
        w.submit(1, &[Action::Sell]).unwrap();
        while let Some(r) = w.step() {
            r.outcome.unwrap();
        }
        assert_eq!(w.now - start, 32_500);
        assert_eq!(
            w.ore_balance(),
            OreBalance {
                gathered: 20,
                consumed: 10,
                stored_at_depot: 10,
                circulating: 10,
            }
        );
    }
}
