//! Station-local inventory. Plan the entire list against one world state before
//! mutating either endpoint. The scheduler serializes competing requests.
use super::*;
use std::collections::BTreeSet;

pub type Stock = BTreeMap<String, u32>;

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Storage {
    Personal,
    Org,
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Quantity {
    #[serde(rename = "all")]
    All,
    #[serde(untagged)]
    Exact(u32),
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub item: String,
    pub quantity: Quantity,
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StorageMove {
    pub storage: Storage,
    pub items: Vec<Line>,
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    pub to: usize,
    pub items: Vec<Line>,
}

impl Action {
    pub(crate) fn lines(&self) -> Option<&[Line]> {
        match self {
            Self::Deposit(m) | Self::Withdraw(m) => Some(&m.items),
            Self::Transfer(m) => Some(&m.items),
            _ => None,
        }
    }
}

impl World {
    pub(crate) fn validate_lines(&self, items: &[Line]) -> Result<(), &'static str> {
        if !(1..=64).contains(&items.len()) {
            return Err("send 1–64 inventory lines");
        }
        let mut seen = BTreeSet::new();
        for line in items {
            if line.item == "fuel" && (self.catalog.frontier.is_none() || items.len() != 1) {
                return Err("fuel requires a dedicated transfer");
            }
            if line.item != "fuel" && !self.catalog.items.contains_key(&line.item) {
                return Err("unknown item");
            }
            if !seen.insert(&line.item) {
                return Err("duplicate item");
            }
            if line.quantity == Quantity::Exact(0) {
                return Err("quantity must be positive");
            }
        }
        Ok(())
    }

    pub(crate) fn storage_org(&self, location: &str) -> Option<usize> {
        let mut parts = location.split('/');
        let first = parts.next()?;
        let site = if first.parse::<u32>().is_ok() {
            parts.next()?
        } else {
            first
        };
        if !matches!(site, "Port" | "Outpost" | "FuelDepot") {
            return None;
        }
        let scope = parts.next()?;
        let owner = parts.next()?.parse::<usize>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        match scope {
            "personal" => Some(self.pilots.get(owner)?.record.org),
            "org" => Some(owner),
            _ => None,
        }
    }

    pub(crate) fn storage_key(&self, id: usize, scope: Storage) -> String {
        let p = &self.pilots[id].record;
        let prefix = if p.system() == 0 {
            String::new()
        } else {
            format!("{}/", p.system())
        };
        match scope {
            Storage::Personal => format!("{prefix}{:?}/personal/{id}", p.place),
            Storage::Org => format!("{prefix}{:?}/org/{}", p.place, p.org),
        }
    }

    // Reuse the ordinary private storage keys, transaction and Org feed.
    fn move_fuel(&mut self, id: usize, action: &Action, line: &Line) -> Result<Stock, Failure> {
        use Failure::*;
        let p = &self.pilots[id].record;
        if !p.docked || p.place != Place::FuelDepot {
            return Err(InvalidLocation);
        }
        let key = match action {
            Action::Deposit(m) | Action::Withdraw(m) => Some(self.storage_key(id, m.storage)),
            Action::Transfer(t) => {
                let q = &self.pilots.get(t.to).ok_or(InvalidRecipient)?.record;
                if id == t.to || p.org != q.org {
                    return Err(InvalidRecipient);
                }
                if !q.docked || q.place != p.place || q.system() != p.system() {
                    return Err(InvalidLocation);
                }
                None
            }
            _ => unreachable!(),
        };
        let stock = key
            .as_ref()
            .and_then(|k| self.storage.get(k)?.get("fuel"))
            .copied()
            .unwrap_or(0);
        let available = if matches!(action, Action::Withdraw(_)) {
            stock
        } else {
            p.fuel
        };
        let n = match line.quantity {
            Quantity::All => available,
            Quantity::Exact(n) => n,
        };
        if n == 0 || n > available {
            return Err(InsufficientStock {
                item: "fuel".into(),
                available,
            });
        }
        match action {
            Action::Transfer(t) => {
                let q = &mut self.pilots[t.to].record;
                q.check_fill(&self.catalog.ships[&q.ship], n)?;
                q.fuel += n;
                self.pilots[id].record.fuel -= n;
            }
            Action::Deposit(_) => {
                let balance = stock.checked_add(n).ok_or(StockOverflow)?;
                self.storage
                    .entry(key.unwrap())
                    .or_default()
                    .insert("fuel".into(), balance);
                self.pilots[id].record.fuel -= n;
            }
            Action::Withdraw(_) => {
                p.check_fill(&self.catalog.ships[&p.ship], n)?;
                let key = key.unwrap();
                if n == stock {
                    self.storage.remove(&key);
                } else {
                    self.storage
                        .get_mut(&key)
                        .unwrap()
                        .insert("fuel".into(), stock - n);
                }
                self.pilots[id].record.fuel += n;
            }
            _ => unreachable!(),
        }
        Ok(Stock::from([("fuel".into(), n)]))
    }

    pub(crate) fn move_items(
        &mut self,
        id: usize,
        action: &Action,
        items: &[Line],
    ) -> Result<Stock, Failure> {
        use Failure::*;
        if items[0].item == "fuel" {
            return self.move_fuel(id, action, &items[0]);
        }
        let actor = &self.pilots[id];
        if !actor.record.docked || !matches!(actor.record.place, Place::Port | Place::Outpost) {
            return Err(InvalidLocation);
        }
        let empty = Stock::new();
        let key;
        let (src, dst, ship) = match action {
            Action::Deposit(m) => {
                key = self.storage_key(id, m.storage);
                (
                    &actor.record.cargo,
                    self.storage.get(&key).unwrap_or(&empty),
                    None,
                )
            }
            Action::Withdraw(m) => {
                key = self.storage_key(id, m.storage);
                (
                    self.storage.get(&key).unwrap_or(&empty),
                    &actor.record.cargo,
                    Some(actor),
                )
            }
            Action::Transfer(m) => {
                key = String::new();
                let other = self.pilots.get(m.to).ok_or(InvalidRecipient)?;
                if id == m.to || actor.record.org != other.record.org {
                    return Err(InvalidRecipient);
                }
                if !other.record.docked
                    || actor.record.place != other.record.place
                    || actor.record.system() != other.record.system()
                {
                    return Err(InvalidLocation);
                }
                (&actor.record.cargo, &other.record.cargo, Some(other))
            }
            _ => unreachable!(),
        };
        let mut free = ship.map(|p| {
            u64::from(self.catalog.ships[&p.record.ship].cargo_volume)
                .saturating_sub(p.volume(&self.catalog))
        });
        let mut moved = Stock::new();
        for line in items {
            let available = src.get(&line.item).copied().unwrap_or_default();
            let n = match line.quantity {
                Quantity::Exact(n) => n,
                Quantity::All => available,
            };
            if n == 0 || n > available {
                return Err(InsufficientStock {
                    item: line.item.clone(),
                    available,
                });
            }
            if let Some(left) = &mut free {
                let volume = u64::from(n) * u64::from(self.catalog.items[&line.item].volume);
                *left = left.checked_sub(volume).ok_or(HoldFull)?;
            }
            dst.get(&line.item)
                .copied()
                .unwrap_or_default()
                .checked_add(n)
                .ok_or(StockOverflow)?;
            moved.insert(line.item.clone(), n);
        }
        match action {
            Action::Deposit(_) => {
                subtract(&mut self.pilots[id].record.cargo, &moved);
                add(self.storage.entry(key).or_default(), &moved);
            }
            Action::Withdraw(_) => {
                let bin = self.storage.get_mut(&key).expect("validated stock");
                subtract(bin, &moved);
                if bin.is_empty() {
                    self.storage.remove(&key);
                }
                add(&mut self.pilots[id].record.cargo, &moved);
            }
            Action::Transfer(m) => {
                subtract(&mut self.pilots[id].record.cargo, &moved);
                add(&mut self.pilots[m.to].record.cargo, &moved);
            }
            _ => unreachable!(),
        }
        Ok(moved)
    }
}
fn subtract(stock: &mut Stock, items: &Stock) {
    for (id, n) in items {
        let q = stock.get_mut(id).expect("validated stock");
        *q -= n;
        if *q == 0 {
            stock.remove(id);
        }
    }
}
fn add(stock: &mut Stock, items: &Stock) {
    for (id, n) in items {
        *stock.entry(id.clone()).or_default() += n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn action(op: &str, scope: &str, items: serde_json::Value) -> Action {
        serde_json::from_value(json!({(op):{"storage":scope,"items":items}})).unwrap()
    }
    fn stocked() -> World {
        let mut w = World::new(vec![Pilot::new(0); 3]);
        w.pilots[0].record.cargo = Stock::from([("ore".into(), 5), ("ice".into(), 2)]);
        w.pilots[2].record.org = 1;
        w
    }
    fn list() -> serde_json::Value {
        json!([{"item":"ore","quantity":"all"},{"item":"ice","quantity":2}])
    }
    fn execute(w: &mut World, id: usize, a: Action) -> Receipt {
        w.submit(id, &[a]).unwrap();
        w.step().unwrap()
    }

    #[test]
    fn invalid_lines_reject_even_the_valid_prefix() {
        for lines in [
            json!([]),
            json!([{"item":"ore","quantity":0}]),
            json!([{"item":"unknown","quantity":1}]),
            json!([{"item":"ore","quantity":"all"},{"item":"ore","quantity":1}]),
        ] {
            let mut w = stocked();
            assert!(
                w.submit(0, &[Action::Undock, action("Deposit", "org", lines)])
                    .is_err()
            );
            assert!(w.step().is_none());
        }
    }

    #[test]
    fn late_shortage_and_combined_overflow_leave_both_sides_intact() {
        let mut w = stocked();
        let before = w.pilots[0].record.cargo.clone();
        let mut lines = list();
        lines[1]["quantity"] = json!(3);
        let failed = execute(&mut w, 0, action("Deposit", "personal", lines));
        assert!(matches!(
            failed.outcome,
            Err(Failure::InsufficientStock { available: 2, .. })
        ));
        assert!(failed.moved.is_empty() && w.storage.is_empty());
        assert_eq!(w.pilots[0].record.cargo, before);
        let mut w = stocked();
        execute(&mut w, 0, action("Deposit", "org", list()))
            .outcome
            .unwrap();
        w.pilots[1].record.cargo.insert("ore".into(), 2);
        let failed = execute(&mut w, 1, action("Withdraw", "org", list()));
        assert_eq!(failed.outcome, Err(Failure::HoldFull));
        assert_eq!(w.storage["Port/org/0"], before);
        assert_eq!(w.pilots[1].quantity("ore"), 2);
    }

    #[test]
    fn only_one_withdrawal_wins_and_all_resolves_at_execution() {
        let mut w = stocked();
        w.submit(0, &[action("Deposit", "org", list())]).unwrap();
        for id in [1, 0] {
            w.submit(id, &[action("Withdraw", "org", list())]).unwrap();
        }
        w.step().unwrap().outcome.unwrap();
        let won = w.step().unwrap();
        assert_eq!(won.pilot, 1);
        assert_eq!(won.moved["ore"], 5);
        assert!(w.step().unwrap().outcome.is_err());
        assert!(w.storage.is_empty() && w.pilots[0].record.cargo.is_empty());
        assert_eq!(w.pilots[1].record.cargo, won.moved);
    }

    #[test]
    fn storage_is_local_and_withdrawals_bind_to_the_actor() {
        for (scope, other, place) in [
            ("personal", 1, Place::Port),
            ("org", 2, Place::Port),
            ("org", 1, Place::Outpost),
        ] {
            let mut w = stocked();
            execute(&mut w, 0, action("Deposit", scope, list()))
                .outcome
                .unwrap();
            w.pilots[other].record.place = place;
            assert!(
                execute(&mut w, other, action("Withdraw", scope, list()))
                    .outcome
                    .is_err()
            );
            assert_eq!(w.storage.values().next().unwrap()["ore"], 5);
        }
    }

    #[test]
    fn direct_handoff_requires_two_distinct_docked_org_pilots() {
        for (to, docked, place) in [
            (1, false, Place::Port),
            (1, true, Place::Outpost),
            (2, true, Place::Port),
            (0, true, Place::Port),
        ] {
            let mut w = stocked();
            w.pilots[to].record.docked = docked;
            w.pilots[to].record.place = place;
            let transfer =
                serde_json::from_value(json!({"Transfer":{"to":to,"items":list()}})).unwrap();
            assert!(execute(&mut w, 0, transfer).outcome.is_err());
            assert_eq!(w.pilots[0].ore(), 5);
        }
    }
}
