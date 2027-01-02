//! Simulation-time scenarios. Costs and ore deliveries are exogenous in the
//! controller fixture. The exchange, workshops, escrow and scheduler are real.
use super::*;
use Command::*;

const KEY: &str = "0/Port";
fn port(w: &World) -> &Exchange {
    &w.galaxy().unwrap().exchanges[KEY]
}
fn act(w: &mut World, id: usize, c: Command) {
    w.frontier_action(id, &c).unwrap();
    w.frontier_patch();
}
fn advance(w: &mut World, to: u64) {
    while w.frontier_due().is_some_and(|at| at <= to) {
        w.complete_job();
        w.frontier_patch();
    }
    w.now = to;
}
fn amount(s: &Stock, k: &str) -> u32 {
    s.get(k).copied().unwrap_or(0)
}
fn offer(k: &str, n: u32, p: u32, buy: bool) -> Command {
    Limit {
        item: k.into(),
        units: n,
        price: p,
        buy,
    }
}

#[test]
fn hidden_inventory_is_not_a_price_signal() {
    let mut w = World::new(vec![Pilot::new(0); 2]);
    act(&mut w, 0, Collect);
    let mut other = w.clone();
    let g = other.industry.frontier.as_mut().unwrap();
    g.regional_ore += 100000;
    g.exchanges
        .get_mut(KEY)
        .unwrap()
        .accounts
        .get_mut(&0)
        .unwrap()
        .goods
        .insert("ore".into(), 100000);
    for world in [&mut w, &mut other] {
        world.industry.frontier.as_mut().unwrap().activate(KEY, 0);
        advance(world, 60000);
    }
    assert_eq!(json!(port(&w).district), json!(port(&other).district));
    assert_eq!(json!(port(&w).orders), json!(port(&other).orders));
}

#[test]
fn founder_levy_is_funded_split_safe_and_permissioned() {
    let mut w = World::new(vec![Pilot::new(0); 3]);
    for p in &mut w.pilots {
        p.record.profile_mut().system = 123;
        p.record.credits = 10000;
    }
    w.pilots[0].record.docked = false;
    let founder = &mut w.pilots[0].record;
    founder.ship = "burrower".into();
    founder.credits += 2000;
    founder
        .profile_mut()
        .freight
        .extend([("plate".into(), 8), ("circuit".into(), 4)]);
    act(&mut w, 0, EstablishStation);
    w.pilots[0].record.docked = true;
    for c in [CollectLevy, InvestStation(20), SetMarketLevy(500)] {
        assert!(w.frontier_action(1, &c).is_err());
    }
    assert!(w.frontier_action(0, &SetMarketLevy(1001)).is_err());
    act(&mut w, 0, SetMarketLevy(500));
    act(&mut w, 0, InvestStation(5000));
    w.pilots[1]
        .record
        .profile_mut()
        .freight
        .insert("parts".into(), 20);
    act(
        &mut w,
        1,
        Unload {
            item: "parts".into(),
            units: 20,
        },
    );
    act(&mut w, 2, offer("parts", 20, 101, true));
    for _ in 0..20 {
        act(&mut w, 1, offer("parts", 1, 100, false));
    }
    act(&mut w, 1, Collect);
    act(&mut w, 0, CollectLevy);
    act(&mut w, 0, CollectLevy);
    assert_eq!(
        w.pilots.iter().map(Pilot::credits).collect::<Vec<_>>(),
        [5101, 11919, 7980]
    );
    advance(&mut w, 60000);
    let x = &w.galaxy().unwrap().exchanges["123/Port"];
    assert!(x.orders.iter().any(|o| o.civic));
    assert!(x.district.as_ref().unwrap().balanced());
    w.validate_frontier().unwrap();
}

#[test]
fn a_shortage_bids_more_and_one_print_cannot_set_the_market() {
    let w = World::new(vec![Pilot::new(0)]);
    let r = w.catalog.frontier.as_ref().unwrap();
    let mut e = Economy::new(None, 25000);
    let mut stock = Stock::from([("plate".into(), 12)]);
    e.quote(r, 0, &stock, 1);
    let full = e.bids["plate"];
    stock.clear();
    e.quote(r, 0, &stock, 1);
    let scarce = e.bids["plate"];
    assert!(scarce > full);
    let old = e.prices["ore"];
    e.observe("ore", 100_000_000, 1);
    e.quote(r, 0, &stock, 1);
    assert!(e.prices["ore"] <= old * 102 / 100);
    e.incoming("plate", 12);
    e.quote(r, 0, &stock, 1);
    assert!(e.bids["plate"] < scarce);
}

