//! Linux process write counters. Compare a single active pilot per fleet with a fleet that splits up.
//! Start from compacted, identical records. Hold the clock fixed during admission.
mod fixture;
use agentic_space::{
    Action,
    store::{Batch, Store, Submission, request_id},
};
use anyhow::Context;
use std::time::Instant;
fn writes() -> anyhow::Result<u64> {
    Ok(std::fs::read_to_string("/proc/self/io")?
        .lines()
        .find_map(|line| line.strip_prefix("wchar: "))
        .context("missing Linux wchar counter")?
        .parse()?)
}
fn main() -> anyhow::Result<()> {
    // Step 37 visits every pilot once per fleet in the rotating case.
    for spread in [false, true] {
        let dir = tempfile::tempdir_in("target")?;
        let path = dir.path().join("scatter.sqlite");
        let db = fixture::pilots(&path, 10000)?;
        db.execute("UPDATE pilots SET data=json_set(data,'$.org',id/100)", [])?;
        let mut store = Store::open(&path)?;
        let id = request_id("initial");
        let start: Vec<_> = (0..10000)
            .map(|pilot| Batch {
                pilot,
                request_id: id.clone(),
                actions: vec![Action::Undock],
            })
            .collect();
        store.submit_encoded(0, &start)?;
        store.advance(1000)?;
        assert_eq!(store.cursor(), 20000);
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        let mut times = Vec::new();
        let before = writes()?;
        for step in 0..100 {
            let key = request_id(step);
            for org in 0..100 {
                let pilot = org * 100 + if spread { (step * 37) % 100 } else { 0 };
                let b = Batch {
                    pilot,
                    request_id: key.clone(),
                    actions: vec![Action::Dock],
                };
                let t = Instant::now();
                let result = store.submit(1000, b)?;
                times.push(t.elapsed().as_micros());
                assert!(matches!(result, Submission::Accepted(_)));
            }
        }
        let written = writes()? - before;
        assert_eq!(store.cursor(), 30000);
        let rows: i64 = db.query_row("SELECT count(*) FROM pilots", [], |r| r.get(0))?;
        times.sort_unstable();
        let expected = store.state();
        drop(store);
        assert_eq!(expected, Store::open(&path)?.state());
        println!(
            "spread={spread} rows={rows} total_us={} p95_us={} p99_us={} wchar={written}",
            times.iter().sum::<u128>(),
            times[9499],
            times[9899]
        );
    }
    Ok(())
}
