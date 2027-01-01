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
                request_id: crate::store::test_key("travel"),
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
        s.db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON events WHEN new.id>=1060 AND new.id-new.span<1060 BEGIN SELECT RAISE(ABORT,'fault'); END;")?;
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
            request_id: crate::store::test_key(format!("slot-{i}")),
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

#[test]
fn scarce_ore_respects_sequence_across_rollback_and_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut reference = None;
    for waves in [false, true] {
        let path = dir.path().join(format!("mine-{waves}.sqlite"));
        let initial = Store::open(&path)?;
        initial.db.execute_batch("
                WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<399)
                INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;
                UPDATE pilots SET data=json_set(data,'$.docked',json('false'),'$.place','Field','$.org',(id/8)%4);
                UPDATE materials SET field=997 WHERE item='ore';
                UPDATE industry SET data=json_set(data,'$.frontier.surveys',json('{\"1\":[0]}'));
            ")?;
        drop(initial);
        let mut s = Store::open(&path)?;
        let orders: Vec<_> = (0..400)
            .rev()
            .map(|pilot| Batch {
                pilot,
                request_id: crate::store::test_key("mine"),
                actions: vec![if pilot % 4 < 2 {
                    Action::GatherTarget("ore".into())
                } else {
                    Action::Gather
                }],
            })
            .collect();
        let accepted = s.submit_group(0, &orders)?;
        let stream = Arc::new(Mutex::new(Vec::new()));
        let capture = stream.clone();
        s.on_results(move |events| capture.lock().unwrap().append(events));
        s.db.execute_batch("CREATE TRIGGER fail BEFORE UPDATE ON materials BEGIN SELECT RAISE(ABORT,'fault'); END;")?;
        assert!(s.advance_ordered(10000, waves).is_err());
        assert_eq!(s.world.field["ore"], 997);
        assert!(stream.lock().unwrap().is_empty());
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.advance_ordered(10000, waves)?;
        assert_eq!(s.world.pilots[201].ore(), 5);
        assert_eq!(s.world.pilots[200].ore(), 2);
        assert_eq!(s.world.pilots[199].ore(), 0);
        assert_eq!(s.world.field["ore"], 0);
        for offset in 0..400 {
            let event = wire::decode(&s.event(401 + offset)?.unwrap())?;
            let org = ((399 - offset) / 8) % 4;
            assert_eq!(event["pilot_state"]["org"], org);
            assert_eq!(event["observation"].get("discovery").is_some(), org == 1);
            assert_eq!(
                event["observation"]["remaining"]["ore"],
                (997 - 5 * (offset + 1)).max(0)
            );
        }
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance_ordered(20000, waves)?;
        assert_eq!(s.submit_group(20000, &orders)?, accepted);
        assert_eq!(s.world.pilots.iter().map(Pilot::ore).sum::<u32>(), 997);
        let history = (1..=s.cursor())
            .map(|id| s.event(id))
            .collect::<Result<Vec<_>>>()?;
        let result = (s.state(), history, stream.lock().unwrap().clone());
        if let Some(expected) = &reference {
            assert!(expected == &result);
        } else {
            reference = Some(result);
        }
    }
    Ok(())
}

#[test]
fn regional_awards_match_serial_skills_stocks_and_surveys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut reference = None;
    for waves in [false, true] {
        let path = dir.path().join(format!("belt-{waves}.sqlite"));
        let initial = Store::open(&path)?;
        initial.db.execute_batch("
                WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<299)
                INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;
                UPDATE pilots SET data=json_set(data,'$.docked',json('false'),'$.place','Field','$.profile.system',100,'$.org',id%3);
                UPDATE industry SET data=json_set(data,'$.frontier.surveys',json('{\"1\":[100]}'));
            ")?;
        drop(initial);
        let mut s = Store::open(&path)?;
        assert!(s.world.surveyed(1, 100));
        let orders: Vec<_> = (0..300)
            .map(|pilot| Batch {
                pilot,
                request_id: crate::store::test_key("belt"),
                actions: vec![Action::Gather],
            })
            .collect();
        s.submit_group(0, &orders)?;
        let at = s.due().unwrap();
        let stream = Arc::new(Mutex::new(Vec::new()));
        let capture = stream.clone();
        s.on_exchanges(move |_, intel| capture.lock().unwrap().extend(intel));
        s.advance_ordered(at, waves)?;
        assert!(s.world.pilots[0].record.profile.as_ref().unwrap().wear > 0);
        for id in 0..3 {
            let event = wire::decode(&s.event(301 + id)?.unwrap())?;
            assert_eq!(event["observation"].get("discovery").is_some(), id == 1);
        }
        let state = s.state();
        let history = (301..=s.cursor())
            .map(|i| s.event(i))
            .collect::<Result<Vec<_>>>()?;
        drop(s);
        let reopened = Store::open(&path)?;
        assert!(reopened.state() == state);
        let result = (state, history, stream.lock().unwrap().clone());
        if let Some(expected) = &reference {
            assert!(expected == &result);
        } else {
            reference = Some(result);
        }
    }
    Ok(())
}

