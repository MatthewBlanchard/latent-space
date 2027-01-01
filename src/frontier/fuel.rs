//! Fuel stays in a ship tank, a local account, a depot or a sealed portable tank.
use super::*;

const PORTABLE: u32 = 200;

impl PilotRecord {
    pub(crate) fn tank_capacity(&self, ship: &Ship) -> u32 {
        if self.fitting() == "tanker" {
            ship.fuel_capacity
                .saturating_add((ship.cargo_volume / 2).saturating_mul(1200))
        } else {
            ship.fuel_capacity
        }
    }
    pub(crate) fn tank_space(&self, ship: &Ship) -> u32 {
        if self.fitting() == "tanker" {
            ship.cargo_volume / 2
        } else {
            0
        }
    }
    pub(crate) fn check_fill(&self, ship: &Ship, n: u32) -> Result<(), Failure> {
        if n > self.tank_capacity(ship).saturating_sub(self.fuel) {
            Err(Failure::FuelCapacityExceeded)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Depot {
    owner: Option<usize>,
    pub(super) stock: u32,
    capacity: u32,
    price: Option<u32>,
    credits: u64,
}
impl Depot {
    pub(super) fn npc(system: u32, price: u32) -> Self {
        let stock = if system == 0 { 3000000 } else { 3200 };
        Self {
            owner: None,
            stock,
            capacity: stock + 22400,
            price: Some(price),
            credits: 0,
        }
    }
    pub(super) fn public(&self) -> Value {
        json!({"stock":self.stock,"capacity":self.capacity,"price":self.price,"playerOwned":self.owner.is_some()})
    }
    pub(super) fn validate(&self, system: u32, r: &Rules, count: usize) -> bool {
        system < r.systems
            && self.stock <= self.capacity
            && self.price.is_none_or(|p| p > 0)
            && match self.owner {
                Some(id) => system >= r.core && id < count,
                None => system < r.core && self.price.is_some(),
            }
    }
    pub(super) fn updates(&self, w: &World, s: u32, out: &mut Vec<crate::store::ExchangeUpdate>) {
        out.push((None, format!("fuel/{s}"), self.public(), None));
        if let Some(id) = self.owner {
            out.push((
                Some(w.pilots[id].record.org),
                format!("fuelOwner/{s}"),
                json!({"pilot":id,"credits":self.credits}),
                None,
            ));
        }
    }
}

impl World {
    // Mutate a small copy and publish only after stock, price, tank and wallet checks.
    fn pump(&mut self, id: usize, cmd: &Command) -> Result<u64, Failure> {
        use Command::*;
        let p = &self.pilots[id].record;
        let s = p.system();
        require(
            p.docked && p.place == Place::FuelDepot,
            "dock at a fuel depot",
        )?;
        let mut d = self
            .galaxy()
            .unwrap()
            .depots
            .get(&s)
            .cloned()
            .unwrap_or_else(|| Depot::npc(s, self.catalog.fuel_price));
        let member = d
            .owner
            .is_some_and(|owner| self.pilots[owner].record.org == p.org);
        let p = &mut self.pilots[id].record;
        let mut paid = 0;
        match cmd {
            BuyFuel { units, max_price } => {
                let price = if member {
                    0
                } else {
                    d.price
                        .ok_or(Failure::Frontier("private fuel stock".into()))?
                };
                require(price <= *max_price, "fuel price changed")?;
                p.check_fill(&self.catalog.ships[&p.ship], *units)?;
                d.stock = d
                    .stock
                    .checked_sub(*units)
                    .ok_or(Failure::InsufficientStock {
                        item: "fuel".into(),
                        available: d.stock,
                    })?;
                paid = u64::from(*units) * u64::from(price);
                if d.owner.is_some() {
                    d.credits = d.credits.checked_add(paid).ok_or(Failure::CreditOverflow)?;
                }
                pay(p, paid)?;
                p.fuel += units;
            }
            SupplyFuel { units, min_price } => {
                require(
                    *units > 0 && *units <= d.capacity - d.stock,
                    "insufficient depot space",
                )?;
                require(
                    member || d.owner.is_none(),
                    "only the owning Org can stock this depot",
                )?;
                let price = if member { 0 } else { self.catalog.fuel_price };

                require(price >= *min_price, "fuel bid changed")?;
                let fuel = p.fuel.checked_sub(*units).ok_or(Failure::NoFuel)?;
                p.credits = p
                    .credits
                    .checked_add(u64::from(*units) * u64::from(price))
                    .ok_or(Failure::CreditOverflow)?;
                p.fuel = fuel;
                d.stock += units;
            }
            SetFuelPrice(price) => {
                require(
                    d.owner == Some(id) && price.is_none_or(|n| (1..=1_000_000).contains(&n)),
                    "invalid price or depot owner",
                )?;
                d.price = *price;
            }
            CollectFuel => {
                require(d.owner == Some(id), "only the depot owner can collect")?;
                p.credits = p
                    .credits
                    .checked_add(d.credits)
                    .ok_or(Failure::CreditOverflow)?;
                d.credits = 0;
            }
            _ => unreachable!(),
        }
        let g = self.industry.frontier.as_mut().unwrap();
        g.depots.insert(s, d);
        g.changed_depot = Some(s);
        Ok(paid)
    }
    pub(crate) fn fill_tank(&mut self, id: usize, units: u32) -> Result<u64, Failure> {
        if units == 0 {
            return Ok(0);
        }
        self.pump(
            id,
            &Command::BuyFuel {
                units,
                max_price: u32::MAX,
            },
        )
    }
    pub(super) fn fuel_command(&mut self, id: usize, cmd: &Command) -> Result<(), Failure> {
        use Command::*;
        match cmd {
            EstablishDepot => {
                let p = &mut self.pilots[id].record;
                let s = p.system();
                let g = self.industry.frontier.as_mut().unwrap();
                require(
                    !p.docked
                        && p.place == Place::Port
                        && s >= self.catalog.frontier.as_ref().unwrap().core
                        && !g.depots.contains_key(&s),
                    "requires a wild jump point without a depot",
                )?;
                take(
                    &mut p
                        .profile
                        .as_mut()
                        .ok_or(Failure::InsufficientCargo)?
                        .freight,
                    "depot_kit",
                    1,
                )?;
                g.depots.insert(
                    s,
                    Depot {
                        owner: Some(id),
                        stock: 0,
                        capacity: 1000000,
                        price: None,
                        credits: 0,
                    },
                );
                g.changed_depot = Some(s);
            }
            FillTanks(n) | EmptyTanks(n) => {
                require((1..=100000).contains(n), "invalid tank count")?;
                let fill = matches!(cmd, FillTanks(_));
                let (from, to) = if fill {
                    ("empty_tank", "fuel_tank")
                } else {
                    ("fuel_tank", "empty_tank")
                };
                let units = n * PORTABLE;
                let pilot = &self.pilots[id];
                let ship = &self.catalog.ships[&pilot.record.ship];
                let extra = self.catalog.items[to]
                    .volume
                    .saturating_sub(self.catalog.items[from].volume);
                if u64::from(*n) * u64::from(extra)
                    > u64::from(ship.cargo_volume).saturating_sub(pilot.volume(&self.catalog))
                {
                    return Err(Failure::HoldFull);
                }
                let p = &mut self.pilots[id].record;
                let fuel = if fill {
                    p.fuel.checked_sub(units).ok_or(Failure::NoFuel)?
                } else {
                    p.check_fill(ship, units)?;
                    p.fuel + units
                };
                take(&mut p.cargo, from, *n)?;
                *p.cargo.entry(to.into()).or_default() += n;
                p.fuel = fuel;
                // Account for each form in the manufactured-goods recovery audit.
                let g = self.industry.frontier.as_mut().unwrap();
                *g.destroyed.entry(from.into()).or_default() += u64::from(*n);
                *g.crafted.entry(to.into()).or_default() += u64::from(*n);
            }
            BuyFuel { units: 0, .. } => return Err(Failure::Frontier("invalid quantity".into())),
            _ => {
                self.pump(id, cmd)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::{Dock, Fly, Undock};
    use Command::*;

    fn act(w: &mut World, id: usize, actions: &[Action]) {
        w.submit(id, actions).unwrap();
        while let Some(r) = w.step() {
            assert!(r.outcome.is_ok(), "{r:?}");
            w.frontier_patch();
        }
    }
    fn cmd(c: Command) -> Action {
        Action::Frontier(Box::new(c))
    }
    fn load(item: &str, units: u32) -> Action {
        cmd(Load {
            item: item.into(),
            units,
        })
    }
    fn unload(item: &str, units: u32) -> Action {
        cmd(Unload {
            item: item.into(),
            units,
        })
    }

    #[test]
    fn emergency_travel_checks_freight_and_portable_tanks_but_allows_fittings() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let next = w.catalog.frontier.as_ref().unwrap().lanes(0)[0];
        let p = &mut w.pilots[0].record;
        p.docked = false;
        p.fuel = 9;
        p.profile_mut().fitted = Some("tanker".into());
        for item in ["plate", "fuel_tank", "empty_tank"] {
            let mut blocked = w.clone();
            let p = &mut blocked.pilots[0].record;
            if item == "plate" {
                p.profile_mut().freight.insert(item.into(), 1);
            } else {
                p.cargo.insert(item.into(), 1);
            }
            blocked.submit(0, &[cmd(Jump(next))]).unwrap();
            let r = blocked.step().unwrap();
            assert_eq!(r.outcome, Err(Failure::EmergencyHoldNotEmpty));
            let pilot = &blocked.pilots[0];
            assert!(pilot.paused());
            assert_eq!(
                (pilot.pending(), pilot.record.system(), pilot.record.fuel),
                (1, 0, 9)
            );
        }
        act(&mut w, 0, &[Fly(Place::FuelDepot)]);
        assert_eq!((w.now, w.pilots[0].record.fuel), (12500, 9));
    }

    #[test]
    fn emergency_wormhole_requires_survey_and_empty_hold() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let rules = w.catalog.frontier.as_ref().unwrap();
        let source = (rules.core..rules.systems)
            .find(|&s| rules.wormhole(s).is_some())
            .unwrap();
        let dest = rules.wormhole(source).unwrap();
        let p = &mut w.pilots[0].record;
        p.profile_mut().system = source;
        p.profile_mut().fitted = Some("scanner".into());
        p.docked = false;
        p.fuel = 1;
        assert_eq!(
            w.frontier_action(0, &Traverse),
            Err(Failure::InvalidLocation)
        );
        w.frontier_action(0, &Survey).unwrap();
        let mut loaded = w.clone();
        loaded.pilots[0].record.cargo.insert("ore".into(), 1);
        assert_eq!(
            loaded.frontier_action(0, &Traverse),
            Err(Failure::EmergencyHoldNotEmpty)
        );
        act(&mut w, 0, &[cmd(Traverse)]);
        assert_eq!(
            (w.now, w.pilots[0].record.system(), w.pilots[0].record.fuel),
            (150000, dest, 1)
        );
    }

    #[test]
    fn starter_can_jump_twelve_times_or_leave_fuel_for_the_pump() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let next = w.catalog.frontier.as_ref().unwrap().lanes(0)[0];
        act(&mut w, 0, &[Undock]);
        for i in 0..11 {
            act(&mut w, 0, &[cmd(Jump(if i % 2 == 0 { next } else { 0 }))]);
        }
        assert_eq!(w.pilots[0].record.fuel, 100);
        let mut last = w.clone();
        act(&mut last, 0, &[cmd(Jump(0))]);
        assert_eq!(last.pilots[0].record.fuel, 0);
        last.submit(0, &[cmd(Jump(next))]).unwrap();
        let before = last.now;
        last.step().unwrap().outcome.unwrap();
        assert_eq!(last.now - before, 150_000);
        assert_eq!(last.pilots[0].record.system(), next);
        assert_eq!(last.pilots[0].record.fuel, 0);
        act(&mut w, 0, &[Fly(Place::FuelDepot), Dock]);
        assert_eq!(w.pilots[0].record.fuel, 90);
        w.frontier_action(
            0,
            &SupplyFuel {
                units: 1,
                min_price: 1,
            },
        )
        .unwrap();
        assert_eq!(w.pilots[0].record.fuel, 89);
        assert_eq!(w.pilots[0].credits(), 1);
    }

    #[test]
    fn one_local_refinery_supplies_three_neighbors() {
        let mut w = World::new(vec![Pilot::new(0); 2]);
        let r = w.catalog.frontier.as_ref().unwrap();
        let lanes = r.lanes(0).to_vec();
        assert_eq!(lanes.len(), 3);
        // Two Longhauls, starting capital and assembly components. All ice is mined.
        for p in &mut w.pilots {
            p.record.ship = "longhaul".into();
            p.record.fuel = 4008;
            p.record.credits = 20000;
        }
        for _ in 0..2 {
            act(
                &mut w,
                1,
                &[
                    Undock,
                    Fly(Place::Field),
                    Action::GatherTarget("ice".into()),
                    Fly(Place::Port),
                    Dock,
                    unload("ice", 15),
                    Undock,
                    Fly(Place::FuelDepot),
                    Dock,
                    Action::Refuel,
                    Undock,
                    Fly(Place::Port),
                    Dock,
                ],
            );
        }
        let order = |buy| {
            cmd(Limit {
                item: "ice".into(),
                buy,
                units: 22,
                price: 600,
            })
        };
        act(&mut w, 0, &[order(true)]);
        act(&mut w, 1, &[order(false), cmd(Collect)]);
        let p = &mut w.pilots[0].record;
        p.profile_mut().freight = Stock::from([("plate".into(), 5), ("circuit".into(), 1)]);
        act(
            &mut w,
            0,
            &[
                unload("plate", 5),
                unload("circuit", 1),
                cmd(Build("tanker".into())),
                cmd(Build("empty_tank".into())),
                cmd(WaitForIndustry),
            ],
        );
        let mut plan = vec![cmd(Build("fuel".into())); 11];
        plan.push(cmd(WaitForIndustry));
        act(&mut w, 0, &plan);
        assert!(
            w.frontier_action(
                0,
                &Load {
                    item: "fuel".into(),
                    units: 1
                }
            )
            .is_err()
        );
        act(
            &mut w,
            0,
            &[
                cmd(Fit("tanker".into())),
                load("fuel", 17600),
                load("empty_tank", 2),
                cmd(FillTanks(2)),
            ],
        );
        assert_eq!(w.pilots[0].record.fuel, 21208);
        assert_eq!(w.pilots[0].volume(&w.catalog), 23);
        assert!(w.frontier_action(0, &Unfit).is_err());
        assert!(w.frontier_action(0, &Fit("laser".into())).is_err());
        assert!(
            w.pilots[0]
                .record
                .profile
                .as_ref()
                .unwrap()
                .freight
                .is_empty()
        );
        act(&mut w, 0, &[cmd(EmptyTanks(2)), Undock]);
        for s in lanes {
            act(
                &mut w,
                0,
                &[
                    cmd(Jump(s)),
                    Fly(Place::FuelDepot),
                    Dock,
                    cmd(SupplyFuel {
                        units: 5200,
                        min_price: 1,
                    }),
                    Undock,
                    Fly(Place::Port),
                    cmd(Jump(0)),
                ],
            );
            assert_eq!(w.galaxy().unwrap().depots[&s].stock, 8400);
        }
        // 17600 produced, 15600 delivered, 1104 burned (two jumps and two short flights per stop).
        assert_eq!(w.pilots[0].record.fuel, 4904);
        act(&mut w, 0, &[Dock, unload("fuel", 900), cmd(Unfit)]);
        assert_eq!(w.pilots[0].credits(), 20700);
        assert_eq!(w.pilots[0].record.cargo["empty_tank"], 2);
        assert_eq!(
            w.galaxy().unwrap().exchanges["0/Port"].accounts[&0].goods["fuel"],
            900
        );
        w.validate_frontier().unwrap();
        w.audit_goods().unwrap();
    }

    #[test]
    fn portable_tanks_cannot_duplicate_fuel_or_overfill() {
        let mut w = World::new(vec![Pilot::new(0)]);
        w.pilots[0].record.cargo = Stock::from([("empty_tank".into(), 2), ("ore".into(), 5)]);
        assert_eq!(w.frontier_action(0, &FillTanks(2)), Err(Failure::HoldFull));
        assert_eq!(w.pilots[0].record.fuel, 1200);
        w.frontier_action(0, &FillTanks(1)).unwrap();
        w.pilots[0].record.fuel = 1020;
        assert_eq!(
            w.frontier_action(0, &EmptyTanks(1)),
            Err(Failure::FuelCapacityExceeded)
        );
        assert_eq!(w.pilots[0].record.cargo["fuel_tank"], 1);
        w.pilots[0].record.docked = false;
        w.apply(0, &Fly(Place::Field)).unwrap();
        w.frontier_action(0, &EmptyTanks(1)).unwrap();
        assert_eq!(w.pilots[0].record.fuel, 1200);
        assert_eq!(w.pilots[0].record.cargo["empty_tank"], 2);
    }
    #[test]
    fn refining_at_source_saves_a_round_trip_for_the_same_delivery() {
        for raw in [false, true] {
            let mut w = World::new(vec![Pilot::new(0)]);
            let s = w.catalog.frontier.as_ref().unwrap().lanes(0)[0];
            let p = &mut w.pilots[0].record;
            p.ship = "longhaul".into();
            p.fuel = 3000;
            p.credits = 20000;
            act(&mut w, 0, &[cmd(Collect)]);
            let account = w
                .industry
                .frontier
                .as_mut()
                .unwrap()
                .exchanges
                .get_mut("0/Port")
                .unwrap()
                .accounts
                .get_mut(&0)
                .unwrap();
            account.goods = Stock::from([
                ("ice".into(), 20),
                ("tanker".into(), 1),
                ("fuel".into(), 400),
            ])
            .into();
            if raw {
                // Give destination refining every advantage, including a reserve at home.
                for trip in 0..2 {
                    act(
                        &mut w,
                        0,
                        &[
                            load("ice", 10),
                            Undock,
                            cmd(Jump(s)),
                            Dock,
                            unload("ice", 10),
                        ],
                    );
                    if trip == 0 {
                        act(
                            &mut w,
                            0,
                            &[
                                Undock,
                                cmd(Jump(0)),
                                Dock,
                                load("fuel", 400),
                                load("tanker", 1),
                            ],
                        );
                    }
                }
                act(&mut w, 0, &[unload("tanker", 1)]);
            }
            let mut plan = vec![cmd(Build("fuel".into())); 10];
            plan.extend([
                cmd(WaitForIndustry),
                cmd(Fit("tanker".into())),
                load("fuel", 16000),
                Undock,
            ]);
            if !raw {
                plan.push(cmd(Jump(s)));
            }
            plan.extend([
                Fly(Place::FuelDepot),
                Dock,
                cmd(SupplyFuel {
                    units: 15400,
                    min_price: 1,
                }),
                Undock,
                Fly(Place::Port),
                cmd(Jump(0)),
                Dock,
                cmd(Unfit),
            ]);
            act(&mut w, 0, &plan);
            assert_eq!(w.galaxy().unwrap().depots[&s].stock, 18600);
            assert_eq!(w.pilots[0].credits(), 34400);
            let reserve = w.galaxy().unwrap().exchanges["0/Port"].accounts[&0]
                .goods
                .get("fuel")
                .copied()
                .unwrap_or(0);
            assert_eq!(
                w.pilots[0].record.fuel + reserve,
                if raw { 3298 } else { 3632 }
            );
        }
    }

    #[test]
    fn private_stock_and_price_limits_are_atomic() {
        let mut w = World::new(vec![Pilot::new(0); 2]);
        let s = w.catalog.frontier.as_ref().unwrap().core;
        for (i, p) in w.pilots.iter_mut().enumerate() {
            p.record.profile_mut().system = s;
            p.record.org = i;
            p.record.place = Place::FuelDepot;
            p.record.credits = 1000;
            p.record.fuel = 1;
        }
        w.industry.frontier.as_mut().unwrap().depots.insert(
            s,
            Depot {
                owner: Some(0),
                stock: 1,
                capacity: 10,
                price: None,
                credits: 0,
            },
        );
        let buy = |units, max_price| BuyFuel { units, max_price };
        assert!(w.frontier_action(1, &buy(1, 10)).is_err());
        assert!(
            w.frontier_action(
                1,
                &SupplyFuel {
                    units: 1,
                    min_price: 0
                }
            )
            .is_err()
        );
        assert!(w.frontier_action(1, &SetFuelPrice(Some(1))).is_err());
        w.frontier_action(0, &SetFuelPrice(Some(3))).unwrap();
        assert!(w.frontier_action(1, &buy(1, 2)).is_err());
        assert!(w.refuel(1).is_err());
        assert_eq!(w.pilots[1].credits(), 1000);
        assert_eq!(w.pilots[1].record.fuel, 1);
        assert_eq!(w.galaxy().unwrap().depots[&s].stock, 1);
        assert_eq!(w.galaxy().unwrap().depots[&s].credits, 0);
        let transfer: Action = serde_json::from_value(
            json!({"Transfer":{"to":1,"items":[{"item":"fuel","quantity":1}]}}),
        )
        .unwrap();
        assert_eq!(
            w.move_items(0, &transfer, transfer.lines().unwrap()),
            Err(Failure::InvalidRecipient)
        );
        w.pilots[1].record.org = w.pilots[0].record.org;
        act(&mut w, 0, &[transfer]);
        assert_eq!(w.pilots[0].record.fuel, 0);
        assert_eq!(w.pilots[1].record.fuel, 2);
    }
}
