//! Linux benchmark only. Run via tests/systems.py. Each system has its own
//! clock, scheduler, local pilot IDs, inventory, treasury, event log and WAL.
use agentic_space::{
    STARTER_TRIP,
    store::{Batch, Store, Submission},
};
use anyhow::{Result, ensure};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const ORGS: usize = 100;
const SIZE: usize = 100;
struct System {
    path: PathBuf,
    store: Store,
    orgs: Vec<usize>,
}

fn batch(local: usize, org: usize) -> Vec<Batch> {
    (0..SIZE)
        .map(|slot| Batch {
            pilot: local * SIZE + slot,
            request_id: agentic_space::store::request_id(format!("trip-{org}-{slot}")),
            actions: STARTER_TRIP.to_vec(),
        })
        .collect()
}

impl System {
    fn seed(path: PathBuf, orgs: Vec<usize>) -> Result<Self> {
        let count = orgs.len() * SIZE;
        drop(Store::open(&path)?);
        // Same one-trip resource and purchasing allowances as tests/world.mjs.
        let mut db = Connection::open(&path)?;
        let tx = db.transaction()?;
        let mut catalog: Value =
            serde_json::from_str(&tx.query_row("SELECT catalog FROM definitions", [], |r| {
                r.get::<_, String>(0)
            })?)?;
        let ore = &mut catalog["items"]["ore"];
        ore["field_stock"] = (count * 10).into();
        ore["depot_demand"] = (count * 10).into();
        let stations = &mut catalog["stations"];
        stations["facilities"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|f| f["id"] == "repair_yard")
            .unwrap()["funded_cycles"] = count.into();
        let manager = stations["managers"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|m| m["station"] == "NewSol")
            .unwrap();
        manager["bids"]["ore"]["target"] = (count * 10).into();
        manager["credits"] = (count * 2000).into();
        tx.execute("UPDATE definitions SET catalog=?", [catalog.to_string()])?;
        tx.execute(
            "UPDATE materials SET field=? WHERE item='ore'",
            [count as i64 * 10],
        )?;
        let template: String =
            tx.query_row("SELECT data FROM pilots WHERE id=0", [], |r| r.get(0))?;
        tx.execute("DELETE FROM pilots", [])?;
        {
            let mut insert =
                tx.prepare("INSERT INTO pilots(id,data) VALUES(?,json_set(?, '$.org', ?))")?;
            for id in 0..count {
                insert.execute(rusqlite::params![
                    id as i64,
                    template,
                    orgs[id / SIZE] as i64
                ])?;
            }
        }
        tx.commit()?;
        drop(db);
        let store = Store::open(&path)?;
        Ok(Self { path, store, orgs })
    }
    fn size(&self) -> u64 {
        fs::metadata(&self.path).unwrap().len()
            + fs::metadata(self.path.with_extension("sqlite-wal")).map_or(0, |m| m.len())
    }
    fn verify(&self, spacing: u64) -> Result<()> {
        let n = self.orgs.len() * SIZE;
        let state = self.store.state();
        ensure!(
            self.store.cursor() == 8 * n as i64
                && state["delivered"] == 10 * n
                && state["field_ore"] == 0
                && state["stations"]["NewSol"]["credits_remaining"] == 0,
            "incorrect settlement"
        );
        ensure!(
            self.store.due() == Some(64750 + self.orgs[0] as u64 * spacing),
            "unexpected facility deadline"
        );
        for (id, p) in state["pilots"].as_array().unwrap().iter().enumerate() {
            ensure!(
                p["org"] == self.orgs[id / SIZE]
                    && p["credits"] == 2000
                    && p["fuel"] == 1160
                    && p["pending"] == 0
                    && p["paused"] == false
                    && p["ore"] == 0
                    && p["docked"] == true
                    && p["place"] == "Port",
                "invalid final pilot {id}"
            );
        }
        let mut restored = Store::open(&self.path)?;
        ensure!(restored.state() == state, "restart mismatch");
        let replay = restored.submit_encoded(restored.now(), &batch(0, self.orgs[0]))?;
        ensure!(
            replay.iter().all(|r| matches!(r, Submission::Accepted(_)))
                && restored.state() == state,
            "retry changed state"
        );
        Ok(())
    }
}

