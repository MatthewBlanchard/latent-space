//! Linux release workload. Each station has 50 sellers and 50 buyers from distinct Orgs.
use agentic_space::{
    Action,
    frontier::Command::*,
    store::{Batch, Store, Submission},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, params};
use std::{fs, time::Instant};

fn main() -> Result<()> {
    let paced = std::env::args().any(|s| s == "paced");
    let dir = tempfile::tempdir_in("target")?;
    let path = dir.path().join("industry.sqlite");
    drop(Store::open(&path)?);
    let mut db = Connection::open(&path)?;
    let tx = db.transaction()?;
    tx.execute(
        "UPDATE definitions SET catalog=json_set(catalog,'$.items.ore.field_stock',25000)",
        [],
    )?;
    tx.execute("UPDATE materials SET field=0 WHERE item='ore'", [])?;
    let template: String = tx.query_row("SELECT data FROM pilots WHERE id=0", [], |r| r.get(0))?;
    tx.execute("DELETE FROM pilots", [])?;
    {
        let mut seed=tx.prepare("INSERT INTO pilots(id,data) VALUES(?,json_set(?, '$.org', ?, '$.profile.system', ?, '$.credits', ?, '$.cargo', json(?)))")?;
        for id in 0..10000 {
            let buyer = id % 2 == 1;
            seed.execute(params![
                id,
                template,
                id / 200 * 2 + id % 2,
                id / 100,
                if buyer { 5100 } else { 0 },
                if buyer { "{}" } else { r#"{"ore":5}"# }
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
            .find_map(|line| line.strip_prefix(label))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let writes = || meter("/proc/self/io", "write_bytes:");
    let ticks = || {
        fs::read_to_string("/proc/self/stat")
            .unwrap()
            .split_whitespace()
            .skip(13)
            .take(2)
            .map(|s| s.parse::<u64>().unwrap())
            .sum::<u64>()
    };
    let hz = String::from_utf8(
        std::process::Command::new("getconf")
            .arg("CLK_TCK")
            .output()?
            .stdout,
    )?
    .trim()
    .parse::<f64>()?;
    let initial = size();
    // Keep request grouping independent of the host clock in storage comparisons.
    let shared = (std::env::var("REQUEST_IDS").as_deref() == Ok("shared"))
        .then(|| agentic_space::store::request_id("industrial"));
    let written = writes();
    let chars = meter("/proc/self/io", "wchar:");
    let cpu = ticks();
    let start = Instant::now();
    let mut admission = vec![];
    for group in 0..100 {
        let batches = (group * 100..group * 100 + 100)
            .map(|pilot| {
                let buy = pilot % 2 == 1;
                let limit = Limit {
                    item: "ore".into(),
                    units: 5,
                    price: 1000,
                    buy,
                };
                let commands = if buy {
                    vec![
                        limit,
                        Build("refine".into()),
                        WaitForIndustry,
                        Load {
                            item: "plate".into(),
                            units: 2,
                        },
                    ]
                } else {
                    vec![
                        Unload {
                            item: "ore".into(),
                            units: 5,
                        },
                        limit,
                        Collect,
                    ]
                };
                Batch {
                    pilot,
                    request_id: shared
                        .clone()
                        .unwrap_or_else(|| agentic_space::store::request_id("industrial")),
                    actions: commands
                        .into_iter()
                        .map(|a| Action::Frontier(Box::new(a)))
                        .collect(),
                }
            })
            .collect::<Vec<_>>();
        let t = Instant::now();
        let results = store.submit_group(if paced { group as u64 * 2 } else { 0 }, &batches)?;
        ensure!(results.iter().all(|s| matches!(s, Submission::Accepted(_))));
        admission.push(t.elapsed().as_secs_f64() * 1000.);
    }
    let mut batches = vec![];
    // Advance one logical timestamp at a time through production. Resource returns
    // after the last sale can be replayed in a single catch-up call.
    while let Some(at) = store.due().filter(|t| *t <= 101000) {
        let t = Instant::now();
        store.advance(at)?;
        batches.push(t.elapsed().as_secs_f64() * 1000.);
    }
    store.advance(230000)?;
    let wall = start.elapsed().as_secs_f64();
    let used = (ticks() - cpu) as f64 / hz;
    let stats = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        [95, 99].map(|p| v[(v.len() * p).div_ceil(100) - 1])
    };
    println!(
        "paced={paced} wall={wall:.3}s cpu={used:.3}s peak_KiB={} written={} write_chars={} growth={} admit_ms={:?} advance_ms={:?}",
        meter("/proc/self/status", "VmHWM:"),
        writes() - written,
        meter("/proc/self/io", "wchar:") - chars,
        size() - initial,
        stats(admission),
        stats(batches)
    );
    drop(store);
    let store = Store::open(&path)?;
    // Keep reconnect reads outside the measured simulation and write counters.
    let packed: i64 =
        Connection::open(&path)?
            .query_row("SELECT sum(length(data)) FROM events", [], |r| r.get(0))?;
    let start = Instant::now();
    let mut cursor = 0;
    let mut bytes = 0;
    while cursor < store.cursor() {
        let page = store.replay_page(cursor + 1)?;
        ensure!(!page.is_empty(), "missing replay at {cursor}");
        cursor += page.len() as i64;
        bytes += page.iter().map(Vec::len).sum::<usize>();
    }
    ensure!(cursor == store.cursor());
    println!(
        "replay packets={cursor} bytes={bytes} stored={packed} wall_ms={:.3}",
        start.elapsed().as_secs_f64() * 1000.
    );
    ensure!(store.due().is_none());
    let state = store.state();
    for (id, p) in state["pilots"].as_array().unwrap().iter().enumerate() {
        ensure!(
            p["pending"] == 0 && p["paused"] == false,
            "pilot {id} failed: {p}"
        );
        if id % 2 == 0 {
            ensure!(p["credits"] == 5000);
        } else {
            ensure!(p["profile"]["freight"]["plate"] == 2 && p["credits"] == 0);
        }
    }
    // Recovery splits the payout between the original field and regional
    // reserves. Account for the full payout and bonus after reopening.
    let recovery = &state["frontier"]["recovery"];
    ensure!(state["ore_balance"]["consumed"] == 25000);
    ensure!(state["ore_balance"]["circulating"] == 0);
    ensure!(recovery["pending"] == serde_json::json!({}));
    ensure!(recovery["paid"]["ore"] == 25000 && recovery["bonus"]["ore"] == 1250);
    ensure!(state["field_ore"] == recovery["field_returns"]["ore"]);
    let rules = agentic_space::catalog::Catalog::bundled().frontier.unwrap();
    let mut returned = state["field_ore"].as_i64().unwrap();
    for (site, stock) in state["frontier"]["reserves"].as_object().unwrap() {
        let [iron, specialty] = rules.initial_reserve(site.parse()?);
        ensure!(stock[1] == specialty);
        returned += stock[0].as_i64().unwrap() - i64::from(iron);
    }
    ensure!(
        returned == 26250,
        "unexpected total ore recovery {returned}"
    );
    println!(
        "PASS 5000 player fills, 5000 builds, 10000 plates shipped to holds, 26250 ore replenished including bonus, zero backlog"
    );
    Ok(())
}