// Isolate simulation and SQLite from SDK scheduling and real-time sleeps.
// Run in a fresh process per worker count so peak RSS includes pool setup.
#[test]
#[ignore = "10,000 pilots with full synchronous commits, Linux release benchmark"]
#[cfg(all(target_os = "linux", feature = "fleet-bench"))]
fn durable_navigation() -> Result<()> {
    replay(false)
}

#[test]
#[ignore = "10,000 miners with full synchronous commits, Linux release benchmark"]
#[cfg(all(target_os = "linux", feature = "fleet-bench"))]
fn durable_mining() -> Result<()> {
    replay(true)
}

#[cfg(all(target_os = "linux", feature = "fleet-bench"))]
fn replay(miners: bool) -> Result<()> {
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
    if miners {
        initial.db.execute_batch("
                UPDATE definitions SET catalog=json_set(catalog,'$.items.ore.field_stock',100000);
                UPDATE materials SET field=100000 WHERE item='ore';
                UPDATE pilots SET data=json_set(data,'$.profile.system',0,'$.docked',json('false'),'$.place','Field');
            ")?;
    }
    drop(initial);
    let mut store = Store::open(&path)?;
    for org in 0..100 {
        let orders: Vec<_> = (org * 100..org * 100 + 100)
            .map(|pilot| Batch {
                pilot,
                request_id: crate::store::test_key("flight"),
                actions: if miners {
                    vec![Action::Gather]
                } else {
                    vec![
                        Action::Undock,
                        Action::Fly(Place::FuelDepot),
                        Action::Fly(Place::Port),
                        Action::Dock,
                    ]
                },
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
        path.metadata().unwrap().len() + path.with_extension("sqlite-wal").metadata().unwrap().len()
    };
    let written = || counter("/proc/self/io", "write_bytes:");
    let before = (cpu(), written(), size());
    let start = Instant::now();
    store.advance_ordered(if miners { 20000 } else { 10000 }, workers != 0)?;
    let ms = start.elapsed().as_secs_f64() * 1000.;
    let (ticks, writes, growth) = (cpu() - before.0, written() - before.1, size() - before.2);
    let peak = counter("/proc/self/status", "VmHWM:");
    assert_eq!(store.cursor(), if miners { 30000 } else { 50000 });
    drop(store);
    let store = Store::open(&path)?;
    assert!(store.world.pilots.iter().all(|p| p.pending() == 0
        && !p.paused()
        && if miners {
            p.ore() == 10
        } else {
            p.record.docked
        }));
    let mut digest = Sha256::new();
    let mut first = 1.max(store.cursor() - schema::HISTORY + 1);
    while first <= store.cursor() {
        let page = store.replay_page(first)?;
        assert!(!page.is_empty());
        for packet in page {
            digest.update(packet);
            first += 1;
        }
    }
    digest.update(serde_json::to_vec(&store.state())?);
    println!(
        "{} {}",
        if miners { "mining" } else { "navigation" },
        json!({"workers":workers,"elapsed_ms":ms,"cpu_ticks":ticks,"write_bytes":writes,"growth":growth,"peak_kib":peak,"history":format!("{:x}",digest.finalize())})
    );
    Ok(())
}

#[test]
fn arrivals_that_can_trigger_hives_stay_on_the_writer() {
    let mut w = World::new(vec![Pilot::new(0)]);
    for action in [Action::Undock, Action::Fly(Place::Field)] {
        w.pilots[0].queue = [action].into();
        w.pilots[0].record.profile_mut().system = 0;
        assert!(independent(&w, &w.pilots[0]));
        w.pilots[0].record.profile_mut().system = 110;
        assert!(!independent(&w, &w.pilots[0]));
    }
}
