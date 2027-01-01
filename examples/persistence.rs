//! Compare the same 10,000-pilot save and input stream across storage versions.
mod fixture;
use agentic_space::{
    Action,
    store::{Batch, Store},
};
use std::time::Instant;
fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.sqlite");
    drop(fixture::pilots(&path, 10_000)?);
    let mut store = Store::open(&path)?;
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let active = if std::env::args().nth(1).as_deref() == Some("all") {
        10000
    } else {
        100
    };
    let start = Instant::now();
    let group = if std::env::args().any(|s| s == "grouped") {
        128
    } else {
        1
    };
    for start in (0..active).step_by(group) {
        let batches: Vec<_> = (start..(start + group).min(active))
            .map(|pilot| Batch {
                pilot,
                request_id: agentic_space::store::request_id("test"),
                actions: vec![Action::Undock],
            })
            .collect();
        let results = store.submit_group(0, &batches)?;
        assert!(
            results
                .iter()
                .all(|r| matches!(r, agentic_space::store::Submission::Accepted(_)))
        );
    }
    let submit = start.elapsed();
    store.advance(1000)?;
    let elapsed = start.elapsed();
    let wal = std::fs::metadata(path.with_extension("sqlite-wal"))?.len();
    println!(
        "{active} submissions {submit:?}, {active} completions {:?}, WAL file length {wal} bytes",
        elapsed - submit
    );
    let expected = store.state();
    assert_eq!(store.cursor(), 2 * active as i64);
    drop(store);
    let restored = Store::open(&path)?;
    assert_eq!(expected, restored.state());
    Ok(())
}