#[derive(Default)]
struct Timings {
    submit: Vec<u64>,
    advance: Vec<u64>,
    late: Vec<u64>,
    system_late: Vec<(usize, u64)>,
}
fn run(shards: &mut [System], spacing: u64, live: bool, start: Instant) -> Result<Timings> {
    let mut times = Timings::default();
    // Merge local deadline heads only. A single owner serializes all mutations
    // inside each system. Submission order is independent of thread interleaving.
    let mut jobs = BinaryHeap::new();
    for (i, s) in shards.iter().enumerate() {
        for (local, &org) in s.orgs.iter().enumerate() {
            jobs.push(Reverse((org as u64 * spacing, org, i, local)));
        }
    }
    #[cfg(feature = "scheduler-bench")]
    if std::env::var_os("WORKER_TREE").is_some() {
        let mut tree = agentic_space::scheduler::WorkerTree::default();
        // All admissions precede the first undock. Facility work starts
        // after the trip horizon. Only pilot timers fire in this trace.
        while let Some(Reverse((at, org, i, local))) = jobs.pop() {
            if live {
                thread::sleep(
                    (start + Duration::from_millis(at)).saturating_duration_since(Instant::now()),
                );
            }
            let before = Instant::now();
            let replies = tree.with_store(i, &mut shards[i].store, |s| {
                s.submit_encoded(at, &batch(local, org))
            })?;
            ensure!(
                replies.iter().all(|r| matches!(r, Submission::Accepted(_))),
                "admission rejected"
            );
            times.submit.push(before.elapsed().as_micros() as u64);
        }
        while let Some((at, i)) = tree.head() {
            let deadline = start + Duration::from_millis(at);
            if live {
                thread::sleep(deadline.saturating_duration_since(Instant::now()));
            }
            let before = Instant::now();
            tree.with_store(i, &mut shards[i].store, |s| s.advance(at))?;
            times.advance.push(before.elapsed().as_micros() as u64);
            if live {
                let late = deadline.elapsed().as_micros() as u64;
                times.late.push(late);
                times.system_late.push((shards[i].orgs[0], late));
            }
        }
        return Ok(times);
    }
    while let Some(Reverse((at, org, i, local))) = jobs.pop() {
        let deadline = start + Duration::from_millis(at);
        if live {
            thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
        let first_org = shards[i].orgs[0];
        let store = &mut shards[i].store;
        let before = Instant::now();
        if org < ORGS {
            let idle = store.due().is_none();
            let replies = store.submit_encoded(at, &batch(local, org))?;
            ensure!(
                replies.iter().all(|r| matches!(r, Submission::Accepted(_))),
                "admission rejected"
            );
            times.submit.push(before.elapsed().as_micros() as u64);
            // All arrivals precede the first undock, so the head stays put.
            if !idle {
                continue;
            }
        } else {
            store.advance(at)?;
            times.advance.push(before.elapsed().as_micros() as u64);
            if live {
                let late = deadline.elapsed().as_micros() as u64;
                times.late.push(late);
                times.system_late.push((first_org, late));
            }
        }
        if let Some(due) = store
            .due()
            .filter(|t| *t <= 32_250 + (ORGS as u64 - 1) * spacing)
        {
            jobs.push(Reverse((due, ORGS, i, 0)));
        }
    }
    Ok(times)
}
fn proc_value(file: &str, key: &str) -> u64 {
    fs::read_to_string(file)
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}
fn cpu_ticks() -> u64 {
    fs::read_to_string("/proc/self/stat")
        .unwrap()
        .split_whitespace()
        .skip(13)
        .take(2)
        .map(|n| n.parse::<u64>().unwrap())
        .sum()
}
fn percentiles(mut values: Vec<u64>) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_unstable();
    json!(
        [50usize, 95, 99, 100].map(|p| values[(values.len() * p).div_ceil(100) - 1] as f64 / 1000.)
    )
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    ensure!(
        (6..=7).contains(&args.len()),
        "usage: systems NEW_DIRECTORY single|even|hot WORKERS burst|paced fast|live [round|dedicated]"
    );
    let dir = Path::new(&args[1]);
    let workers = args[3].parse::<usize>()?;
    let layout = match args[2].as_str() {
        "single" => vec![100],
        "even" => vec![13, 13, 13, 13, 12, 12, 12, 12],
        "hot" => vec![65, 5, 5, 5, 5, 5, 5, 5],
        _ => anyhow::bail!("unknown layout"),
    };
    ensure!(
        (1..=layout.len()).contains(&workers),
        "invalid worker count"
    );
    let spacing = match args[4].as_str() {
        "burst" => 0,
        "paced" => 10,
        _ => anyhow::bail!("unknown traffic"),
    };
    let live = match args[5].as_str() {
        "live" => true,
        "fast" => false,
        _ => anyhow::bail!("unknown clock"),
    };
    let policy = args.get(6).map(String::as_str).unwrap_or("round");
    ensure!(
        policy == "round" || (policy == "dedicated" && args[2] == "hot" && workers > 1),
        "dedicated requires hot layout and multiple workers"
    );
    // The first system assigned to worker zero after the hub under round-robin.
    let neighbor_org = (workers < layout.len()).then(|| layout[..workers].iter().sum::<usize>());
    fs::create_dir(dir)?;
    let mut groups: Vec<Vec<System>> = (0..workers).map(|_| vec![]).collect();
    let mut next = 0;
    for (id, n) in layout.into_iter().enumerate() {
        let orgs = (next..next + n).collect();
        next += n;
        let worker = if policy == "dedicated" && id > 0 {
            1 + (id - 1) % (workers - 1)
        } else {
            id % workers
        };
        groups[worker].push(System::seed(dir.join(format!("{id}.sqlite")), orgs)?);
    }
    assert_eq!(next, ORGS);
    let bytes = || proc_value("/proc/self/io", "write_bytes:");
    let size = |groups: &Vec<Vec<System>>| groups.iter().flatten().map(System::size).sum::<u64>();
    let initial = size(&groups);
    let written = bytes();
    let cpu = cpu_ticks();
    let start = Instant::now();
    let timings = thread::scope(|scope| {
        groups
            .iter_mut()
            .map(|group| scope.spawn(move || run(group, spacing, live, start)))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Result<Vec<_>>>()
    })?;
    let wall = start.elapsed().as_secs_f64();
    let ticks = cpu_ticks() - cpu;
    let writes = bytes() - written;
    let rss = proc_value("/proc/self/status", "VmHWM:");
    let growth = size(&groups) - initial;
    let mut all = Timings::default();
    for t in timings {
        all.submit.extend(t.submit);
        all.advance.extend(t.advance);
        all.late.extend(t.late);
        all.system_late.extend(t.system_late);
    }
    ensure!(all.submit.len() == ORGS, "missing org");
    for s in groups.iter().flatten() {
        s.verify(spacing)?;
    }
    // Each system has a unique first Org, stable across worker placements.
    let lateness = |first| {
        percentiles(
            all.system_late
                .iter()
                .filter_map(|&(id, t)| (id == first).then_some(t))
                .collect(),
        )
    };
    let hot = args[2] == "hot";
    println!(
        "{}",
        json!({
            "layout":args[2], "traffic":args[4], "workers":workers, "clock":args[5],
            "wall":wall, "cpu_ticks":ticks, "peak_kib":rss, "writes":writes, "growth":growth,
            "admit_ms":percentiles(all.submit), "advance_ms":percentiles(all.advance),
            "policy":policy, "late_ms":percentiles(all.late),
            "hub_ms":hot.then(|| lateness(0)), "neighbor_ms":neighbor_org.filter(|_| hot).map(lateness)
        })
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_local_ids_survive_independent_restarts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let first = dir.path().join("a.sqlite");
        let second = dir.path().join("b.sqlite");
        let mut a = System::seed(first.clone(), vec![0])?.store;
        let mut b = System::seed(second.clone(), vec![0])?.store;
        let request = || batch(0, 0).remove(0);
        let ack = a.submit(0, request())?;
        b.submit(500, request())?;
        a.advance(16_000)?;
        assert_eq!(a.state()["pilots"][0]["ore"], 5);
        assert_eq!(b.state()["pilots"][0]["ore"], 0);
        drop(a);
        let mut a = Store::open(&first)?;
        assert_eq!(a.submit(16_000, request())?, ack);
        a.advance(32_250)?;
        assert_eq!(a.state()["delivered"], 10);
        assert_eq!(b.state()["delivered"], 0);
        drop(b);
        let mut b = Store::open(&second)?;
        b.advance(32_250)?;
        assert_eq!(b.due(), Some(32_500));
        b.advance(32_750)?;
        assert_eq!(b.state()["delivered"], 10);
        assert_eq!(a.due(), Some(64_750));
        assert_eq!(b.due(), Some(65_250));
        Ok(())
    }
}
