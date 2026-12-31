//! Equal-time navigation waves. Workers borrow disjoint pilot queues and a
//! read-only galaxy. The writer keeps ownership of time, ordinals and SQLite.
use super::*;
use rayon::prelude::*;
use std::sync::OnceLock;

// Amortize header and observation encoding first. Only wake other cores
// when each can process a useful chunk of the same deadline.
pub(super) const MIN_BATCH: usize = 32;
const PARALLEL_THRESHOLD: usize = 192;

fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4);
        #[cfg(feature = "fleet-bench")]
        let n = std::env::var("AGENTIC_BENCH_WORKERS")
            .ok()
            .map_or(n, |v| v.parse::<usize>().unwrap_or(n).clamp(1, n));
        if n < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .thread_name(|i| format!("system-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

fn independent(p: &Pilot) -> bool {
    matches!(
        p.queue.front(),
        Some(Action::Fly(_) | Action::Dock | Action::Undock)
    ) && p.record.profile.as_ref().is_none_or(|v| v.target.is_none())
}

pub(super) fn ready(w: &World) -> bool {
    let Some((at, id)) = w.queue_head() else {
        return false;
    };
    // Facilities and frontier jobs have already been drained by the writer.
    if w.next_due_ms() != Some(at) || !independent(&w.pilots[id]) {
        return false;
    }
    #[cfg(not(feature = "scheduler-bench"))]
    {
        use std::cmp::Reverse;
        let Some(Reverse((last, _, _))) = w.due.iter().rev().nth(MIN_BATCH - 1) else {
            return false;
        };
        if *last != at {
            return false;
        }
    }
    true
}

type Job<'a> = ((u32, bool), usize, usize, &'a mut Pilot);

pub(super) struct Output {
    pub id: usize,
    pub moved: bool,
    pub event: Vec<u8>,
    pub private: Option<Vec<u8>>,
}
pub(super) fn run(
    w: &mut World,
    limit: usize,
    cursor: i64,
    streaming: bool,
) -> Result<Vec<Output>> {
    let at = w.queue_due().unwrap();
    w.now = at;
    let mut ids = Vec::with_capacity(limit);
    let mut observations = BTreeMap::new();
    // Stop at the first shared-state operation, even in the same system.
    while ids.len() < limit
        && let Some((due, id)) = w.queue_head()
    {
        let p = &w.pilots[id];
        if due != at || !independent(p) {
            break;
        }
        let system = p.record.system();
        let org = p.record.org;
        let key = (system, w.surveyed(org, system));
        if w.catalog.frontier.is_some() {
            observations
                .entry(key)
                .or_insert_with(|| wire::encode(&w.observation(system, org)));
        }
        ids.push((id, ids.len(), key));
        w.due.pop_last();
    }
    let catalog = &w.catalog;
    let galaxy = w.industry.frontier.as_deref();
    let mut prefix = wire::Record::new();
    prefix.typed("delivered", &w.delivered())?;
    prefix.typed("ore_balance", &w.ore_balance())?;
    prefix.typed("field_ore", &w.field["ore"])?;
    prefix.typed("field", &w.field)?;
    prefix.typed("depot", &w.depot)?;
    // Borrow only the due pilots. No scan, pilot copies or queue clones.
    ids.sort_unstable_by_key(|v| v.0);
    let mut tail = &mut w.pilots[..];
    let mut base = 0;
    let mut jobs = Vec::with_capacity(ids.len());
    for (id, index, key) in ids {
        let (_, rest) = tail.split_at_mut(id - base);
        let (pilot, rest) = rest.split_first_mut().unwrap();
        tail = rest;
        base = id + 1;
        jobs.push((key, index, id, pilot));
    }
    jobs.sort_unstable_by_key(|(key, index, ..)| (key.0, *index));
    let simulate = |job: Job<'_>| -> Result<(usize, Output)> {
        let ((system, surveyed), index, id, p) = job;
        p.deadline = None;
        let action = p.queue[0].clone();
        let action_id = p.record.queue_cursor;
        let outcome = p.navigate(&action, catalog, galaxy, at);
        p.finish_action(&outcome, false);
        let moved = outcome.is_ok();
        let receipt = crate::Receipt {
            action_id: Some(action_id),
            weapon: None,
            continuing: false,
            refuel: None,
            fill: None,
            at_ms: at,
            pilot: id,
            action: Some(action),
            outcome,
            moved: Default::default(),
        };
        let mut event = wire::Record::with_capacity(1024);
        event.typed("type", "result")?;
        event.typed("cursor", &(cursor + 1 + index as i64))?;
        event.append_fields(&prefix);
        if !p.record.docked
            && let Some(bytes) = observations.get(&(system, surveyed))
        {
            event.encoded("observation", &bytes[1..]);
        }
        let mut private = streaming.then(|| wire::Record::with_capacity(640));
        let bytes = event.typed("receipt", &receipt)?;
        if let Some(v) = &mut private {
            v.encoded("receipt", bytes);
        }
        let bytes = event.typed("pilot_state", &Store::view(p, catalog, at))?;
        if let Some(v) = &mut private {
            v.encoded("state", bytes);
        }
        Ok((
            index,
            Output {
                id,
                moved,
                event: event.finish(),
                private: private.map(wire::Record::finish),
            },
        ))
    };
    let mut results: Vec<_> = if jobs.len() >= PARALLEL_THRESHOLD
        && let Some(pool) = pool()
    {
        pool.install(|| {
            jobs.into_par_iter()
                .with_min_len(64)
                .map(simulate)
                .collect::<Result<Vec<_>>>()
        })?
    } else {
        jobs.into_iter().map(simulate).collect::<Result<Vec<_>>>()?
    };
    results.sort_unstable_by_key(|v| v.0);
    Ok(results.into_iter().map(|v| v.1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Place;
    use std::sync::{Arc, Mutex};

    #[test]
    fn parallel_history_matches_serial_after_rollback_and_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut reference = None;
        for waves in [false, true] {
            let path = dir.path().join(format!("{waves}.sqlite"));
            let initial = Store::open(&path)?;
            initial.db.execute_batch(
                "
                WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<599)
                INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;
                UPDATE pilots SET data=json_set(data,'$.profile.system',id%8,'$.org',id/100);
            ",
            )?;
            drop(initial);
            let mut s = Store::open(&path)?;
            let batches: Vec<_> = (0..600)
                .rev()
                .map(|pilot| Batch {
                    pilot,
                    request_id: "travel".into(),
                    actions: if pilot % 37 == 0 {
                        vec![Action::Dock]
                    } else if pilot % 43 == 0 {
                        vec![Action::Undock, Action::Jettison]
                    } else {
                        vec![
                            Action::Undock,
                            Action::Fly(Place::Field),
                            Action::Fly(Place::Port),
                            Action::Dock,
                        ]
                    },
                })
                .collect();
            let accepted = s.submit_group(0, &batches)?;
            assert!(
                accepted
                    .iter()
                    .all(|v| matches!(v, Submission::Accepted(_)))
            );
            let sensors = Arc::new(Mutex::new(Vec::new()));
            let monitor = sensors.clone();
            s.on_exchanges(move |_, updates| monitor.lock().unwrap().extend(updates));
            let stream = Arc::new(Mutex::new(Vec::new()));
            let capture = stream.clone();
            s.on_results(move |events| capture.lock().unwrap().append(events));
            s.db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON events WHEN new.id=1060 BEGIN SELECT RAISE(ABORT,'fault'); END;")?;
            assert!(s.advance_ordered(1000, waves).is_err());
            assert_eq!(s.cursor(), 600);
            assert!(stream.lock().unwrap().is_empty());
            assert!(sensors.lock().unwrap().is_empty());
            s.db.execute_batch("DROP TRIGGER fail")?;
            s.advance_ordered(1000, waves)?;
            drop(s);
            let mut s = Store::open(&path)?;
            let monitor = sensors.clone();
            s.on_exchanges(move |_, updates| monitor.lock().unwrap().extend(updates));
            let capture = stream.clone();
            s.on_results(move |events| capture.lock().unwrap().append(events));
            s.advance_ordered(25000, waves)?;
            let history = (1..=s.cursor())
                .map(|i| s.event(i))
                .collect::<Result<Vec<_>>>()?;
            let state = s.state();
            drop(s);
            let mut reopened = Store::open(&path)?;
            assert!(reopened.state() == state);
            assert_eq!(reopened.submit_group(25000, &batches)?, accepted);
            let result = (
                history,
                state,
                stream.lock().unwrap().clone(),
                sensors.lock().unwrap().clone(),
            );
            if let Some(expected) = &reference {
                assert!(expected == &result);
            } else {
                reference = Some(result);
            }
        }
        Ok(())
    }

    #[test]
    fn interleaved_admissions_keep_private_state_and_repeated_edits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("slot.sqlite");
        let initial = Store::open(&path)?;
        initial.db.execute_batch(
            "INSERT INTO pilots(id,data) SELECT 2,data FROM pilots WHERE id=0;
            UPDATE pilots SET data=json_set(data,'$.profile.system',3,'$.org',1) WHERE id=1;",
        )?;
        drop(initial);
        let mut store = Store::open(&path)?;
        let stream = Arc::new(Mutex::new(Vec::new()));
        let capture = stream.clone();
        store.on_results(move |events| capture.lock().unwrap().append(events));
        let orders: Vec<_> = [0, 1, 2, 0, 2]
            .into_iter()
            .enumerate()
            .map(|(i, pilot)| Batch {
                pilot,
                request_id: format!("slot-{i}"),
                actions: vec![Action::Undock],
            })
            .collect();
        store.submit_encoded(0, &orders)?;
        drop(store);
        let store = Store::open(&path)?;
        let entries = stream.lock().unwrap();
        assert_eq!(entries.len(), 5);
        for (i, (id, bytes, _, org)) in entries.iter().enumerate() {
            let decoded = wire::decode(bytes)?;
            assert_eq!(*org, usize::from(*id == 1));
            assert_eq!(decoded["state"]["org"], *org);
            assert_eq!(decoded["state"]["pending"], if i < 3 { 1 } else { 2 });
        }
        assert_eq!(store.world.pilots[0].pending(), 2);
        assert_eq!(store.world.pilots[2].pending(), 2);
        Ok(())
    }

    // Isolate simulation and SQLite from SDK scheduling and real-time sleeps.
    // Run in a fresh process per worker count so peak RSS includes pool setup.
    #[test]
    #[ignore = "10,000 pilots with full synchronous commits, Linux release benchmark"]
    #[cfg(all(target_os = "linux", feature = "fleet-bench"))]
    fn durable_navigation() -> Result<()> {
        use sha2::{Digest, Sha256};
        use std::{fs, time::Instant};
        fn counter(file: &str, key: &str) -> u64 {
            fs::read_to_string(file)
                .unwrap()
                .lines()
                .find_map(|s| s.strip_prefix(key))
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .parse()
                .unwrap()
        }
        fn cpu() -> u64 {
            fs::read_to_string("/proc/self/stat")
                .unwrap()
                .split_whitespace()
                .skip(13)
                .take(2)
                .map(|s| s.parse::<u64>().unwrap())
                .sum()
        }
        let workers = std::env::var("AGENTIC_BENCH_WORKERS")
            .unwrap_or("4".into())
            .parse::<usize>()?;
        let dir = tempfile::tempdir_in("target")?;
        let path = dir.path().join("flight.sqlite");
        let initial = Store::open(&path)?;
        initial.db.execute_batch(
            "
            WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<9999)
            INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;
            UPDATE pilots SET data=json_set(data,'$.profile.system',id%8,'$.org',id/100);
        ",
        )?;
        drop(initial);
        let mut store = Store::open(&path)?;
        for org in 0..100 {
            let orders: Vec<_> = (org * 100..org * 100 + 100)
                .map(|pilot| Batch {
                    pilot,
                    request_id: "flight".into(),
                    actions: vec![
                        Action::Undock,
                        Action::Fly(Place::FuelDepot),
                        Action::Fly(Place::Port),
                        Action::Dock,
                    ],
                })
                .collect();
            assert!(
                store
                    .submit_encoded(0, &orders)?
                    .iter()
                    .all(|v| matches!(v, Submission::Accepted(_)))
            );
        }
        let size = || {
            path.metadata().unwrap().len()
                + path.with_extension("sqlite-wal").metadata().unwrap().len()
        };
        let written = || counter("/proc/self/io", "write_bytes:");
        let before = (cpu(), written(), size());
        let start = Instant::now();
        store.advance_ordered(10000, workers != 0)?;
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let (ticks, writes, growth) = (cpu() - before.0, written() - before.1, size() - before.2);
        let peak = counter("/proc/self/status", "VmHWM:");
        assert_eq!(store.cursor(), 50000);
        drop(store);
        let store = Store::open(&path)?;
        assert!(
            store
                .world
                .pilots
                .iter()
                .all(|p| p.pending() == 0 && p.record.docked && !p.paused())
        );
        let mut digest = Sha256::new();
        let mut stmt = store.db.prepare("SELECT data FROM events ORDER BY id")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            digest.update(row.get_ref(0)?.as_blob()?);
        }
        digest.update(serde_json::to_vec(&store.state())?);
        println!(
            "navigation {}",
            json!({"workers":workers,"elapsed_ms":ms,"cpu_ticks":ticks,"write_bytes":writes,"growth":growth,"peak_kib":peak,"history":format!("{:x}",digest.finalize())})
        );
        Ok(())
    }
}
