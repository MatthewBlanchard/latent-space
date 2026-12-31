//! Passive WAL maintenance for a live shared world. Only the main writer
//! changes gameplay rows. Its FULL commit still syncs every acknowledgment.
use super::*;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::JoinHandle;

const PASSIVE_FRAMES: i64 = 12 * 1024 * 1024 / schema::PAGE_SIZE;

pub(super) struct Checkpoints {
    last: i64,
    wake: Option<SyncSender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Checkpoints {
    fn drop(&mut self) {
        self.wake.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Store {
    pub fn enable_checkpoints(&mut self) -> Result<()> {
        let Some(path) = self.db.path().filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        if self.checkpoints.is_some() {
            return Ok(());
        }
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.execute_batch("PRAGMA synchronous=FULL; PRAGMA busy_timeout=0;")?;
        let (tx, rx) = sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("wal-checkpoint".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    if let Err(e) = maintain(&db) {
                        eprintln!("WAL maintenance failed: {e}");
                    }
                }
            })?;
        self.checkpoints = Some(Checkpoints {
            last: self.cursor,
            wake: Some(tx),
            worker: Some(worker),
        });
        Ok(())
    }
}

impl Checkpoints {
    pub(super) fn committed(&mut self, cursor: i64) {
        if cursor - self.last >= 512 {
            self.last = cursor;
            // One pending notification covers every commit up to the next
            // sample. SQLite's normal auto-checkpoint remains the fallback.
            let _ = self.wake.as_ref().unwrap().try_send(());
        }
    }
}

fn maintain(db: &Connection) -> Result<()> {
    // NOOP reads counters without doing I/O on behalf of a checkpoint.
    let (busy, frames, done): (i64, i64, i64) =
        db.query_row("PRAGMA wal_checkpoint(NOOP)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    if busy == 0 && frames - done >= PASSIVE_FRAMES {
        db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkpoint_respects_pinned_readers_and_restarts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.sqlite");
        let mut store = Store::open(&path)?;
        store.enable_checkpoints()?;
        let reader = Connection::open(&path)?;
        reader.execute_batch("BEGIN; SELECT * FROM clock;")?;
        store.db.execute_batch(
            "PRAGMA wal_autocheckpoint=0;
            CREATE TABLE filler(data BLOB);
            INSERT INTO filler VALUES(zeroblob(15728640));",
        )?;
        let remaining = || {
            store.db.query_row("PRAGMA wal_checkpoint(NOOP)", [], |r| {
                Ok(r.get::<_, i64>(1)? - r.get::<_, i64>(2)?)
            })
        };
        assert!(remaining()? >= PASSIVE_FRAMES);
        store.checkpoints.as_mut().unwrap().committed(512);
        drop(store.checkpoints.take()); // Join the worker before observing its result.
        assert!(remaining()? >= PASSIVE_FRAMES);
        reader.execute_batch("ROLLBACK")?;
        drop(reader);
        store.enable_checkpoints()?;
        store.checkpoints.as_mut().unwrap().committed(1024);
        drop(store.checkpoints.take());
        assert_eq!(
            store
                .db
                .query_row("PRAGMA wal_checkpoint(NOOP)", [], |r| Ok(r
                    .get::<_, i64>(1)?
                    - r.get::<_, i64>(2)?))?,
            0
        );
        drop(store);
        assert_eq!(Store::open(path)?.cursor(), 0);
        Ok(())
    }
}
