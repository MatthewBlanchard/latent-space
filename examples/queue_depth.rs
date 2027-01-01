//! Same 128 successful dock/undock completions, different amounts of queued work.
use agentic_space::{
    Action,
    store::{Batch, Store},
};
use anyhow::Result;
use std::time::Instant;
fn main() -> Result<()> {
    for depth in [128, 1024, 8192] {
        let dir = tempfile::tempdir_in("target")?;
        let path = dir.path().join("world.sqlite");
        let mut s = Store::open(&path)?;
        let actions: Vec<_> = [Action::Undock, Action::Dock]
            .into_iter()
            .cycle()
            .take(depth)
            .collect();
        for (n, b) in actions.chunks(256).enumerate() {
            s.submit(
                0,
                Batch {
                    pilot: 0,
                    request_id: agentic_space::store::request_id(n.to_string()),
                    actions: b.to_vec(),
                },
            )?;
        }
        let db = rusqlite::Connection::open(&path)?;
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        let first = s.cursor() + 1;
        let mut times = Vec::new();
        for i in 1..=128 {
            let t = Instant::now();
            s.advance(i * 1000)?;
            times.push(t.elapsed().as_micros());
        }
        times.sort();
        assert_eq!(s.cursor() + 1 - first, 128);
        let bytes: i64 = db.query_row(
            "SELECT sum(length(cast(data AS blob))) FROM events WHERE id>=?",
            [first],
            |r| r.get(0),
        )?;
        let wal = std::fs::metadata(path.with_extension("sqlite-wal"))?.len();
        let expected = s.state();
        assert_eq!(
            expected["pilots"][0]["queue"].as_array().unwrap().len(),
            depth - 128
        );
        assert_eq!(expected["pilots"][0]["docked"], true);
        drop(s);
        assert_eq!(Store::open(&path)?.state(), expected);
        println!(
            "depth {depth} elapsed {} us p95 {} us event payload {bytes} bytes WAL allocation {wal} bytes",
            times.iter().sum::<u128>(),
            times[121]
        );
    }
    Ok(())
}