// Four different controllers. No order for idle inventory. In a supply
// embargo production uses private reserves before any external ore arrives.
fn scenario(days: u64, seed: u64, visits: bool) {
    let mut w = World::new(vec![Pilot::new(0); 4]);
    for i in 0..4 {
        w.pilots[i].record.credits = 100000;
        w.pilots[i].record.org = i;
        act(&mut w, i, Collect);
    }
    let mut rng = seed;
    let mut mined = [0u64; 4];
    let (mut skipped, mut deferred, mut cancelled, mut built, mut restarts) = (0, 0, 0, 0, 0);
    let mut high = 0;
    let mut volumes = [0; 4];
    let mut day_start = [0; 4];
    let mut private_used = 0;
    let mut previous = 0;
    let mut max_orders = 0;
    let mut sold = 0;
    let mut min_cash = u64::MAX;
    let mut price_range = (u32::MAX, 0);
    for t in 0..days * 1440 {
        let phase = ((t % 1440) / 360) as usize;
        let embargo = phase == 1;
        let glut = phase == 2;
        let now = t * 60_000;
        advance(&mut w, now);
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        let top = port(&w)
            .orders
            .iter()
            .filter(|o| o.buy && o.item == "ore")
            .map(|o| o.price)
            .max()
            .unwrap_or(0);
        for id in 0..4 {
            let inventory = amount(&port(&w).accounts[&id].goods, "ore");
            let threshold = [85, 145, 210, 0][id] + ((rng >> (id * 8)) % 31) as u32;
            let buffer = [5, 30, 80, 50][id];
            let want = match id {
                0 => top >= threshold && inventory <= buffer,
                1 => inventory < buffer || (top >= threshold && inventory < buffer + 10),
                2 => inventory < buffer || (glut && inventory < buffer + 40),
                _ => inventory < buffer,
            };
            if want && !embargo && (glut || (rng >> (16 + id)) % 3 != 0) {
                let n = if glut { 10 } else { 5 };
                let g = w.industry.frontier.as_mut().unwrap();
                g.regional_ore += u64::from(n);
                mined[id] += u64::from(n);
                let a = g
                    .exchanges
                    .get_mut(KEY)
                    .unwrap()
                    .accounts
                    .get_mut(&id)
                    .unwrap();
                *a.goods.entry("ore".into()).or_default() += n;
            } else {
                skipped += 1;
            }
            let n = amount(&port(&w).accounts[&id].goods, "ore");
            if id == 3 {
                // Vertically integrated pilot never lists raw material.
                // Retain plates for a private construction reserve, sell
                // only surplus to an actual bid covering the conversion.
                let plates = amount(&port(&w).accounts[&id].goods, "plate");
                if n >= 5 && plates < 32 && w.pilots[id].credits() >= 100 {
                    act(&mut w, id, Build("refine".into()));
                    private_used += 5;
                    built += 1;
                }
                if plates > 12
                    && let Some(price) = port(&w)
                        .orders
                        .iter()
                        .filter(|o| o.buy && o.item == "plate" && o.price >= 350 && o.units >= 2)
                        .map(|o| o.price)
                        .max()
                {
                    act(&mut w, id, offer("plate", 2, price, false));
                }
            } else {
                let pending = port(&w)
                    .orders
                    .iter()
                    .find(|o| o.owner == Some(id))
                    .map(|o| o.id);
                if let Some(order) = pending {
                    if t % 13 == 0 {
                        act(&mut w, id, Cancel(order));
                        cancelled += 1;
                    }
                } else if n >= 5
                    && (id == 0 || n > buffer || embargo)
                    && (top >= threshold || id == 2 && glut)
                {
                    act(&mut w, id, offer("ore", 5, threshold, false));
                } else if n > 0 {
                    deferred += 1;
                }
            }
            if port(&w).accounts[&id].credits > 0 {
                act(&mut w, id, Collect);
            }
        }
        // A visiting customer provides activity even during the embargo.
        if visits {
            w.industry.frontier.as_mut().unwrap().activate(KEY, now);
        }
        advance(&mut w, now + 60_000);
        let x = port(&w);
        let d = x.district.as_ref().unwrap();
        assert!(d.balanced() && x.valid_procurement());
        let p = d.economy.prices.get("ore").copied().unwrap_or(200);
        price_range = (price_range.0.min(p), price_range.1.max(p));
        min_cash = min_cash.min(d.treasury);
        max_orders = max_orders.max(x.orders.len());
        let escrow = x
            .orders
            .iter()
            .filter(|o| !o.buy && o.item == "ore")
            .map(|o| u64::from(o.units))
            .sum::<u64>();
        let held = x
            .accounts
            .values()
            .map(|a| u64::from(amount(&a.goods, "ore")))
            .sum::<u64>();
        high = high.max(held);
        let total = mined.iter().sum::<u64>();
        sold = total - held - escrow - private_used;
        volumes[phase] += sold - previous;
        previous = sold;
        let pipeline = w
            .galaxy()
            .unwrap()
            .jobs
            .values()
            .flatten()
            .map(|j| match j {
                Job::Supply { recipe, .. } | Job::Produce { recipe, .. } if recipe == "refine" => 5,
                Job::Freight { item, units, .. } if item == "ore" => u64::from(*units),
                _ => 0,
            })
            .sum::<u64>();
        assert_eq!(
            held + escrow + pipeline + u64::from(amount(&x.supplies, "ore")),
            w.ore_balance().circulating
        );
        assert!(held <= 300 && escrow <= 15 && x.orders.len() < 40 && pipeline <= 100);
        if t % 1440 == 1439 {
            let normal = volumes[0] - day_start[0];
            let recovery = volumes[3] - day_start[3];
            assert!(
                normal > 0 && recovery * 2 >= normal,
                "trade failed to recover on day {}: normal={normal}, recovery={recovery}",
                t / 1440 + 1
            );
            day_start = volumes;
            w.validate_frontier().unwrap();
            restarts += 1;
            let g = w.industry.frontier.as_mut().unwrap();
            **g = serde_json::from_slice(&serde_json::to_vec(&**g).unwrap()).unwrap();
            w.validate_frontier().unwrap();
        }
    }
    println!(
        "days={days} seed={seed} visits={visits} mined={mined:?} sold={sold} private_used={private_used} skipped={skipped} deferred={deferred} cancelled={cancelled} builds={built} peak_held={high} peak_orders={max_orders} ore_prices={price_range:?} sales_by_phase={volumes:?} lowest_cash={min_cash} reloads={restarts}"
    );
    assert!(private_used > 0 && deferred > 0 && skipped > 0 && cancelled > 0);
    assert!(volumes[0] > 0 && volumes[2] > 0 && volumes[3] > 0);
    assert!(sold < mined.iter().sum());
}

