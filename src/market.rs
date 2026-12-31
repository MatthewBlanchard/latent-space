//! Station managers quote one lot at a time. Delivery and payment share a commit.
use crate::{Action, Failure, World, catalog::Item, station::Facility, station::Site};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manager {
    pub station: Site,
    pub credits: u64,
    #[serde(default)]
    pub bids: BTreeMap<String, Bid>,
    #[serde(default)]
    pub asks: BTreeMap<String, Ask>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bid {
    #[serde(default)]
    pub signal: Option<String>,
    pub target: u32,
    pub bands: Vec<(u32, u32)>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub reserve: u32,
    pub floor: u32,
    pub bands: Vec<(u32, u32)>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Fill {
    pub station: Site,
    pub item: String,
    pub units: u32,
    pub credits: u64,
    pub bought_by_pilot: bool,
}

// Round the percentage once per lot, down to the nearest hundredth.
fn price(item: &Item, bands: &[(u32, u32)], stock: u32) -> u64 {
    let pct = bands.iter().rev().find(|(at, _)| stock >= *at).unwrap().1;
    (u128::from(item.credits_per_unit) * u128::from(item.sale_lot) * u128::from(pct) / 100).max(1)
        as u64
}

impl Manager {
    pub(crate) fn validate(
        &self,
        items: &BTreeMap<String, Item>,
        facilities: &[Facility],
    ) -> Result<()> {
        let local = || facilities.iter().filter(|f| f.station == self.station);
        for (id, bands) in self
            .bids
            .iter()
            .map(|(id, b)| (id, &b.bands))
            .chain(self.asks.iter().map(|(id, a)| (id, &a.bands)))
        {
            let item = items
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("unknown market item {id}"))?;
            ensure!(
                bands.first().is_some_and(|b| b.0 == 0)
                    && bands
                        .windows(2)
                        .all(|w| w[0].0 < w[1].0 && w[0].1 >= w[1].1)
                    && bands.iter().all(|(at, pct)| *at <= item.depot_demand
                        && *pct > 0
                        && u64::from(*pct) * u64::from(item.credits_per_unit) / 100
                            <= u64::from(u32::MAX)),
                "{id}: invalid price bands"
            );
            if let Some(b) = self.bids.get(id) {
                if let Some(signal) = &b.signal {
                    ensure!(
                        local().any(|f| f.outputs.contains_key(signal)),
                        "{id}: missing local signal {signal}"
                    );
                }
                ensure!(
                    b.target > 0
                        && b.target <= item.depot_demand
                        && b.target.is_multiple_of(item.sale_lot)
                        && !self.asks.contains_key(id)
                        && !local().any(|f| f.outputs.contains_key(id))
                        && local().any(|f| f.inputs.get(id).is_some_and(|q| *q <= b.target)),
                    "{id}: invalid bid or missing local demand"
                );
            }
            if let Some(a) = self.asks.get(id) {
                ensure!(
                    item.manufactured
                        && a.floor > 0
                        && local().any(|f| f.outputs.get(id).is_some_and(|q| a
                            .reserve
                            .checked_add(item.sale_lot)
                            .is_some_and(|n| n <= q * f.buffer_cycles))),
                    "{id}: invalid export reserve or missing producer"
                );
            }
        }
        Ok(())
    }
}

impl World {
    // Audit manufactured cargo at recovery, never scan pilots in the live trade path.
    pub(crate) fn audit_goods(&self) -> Result<()> {
        for item in self.catalog.items.values().filter(|item| item.manufactured) {
            let id = &item.id;
            let mut balance = self.galaxy().map_or(0, |g| g.manufactured_balance(id));
            for f in &self.catalog.stations.facilities {
                let output = i128::from(f.outputs.get(id).copied().unwrap_or(0));
                let used = i128::from(f.inputs.get(id).copied().unwrap_or(0));
                balance += (output - used) * i128::from(self.completed(f));
            }
            for site in [Site::Proxima, Site::NewSol] {
                balance -= i128::from(self.raw(site, id));
            }
            for bin in self
                .storage
                .values()
                .chain(self.pilots.iter().map(|p| &p.record.cargo))
            {
                balance -= i128::from(bin.get(id).copied().unwrap_or(0));
            }
            ensure!(balance == 0, "unbalanced manufactured inventory for {id}");
        }
        Ok(())
    }
    pub(crate) fn manager(&self, site: Site) -> Option<&Manager> {
        self.catalog
            .stations
            .managers
            .iter()
            .find(|m| m.station == site)
    }
    pub(crate) fn funds(&self, m: &Manager) -> u64 {
        self.industry
            .balances
            .get(&m.station)
            .copied()
            .unwrap_or(m.credits)
    }
    // An export run must cover its configured break-even price. Rebuild
    // the local service reserve even when external demand is weak.
    pub(crate) fn viable(&self, f: &Facility, stock: &crate::inventory::Stock) -> bool {
        let Some(manager) = self.manager(f.station) else {
            return true;
        };
        f.outputs.iter().all(|(id, n)| {
            let Some(a) = manager.asks.get(id) else {
                return true;
            };
            stock[id] < a.reserve
                || price(&self.catalog.items[id], &a.bands, stock[id] + n)
                    >= u64::from(a.floor) * u64::from(self.catalog.items[id].sale_lot)
        })
    }
    pub(crate) fn bid(&self, site: Site, id: &str) -> Option<(u32, u64)> {
        self.bid_with_stock(
            site,
            id,
            &self.products(site).expect("validated production"),
        )
    }
    pub(crate) fn bid_with_stock(
        &self,
        site: Site,
        id: &str,
        products: &crate::inventory::Stock,
    ) -> Option<(u32, u64)> {
        let item = &self.catalog.items[id];
        let stock = self.raw(site, id);
        let allocated = self.allocation(site, id);
        if let Some(m) = self.manager(site) {
            let b = m.bids.get(id)?;
            let signal = b.signal.as_ref().map_or(stock, |id| products[id]);
            let lot_price = price(item, &b.bands, signal);
            let lots = self.funds(m) / lot_price;
            let remaining = b.target.min(allocated.unwrap_or(0)).saturating_sub(stock);
            if remaining >= item.sale_lot {
                let active = self.catalog.stations.facilities.iter().any(|f| {
                    f.station == site
                        && f.inputs.contains_key(id)
                        && self.completed(f) < f.funded_cycles
                        && f.outputs
                            .iter()
                            .all(|(k, q)| products[k] <= q * (f.buffer_cycles - 1))
                        && self.viable(f, products)
                });
                if !active {
                    return Some((0, lot_price));
                }
            }
            let affordable = lots.min(u64::from(remaining / item.sale_lot)) as u32;
            return Some((affordable * item.sale_lot, lot_price));
        }
        if item.manufactured || (site == Site::Proxima && allocated.is_none()) {
            return None;
        }
        Some((
            item.depot_demand
                .min(allocated.unwrap_or(item.depot_demand))
                - stock,
            u64::from(item.credits_per_unit) * u64::from(item.sale_lot),
        ))
    }
    pub(crate) fn ask(&self, site: Site, id: &str) -> Option<(u32, u64)> {
        let a = self.manager(site)?.asks.get(id)?;
        let item = &self.catalog.items[id];
        let stock = self.raw(site, id);
        let unreserved = stock - self.reserved(site, id);
        let units = unreserved.min(stock.saturating_sub(a.reserve));
        let lot_price = price(item, &a.bands, stock);
        Some((
            if lot_price < u64::from(a.floor) * u64::from(item.sale_lot) {
                0
            } else {
                units / item.sale_lot * item.sale_lot
            },
            lot_price,
        ))
    }
    pub(crate) fn trade(&mut self, pilot: usize, action: &Action) -> Result<Fill, Failure> {
        use Failure::*;
        let (id, buy, limit) = match action {
            Action::Sell => ("ore", false, 0),
            Action::Trade(id) => (id.as_str(), false, 0),
            Action::SellAt {
                item,
                min_lot_credits,
            } => (item.as_str(), false, *min_lot_credits),
            Action::Buy {
                item,
                max_lot_credits,
            } => (item.as_str(), true, *max_lot_credits),
            _ => unreachable!(),
        };
        let p = &self.pilots[pilot];
        if !p.record.docked || p.record.place != crate::Place::Port {
            return Err(InvalidLocation);
        }
        let site = match p.record.system() {
            0 => Site::NewSol,
            1 => Site::Proxima,
            _ => return Err(InvalidLocation),
        };
        let item = &self.catalog.items[id];
        let units = item.sale_lot;
        let (remaining, credits) = if buy {
            self.ask(site, id)
        } else {
            self.bid(site, id)
        }
        .ok_or(InvalidLocation)?;
        if !buy && p.quantity(id) < units {
            return Err(InsufficientCargo);
        }
        if remaining < units {
            return Err(DemandChanged { remaining });
        }
        if (buy && credits > limit) || (!buy && credits < limit) {
            return Err(PriceChanged {
                lot_credits: credits,
            });
        }
        let available = p.record.credits;
        let wallet = self.manager(site).map(|m| self.funds(m));
        let (balance, cargo, station, stock) = if buy {
            if u64::from(units) * u64::from(item.volume)
                > u64::from(self.catalog.ships[&p.record.ship].cargo_volume)
                    .saturating_sub(p.volume(&self.catalog))
            {
                return Err(HoldFull);
            }
            (
                available.checked_sub(credits).ok_or(InsufficientCredits {
                    required: credits,
                    available,
                })?,
                p.quantity(id).checked_add(units).ok_or(StockOverflow)?,
                Some(wallet.unwrap().checked_add(credits).ok_or(CreditOverflow)?),
                self.raw(site, id) - units,
            )
        } else {
            (
                available.checked_add(credits).ok_or(CreditOverflow)?,
                p.quantity(id) - units,
                wallet.map(|n| n - credits),
                self.raw(site, id) + units,
            )
        };
        let p = &mut self.pilots[pilot].record;
        p.credits = balance;
        if cargo == 0 {
            p.cargo.remove(id);
        } else {
            p.cargo.insert(id.into(), cargo);
        }
        if let Some(cash) = station {
            self.industry.balances.insert(site, cash);
        }
        *self.raw_mut(site, id) = stock;
        self.dispatch(site);
        Ok(Fill {
            station: site,
            item: id.into(),
            units,
            credits,
            bought_by_pilot: buy,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Pilot, catalog::Catalog};
    fn loaded(credits: u64) -> World {
        let mut c = Catalog::bundled();
        c.stations.managers[0].credits = credits * 100;
        let mut w = World::with_catalog(vec![Pilot::new(0)], c);

        w.pilots[0].record.cargo.insert("ore".into(), 10);
        *w.field.get_mut("ore").unwrap() -= 10;
        w
    }
    #[test]
    fn local_fill_deltas_match_full_snapshots_across_stations() {
        let mut w = loaded(500);
        let mut baseline = w.stations();
        for (site, action) in [
            (Site::NewSol, Action::Sell),
            (Site::Proxima, Action::Trade("prism".into())),
            (Site::NewSol, Action::Trade("prism".into())),
        ] {
            w.pilots[0].record.profile_mut().system = u32::from(site == Site::Proxima);
            if let Action::Trade(item) = &action {
                let units = w.catalog.items[item].sale_lot;
                w.pilots[0].record.cargo.insert(item.clone(), units);
                *w.field.get_mut(item).unwrap() -= units;
            }
            let fill = w.trade(0, &action).unwrap();
            let current = w.stations();
            let expected = crate::station::changes(&baseline, &current);
            assert_eq!(w.update_station(&mut baseline, fill.station), expected);
            assert_eq!(baseline, current);
            assert_eq!(w.update_station(&mut baseline, site), serde_json::json!({}));
        }
    }

    #[test]
    fn station_never_overdraws_or_pays_a_stale_quote() {
        let mut w = loaded(19);
        assert_eq!(
            w.trade(0, &Action::Sell).unwrap_err(),
            Failure::DemandChanged { remaining: 0 }
        );
        assert_eq!(w.pilots[0].ore(), 10);
        let mut w = loaded(35);
        assert_eq!(w.trade(0, &Action::Sell).unwrap().credits, 2000);
        w.finish_facility();
        assert_eq!(w.bid(Site::NewSol, "ore"), Some((10, 1500)));
        w.pilots[0].record.cargo.insert("ore".into(), 10);
        *w.field.get_mut("ore").unwrap() -= 10;
        let before = w.stations();
        let order = Action::SellAt {
            item: "ore".into(),
            min_lot_credits: 1600,
        };
        assert_eq!(
            w.trade(0, &order).unwrap_err(),
            Failure::PriceChanged { lot_credits: 1500 }
        );
        assert_eq!(before, w.stations());
        assert_eq!(w.pilots[0].ore(), 10);
        assert_eq!(w.trade(0, &Action::Sell).unwrap().credits, 1500);
        assert_eq!(w.stations()["NewSol"]["credits_remaining"], 0);
    }

    #[test]
    fn kit_shortage_blocks_work_until_service_finishes() {
        let mut w = loaded(500);
        w.trade(0, &Action::Sell).unwrap();
        w.finish_facility();
        *w.field.get_mut("ore").unwrap() -= 10;
        w.pilots[0].record.cargo.insert("ore".into(), 10);
        w.trade(0, &Action::Sell).unwrap();
        w.finish_facility();
        assert_eq!(
            w.stations()["NewSol"]["facilities"]["repair_yard"]["status"],
            "needs_maintenance"
        );
        assert_eq!(w.bid(Site::NewSol, "ore").unwrap().0, 0);
        w.pilots[0].record.cargo.insert("ice".into(), 4);
        *w.field.get_mut("ice").unwrap() -= 4;
        w.trade(0, &Action::Trade("ice".into())).unwrap();
        while w.ask(Site::NewSol, "maintenance_kit").unwrap().0 == 0 {
            w.finish_facility();
        }
        let buy = |max_lot_credits: u64| Action::Buy {
            item: "maintenance_kit".into(),
            max_lot_credits: max_lot_credits * 100,
        };
        assert_eq!(
            w.trade(0, &buy(15)).unwrap_err(),
            Failure::PriceChanged { lot_credits: 1600 }
        );
        let mut baseline = w.stations();
        w.trade(0, &buy(16)).unwrap();
        let after = w.stations();
        let expected = crate::station::changes(&baseline, &after);
        assert_eq!(w.update_station(&mut baseline, Site::NewSol), expected);
        assert_eq!(baseline, after);
        assert_eq!(
            w.trade(0, &buy(16)).unwrap_err(),
            Failure::DemandChanged { remaining: 0 }
        );
        while !w.industry.completed.contains_key("station_maintenance") {
            w.finish_facility();
        }
        assert_eq!(
            w.stations()["NewSol"]["facilities"]["repair_yard"]["status"],
            "waiting_inputs"
        );
        w.audit_goods().unwrap();
    }
}
