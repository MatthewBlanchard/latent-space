//! The definitions a world starts with are saved with its simulation state.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, num::NonZeroU32, path::Path};

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Item {
    #[serde(default)]
    pub manufactured: bool,
    pub id: String,
    pub name: String,
    pub requires: Option<String>,
    pub volume: u32,
    pub field_stock: u32,
    pub units_per_cycle: u32,
    pub depot_demand: u32,
    pub sale_lot: u32,
    pub credits_per_unit: u32,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Ship {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub cargo_volume: u32,
    pub fuel_capacity: u32,
    pub mass_t: NonZeroU32,
    pub speed: NonZeroU32,
    pub fuel_efficiency: NonZeroU32,
    pub modules: Vec<String>,
    pub gather_ms: u32,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Travel {
    pub flight_ms: u32,
    pub fuel_cost: u32,
    pub jump_fuel: u32,
}

/// Monetary amounts, including prices, are integer hundredths of a credit.
pub const CENTS_PER_CREDIT: u64 = 100;
pub fn format_credits(cents: u64) -> String {
    format!(
        "{}.{:02}",
        cents / CENTS_PER_CREDIT,
        cents % CENTS_PER_CREDIT
    )
}
impl Ship {
    pub(crate) const MAX_RADIUS: u32 = 240;

    // Comparable density per square meter of projected hull.
    pub fn radius_m(&self) -> u32 {
        (80. * f64::from(self.mass_t.get()))
            .sqrt()
            .round()
            .clamp(1., Self::MAX_RADIUS as f64) as u32
    }

    pub(crate) fn validate_drive(&self) -> Result<()> {
        ensure!(
            self.travel().jump_fuel <= self.fuel_capacity,
            "{}: one jump exceeds tank capacity",
            self.id
        );
        Ok(())
    }

    pub fn travel(&self) -> Travel {
        let jump_fuel = u32::try_from(
            (u64::from(self.mass_t.get()) * 100).div_ceil(u64::from(self.fuel_efficiency.get())),
        )
        .unwrap_or(u32::MAX);
        Travel {
            flight_ms: 520_000u32.div_ceil(self.speed.get()),
            fuel_cost: jump_fuel.div_ceil(5),
            jump_fuel,
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Module {
    #[serde(default)]
    pub targets: Option<String>,
    pub id: String,
    pub name: String,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct Catalog {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) drill_seed: Option<u32>,
    #[serde(default)]
    pub frontier: Option<crate::frontier::Rules>,
    #[serde(default)]
    pub stations: crate::station::Stations,
    #[serde(default = "default_fuel_price")]
    pub fuel_price: u32,
    pub(crate) modules: BTreeMap<String, Module>,
    pub(crate) items: BTreeMap<String, Item>,
    pub(crate) ships: BTreeMap<String, Ship>,
    pub(crate) starter: String,
}

fn default_fuel_price() -> u32 {
    1
}

pub(crate) fn valid(id: &str, name: &str) -> bool {
    (1..=48).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && !name.trim().is_empty()
}
impl Catalog {
    pub fn load(dir: impl AsRef<Path>) -> Result<Self> {
        let read = |file: &str| {
            let path = dir.as_ref().join(file);
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
        };
        let mut catalog = Self::parse(
            &read("items.json")?,
            &read("ships.json")?,
            &read("modules.json")?,
        )?;
        if dir.as_ref().join("stations.json").try_exists()? {
            catalog.stations =
                serde_json::from_str(&read("stations.json")?).context("stations.json")?;
            catalog.stations.validate(&catalog.items)?;
        }
        if dir.as_ref().join("frontier.json").try_exists()? {
            let mut rules: crate::frontier::Rules = serde_json::from_str(&read("frontier.json")?)?;
            if dir.as_ref().join("geography.json").try_exists()? {
                rules.geography = serde_json::from_str(&read("geography.json")?)?;
            }
            rules.validate(&catalog)?;
            catalog.frontier = Some(rules);
        }
        Ok(catalog)
    }
    pub fn configured() -> Result<Self> {
        Self::load(std::env::var_os("AGENTIC_DATA").unwrap_or_else(|| "data".into()))
    }
    pub fn bundled() -> Self {
        let mut catalog = Self::parse(
            include_str!("../data/items.json"),
            include_str!("../data/ships.json"),
            include_str!("../data/modules.json"),
        )
        .expect("invalid bundled catalog");
        catalog.stations = serde_json::from_str(include_str!("../data/stations.json")).unwrap();
        catalog.frontier =
            Some(serde_json::from_str(include_str!("../data/frontier.json")).unwrap());
        catalog
    }
    pub fn parse(items: &str, ships: &str, modules: &str) -> Result<Self> {
        let mut parts = BTreeMap::new();
        for module in serde_json::from_str::<Vec<Module>>(modules).context("modules.json")? {
            let id = module.id.clone();
            ensure!(valid(&id, &module.name), "invalid module id or name: {id}");
            ensure!(
                parts.insert(id.clone(), module).is_none(),
                "duplicate module: {id}"
            );
        }
        let mut goods = BTreeMap::new();
        for item in serde_json::from_str::<Vec<Item>>(items).context("items.json")? {
            let id = item.id.clone();
            if let Some(module) = &item.requires {
                ensure!(
                    parts.contains_key(module),
                    "{id}: unknown required module {module}"
                );
            }
            ensure!(valid(&id, &item.name), "invalid item id or name: {id}");
            ensure!(
                item.volume > 0
                    && (if item.manufactured {
                        item.field_stock == 0 && item.units_per_cycle == 0 && id != "ore"
                    } else {
                        item.units_per_cycle > 0
                    })
                    && item.sale_lot > 0
                    && item.credits_per_unit > 0,
                "{id}: check volume, lot, price and yield (manufactured goods require zero field stock and yield)"
            );
            ensure!(
                goods.insert(id.clone(), item).is_none(),
                "duplicate item: {id}"
            );
        }
        ensure!(
            goods.contains_key("ore"),
            "items.json must include ore for Mine and Sell"
        );
        for module in parts.values() {
            if let Some(id) = &module.targets {
                ensure!(
                    goods.contains_key(id),
                    "{}: unknown targeting item {id}",
                    module.id
                );
            }
        }
        let mut hulls = BTreeMap::new();
        let mut starter = None;
        for ship in serde_json::from_str::<Vec<Ship>>(ships).context("ships.json")? {
            let id = ship.id.clone();
            ensure!(valid(&id, &ship.name), "invalid ship id or name: {id}");
            ensure!(
                ship.cargo_volume > 0 && ship.fuel_capacity > 0 && ship.gather_ms > 0,
                "{id}: capacities and durations must be positive"
            );
            ship.validate_drive()?;
            for module in &ship.modules {
                ensure!(
                    parts.contains_key(module),
                    "{id}: unknown fitted module {module}"
                );
            }
            if ship.default {
                ensure!(
                    starter.replace(id.clone()).is_none(),
                    "multiple default ships"
                )
            }
            ensure!(
                hulls.insert(id.clone(), ship).is_none(),
                "duplicate ship: {id}"
            );
        }
        Ok(Self {
            drill_seed: None,
            frontier: None,
            stations: Default::default(),
            fuel_price: default_fuel_price(),
            modules: parts,
            items: goods,
            ships: hulls,
            starter: starter.context("ships.json needs a default ship")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ITEMS: &str = include_str!("../data/items.json");
    const SHIPS: &str = include_str!("../data/ships.json");
    const MODULES: &str = include_str!("../data/modules.json");
    #[test]
    fn bundled_range_and_local_costs() {
        let catalog = Catalog::bundled();
        for (id, jumps, full, short) in [
            ("kestrel", 12, 20, 10),
            ("burrower", 8, 30, 15),
            ("longhaul", 24, 34, 17),
            ("excavator", 8, 40, 20),
            ("atlas", 16, 30, 15),
        ] {
            let hull = &catalog.ships[id];
            let t = hull.travel();
            assert_eq!(
                (
                    hull.fuel_capacity / t.jump_fuel,
                    t.fuel_cost,
                    t.fuel_cost.div_ceil(2)
                ),
                (jumps, full, short)
            );
        }
    }
    #[test]
    fn exact_credit_display() {
        assert_eq!(format_credits(u64::MAX), "184467440737095516.15");
        assert_eq!(format_credits(1), "0.01");
    }
    #[test]
    fn hull_stats_are_independent_and_validated() {
        let mut hulls: serde_json::Value = serde_json::from_str(SHIPS).unwrap();
        let parse = |h: &serde_json::Value| Catalog::parse(ITEMS, &h.to_string(), MODULES);
        hulls[0]["mass_t"] = 81.into();
        assert_eq!(
            parse(&hulls).unwrap().ships["kestrel"].travel(),
            Travel {
                flight_ms: 5000,
                fuel_cost: 21,
                jump_fuel: 102
            }
        );
        hulls[0]["fuel_efficiency"] = 100.into();
        assert_eq!(
            parse(&hulls).unwrap().ships["kestrel"].travel(),
            Travel {
                flight_ms: 5000,
                fuel_cost: 17,
                jump_fuel: 81
            }
        );
        hulls[0]["speed"] = 103.into();
        assert_eq!(
            parse(&hulls).unwrap().ships["kestrel"].travel(),
            Travel {
                flight_ms: 5049,
                fuel_cost: 17,
                jump_fuel: 81
            }
        );
        for key in ["speed", "fuel_efficiency", "mass_t"] {
            let mut broken = hulls.clone();
            broken[0][key] = 0.into();
            assert!(parse(&broken).is_err());
            broken[0].as_object_mut().unwrap().remove(key);
            assert!(parse(&broken).is_err());
        }
        hulls[0]["flight_ms"] = 5000.into();
        assert!(parse(&hulls).is_err());
    }

    #[test]
    fn reject_missing_modules_duplicate_ids_and_invalid_dimensions() {
        assert!(Catalog::parse(ITEMS, SHIPS, "[]").is_err());
        assert!(Catalog::parse(ITEMS, &SHIPS.replace("resonator", "unknown"), MODULES).is_err());
        assert!(Catalog::parse(&ITEMS.replace("\"ice\"", "\"ore\""), SHIPS, MODULES).is_err());
        assert!(
            Catalog::parse(
                &ITEMS.replace("\"volume\": 2", "\"volume\": 0"),
                SHIPS,
                MODULES
            )
            .is_err()
        );
    }
}
