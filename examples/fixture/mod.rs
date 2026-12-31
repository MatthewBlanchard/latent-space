//! Seed a disposable benchmark using the live schema and starter pilot.
use agentic_space::store::Store;
use rusqlite::Connection;
use std::path::Path;

pub fn pilots(path: &Path, count: usize) -> anyhow::Result<Connection> {
    drop(Store::open(path)?);
    let count = i64::try_from(count)?;
    let db = Connection::open(path)?;
    db.execute("DELETE FROM pilots WHERE id >= ?", [count])?;
    db.execute("WITH RECURSIVE ids(i) AS (SELECT 2 WHERE ?1 > 2 UNION ALL SELECT i+1 FROM ids WHERE i+1 < ?1)
        INSERT INTO pilots SELECT i, data, NULL, NULL FROM ids JOIN pilots ON pilots.id=0", [count])?;
    Ok(db)
}
