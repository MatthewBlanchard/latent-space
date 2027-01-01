//! Ten pilots in each of 1,000 mining systems and a neighboring import station. Time advances only at
//! admission and checkpoint boundaries. All trades and jobs are durable.
use agentic_space::{
    Action, Place,
    frontier::Command,
    store::{Batch, Store, Submission},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use std::{fs, time::Instant};
fn f(c: Command) -> Action {
    Action::Frontier(Box::new(c))
}
fn order(k: &str, n: u32, price: u32, buy: bool) -> Action {
    f(Command::Limit {
        item: k.into(),
        units: n,
        price: price * 100,
        buy,
    })
}
fn unload(k: &str, n: u32) -> Action {
    f(Command::Unload {
        item: k.into(),
        units: n,
    })
}
fn main() -> Result<()> {
    use Action::*;
    use Command::*;
    let paced = std::env::args().any(|a| a == "paced");
    let tmp = tempfile::tempdir_in("target")?;
    let path = tmp.path().join("world.sqlite");
    drop(Store::open(&path)?);
    let mut db = Connection::open(&path)?;
    let tx = db.transaction()?;
    let template: String = tx.query_row("SELECT data FROM pilots WHERE id=0", [], |r| r.get(0))?;
    // Expand the policed region for 1,000 independent adjacent trade routes.
    let mut rules = agentic_space::catalog::Catalog::bundled().frontier.unwrap();
    rules.systems = 8000;
    rules.core = 7999;
    tx.execute("UPDATE definitions SET catalog=json_set(catalog,'$.frontier.systems',?,'$.frontier.core',?)",params![rules.systems,rules.core])?;
    let mut used = std::collections::BTreeSet::new();
    let routes = (1..rules.core)
        .filter(|&s| rules.has_belt(s))
        .filter_map(|s| {
            let dest = rules
                .lanes(s)
                .iter()
                .copied()
                .find(|&d| d < rules.core && !rules.has_belt(d) && used.insert(d))?;
            Some((s, dest))
        })
        .take(1000)
        .collect::<Vec<_>>();
    ensure!(routes.len() == 1000);
    tx.execute("DELETE FROM pilots", [])?;
    {
        let mut stmt=tx.prepare("INSERT INTO pilots(id,data,due_ms,ordinal) VALUES(?,json_set(?, '$.org', ?, '$.profile.system', ?, '$.credits',10000, '$.profile.fitted','scanner'),NULL,NULL)")?;
        for id in 0..10000 {
            stmt.execute(params![
                id as i64,
                template,
                (id / 100) as i64,
                routes[id / 10].0
            ])?;
        }
    }
    tx.commit()?;
    drop(db);
    let mut store = Store::open(&path)?;
    let size = || {
        fs::metadata(&path).unwrap().len()
            + fs::metadata(path.with_extension("sqlite-wal"))
                .unwrap()
                .len()
    };
    let meter = |file: &str, label: &str| {
        fs::read_to_string(file)
            .unwrap()
            .lines()
            .find_map(|l| l.strip_prefix(label))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let writes = || meter("/proc/self/io", "write_bytes:");
    let cpu = || {
        fs::read_to_string("/proc/self/stat")
            .unwrap()
            .split_whitespace()
            .skip(13)
            .take(2)
            .map(|s| s.parse::<u64>().unwrap())
            .sum::<u64>() as f64
            / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64
    };
    let start = (size(), writes(), cpu(), Instant::now());
    let mut latency = vec![];
    let mut advances = vec![];
    for (at, roles, actions) in [
        (
            0,
            0..4,
            vec![
                Undock,
                Fly(Place::Field),
                GatherTarget("ore".into()),
                Fly(Place::Port),
                Dock,
                unload("ore", 5),
                order("ore", 5, 5, false),
                f(Collect),
                Undock,
                Fly(Place::FuelDepot),
                Dock,
                Refuel,
                Undock,
                Fly(Place::Shipyard),
                Dock,
                f(RepairWear),
                Undock,
                Fly(Place::Port),
                Dock,
            ],
        ),
        (
            50000,
            4..8,
            vec![
                order("ore", 5, 5, true),
                f(Build("refine".into())),
                f(WaitForIndustry),
                order("plate", 2, 14, false),
            ],
        ),
        (
            70000,
            8..10,
            vec![
                order("plate", 2, 14, true),
                f(Load {
                    item: "plate".into(),
                    units: 2,
                }),
                Undock,
                f(Jump(0)),
                Dock,
                unload("plate", 2),
                order("plate", 2, 16, false),
                f(Collect),
                Undock,
                Fly(Place::FuelDepot),
                Dock,
                Refuel,
            ],
        ),
        (100000, 0..8, vec![f(Collect)]),
    ] {
        let t = Instant::now();
        store.advance(at)?;
        advances.push(t.elapsed().as_millis());
        for org in 0..100 {
            let batches = (org * 100..org * 100 + 100)
                .filter(|i| roles.contains(&(i % 10)))
                .map(|pilot| Batch {
                    pilot,
                    request_id: agentic_space::store::request_id(format!("loop-{at}")),
                    actions: actions
                        .iter()
                        .map(|a| {
                            if matches!(a,Frontier(c) if matches!(**c,Jump(_))) {
                                f(Jump(routes[pilot / 10].1))
                            } else {
                                a.clone()
                            }
                        })
                        .collect(),
                })
                .collect::<Vec<_>>();
            let t = Instant::now();
            let replies =
                store.submit_group(at + if paced { org as u64 * 2 } else { 0 }, &batches)?;
            ensure!(replies.iter().all(|r| matches!(r, Submission::Accepted(_))));
            latency.push(t.elapsed().as_secs_f64() * 1000.);
        }
    }
    let t = Instant::now();
    store.advance(240000)?;
    advances.push(t.elapsed().as_millis());
    let wall = start.3.elapsed().as_secs_f64();
    latency.sort_by(f64::total_cmp);
    println!(
        "paced={paced} wall={wall:.3} cpu={:.3} rss_KiB={} writes={} growth={} admission_p95_p99_ms={:?} advance_ms={advances:?}",
        cpu() - start.2,
        meter("/proc/self/status", "VmHWM:"),
        writes() - start.1,
        size() - start.0,
        [latency[379], latency[395]]
    );
    drop(store);
    let store = Store::open(&path)?;
    ensure!(store.due().is_none());
    let state = store.state();
    let mut profit = [0i64; 3];
    for (i, p) in state["pilots"].as_array().unwrap().iter().enumerate() {
        ensure!(p["pending"] == 0 && p["paused"] == false, "pilot {i}: {p}");
        let net = p["credits"].as_i64().unwrap() - 10000;
        ensure!(net > 0, "unprofitable pilot {i}: {p}");
        profit[i % 10 / 4] += net;
    }
    ensure!(state["ore_balance"]["consumed"] == 20000);
    let recovery = &state["frontier"]["recovery"];
    ensure!(recovery["pending"] == serde_json::json!({}));
    ensure!(recovery["paid"]["ore"] == 20000 && recovery["bonus"]["ore"] == 1000);
    let mut remaining = 0i64;
    for (site, stock) in state["frontier"]["reserves"].as_object().unwrap() {
        let [iron, specialty] = rules.initial_reserve(site.parse()?);
        remaining += stock[0].as_i64().unwrap() - i64::from(iron);
        ensure!(stock[1] == specialty);
    }
    ensure!(
        remaining == -40000 + 21000,
        "unexpected net ore change {remaining}"
    );
    println!(
        "PASS 4000 trips, 4000 builds, 2000 hauls, 0 backlog, profit_cents={profit:?} ore={}",
        state["ore_balance"]
    );
    Ok(())
}