#[test]
fn inventory_and_supply_shocks() {
    scenario(2, 314159, true);
    scenario(2, 314159, false);
}

#[test]
#[ignore = "30 days, three deterministic supply paths"]
fn station_month() {
    for seed in [7, 314159, 99173] {
        scenario(30, seed, true);
        scenario(30, seed, false);
    }
}

#[test]
fn surplus_is_physical_and_sale_proceeds_reach_the_port() {
    let mut w = World::new(vec![Pilot::new(0)]);
    w.pilots[0].record.credits = 100000;
    act(&mut w, 0, Collect);
    let g = w.industry.frontier.as_mut().unwrap();
    g.exchanges
        .get_mut(KEY)
        .unwrap()
        .supplies
        .insert("parts".into(), 40);
    act(&mut w, 0, offer("parts", 2, 1000, true));
    advance(&mut w, 60000);
    let x = port(&w);
    assert_eq!(x.accounts[&0].goods["parts"], 2);
    assert_eq!(x.district.as_ref().unwrap().economy.residents, 6);
    let ask = x
        .orders
        .iter()
        .find(|o| o.civic && !o.buy && o.item == "parts")
        .unwrap();
    assert_eq!(ask.units, 4);
    let price = ask.price;
    act(&mut w, 0, offer("parts", 1, price, true));
    let x = port(&w);
    assert_eq!(x.accounts[&0].goods["parts"], 3);
    assert_eq!(w.pilots[0].credits() + u64::from(price), 98000);
    assert!(x.district.as_ref().unwrap().balanced());
    assert_eq!(x.supplies["parts"] + 3 + 6 + 3, 40);
    w.validate_frontier().unwrap();
}

#[test]
fn migration_moves_savings_and_respects_housing() {
    let mut w = World::new(vec![Pilot::new(0)]);
    let r = w.catalog.frontier.as_ref().unwrap();
    let dest = r.lanes(0)[0];
    let peer = format!("{dest}/Port");
    let g = w.industry.frontier.as_mut().unwrap();
    let mut local = Exchange::seed(r, 0);
    let d = local.district.as_mut().unwrap();
    d.economy.reviews = 8;
    d.economy.welfare = 10;
    d.economy.household_cash = 120;
    d.treasury -= 120;
    g.exchanges.insert(KEY.into(), local);
    let mut next = Exchange::seed(r, dest);
    next.district.as_mut().unwrap().economy.housing = 7;
    g.exchanges.insert(peer.clone(), next);
    for _ in 0..2 {
        g.migrate(KEY, r.lanes(0));
    }
    let a = g.exchanges[KEY].district.as_ref().unwrap();
    let b = g.exchanges[&peer].district.as_ref().unwrap();
    assert_eq!((a.economy.residents, b.economy.residents), (5, 7));
    assert_eq!(
        (a.economy.household_cash, b.economy.household_cash),
        (100, 20)
    );
    assert!(a.balanced() && b.balanced());
}

#[test]
fn an_idle_contractor_exhausts_reserves_and_can_reenter() {
    let mut w = World::new(vec![Pilot::new(0)]);
    act(&mut w, 0, Collect);
    let g = w.industry.frontier.as_mut().unwrap();
    let r = w.catalog.frontier.as_ref().unwrap();
    let x = g.exchanges.get_mut(KEY).unwrap();
    x.supplies.clear();
    x.supplies.insert("ore".into(), 10);
    x.forecast(r, 0, 0, 0);
    assert!(x.contract(r, "refine"));
    let d = x.district.as_mut().unwrap();
    let e = &mut d.economy;
    let mut cash = d.treasury;
    for _ in 0..100 {
        e.households(&mut cash, 0, 0, 1);
    }
    d.treasury = cash;
    assert!(d.balanced());
    assert_eq!(d.economy.firms["refine"].failures, 1);
    assert!(x.contract(r, "refine"));
    assert!(x.district.as_ref().unwrap().balanced());
}
