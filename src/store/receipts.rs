//! A retry key carries its immutable creation time, independent of simulation speed.
//! The inclusive deletion watermark and deletion commit together. Even if the
//! host clock moves backwards, a pruned key can never become a new submission.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

pub const WINDOW_MS: u64 = 15 * 60 * 1000;
const FUTURE_SKEW_MS: u64 = 30_000;
const CHUNK: usize = 512;

pub fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Generate once, then keep the entire returned string for retries.
pub fn request_id(label: impl std::fmt::Display) -> String {
    format!("{:012x}:{label}", wall_ms())
}

#[derive(Clone, Copy)]
pub(super) struct Window {
    pub now: u64,
    pub floor: u64,
}

impl Window {
    fn cutoff(self) -> u64 {
        self.floor.max(self.now.saturating_sub(WINDOW_MS))
    }
    pub fn check(self, id: &str) -> Result<(), &'static str> {
        let t = timestamp(id).ok_or("invalid_request_id")?;
        if t <= self.cutoff() {
            return Err("receipt_expired");
        }
        if t > self.now.max(self.floor.saturating_add(WINDOW_MS)) + FUTURE_SKEW_MS {
            return Err("request_in_future");
        }
        Ok(())
    }
}

fn hex(s: &str) -> bool {
    s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn timestamp(id: &str) -> Option<u64> {
    let (prefix, tail) = id.split_at_checked(12)?;
    if !hex(prefix)
        || id.len() > 128
        || !(tail.len() == 32 && hex(tail)
            || tail.strip_prefix(':').is_some_and(|s| !s.trim().is_empty()))
    {
        return None;
    }
    u64::from_str_radix(prefix, 16).ok()
}

// Both key shapes sort by creation time. The marker separates named keys
// from the SDK's 128-bit suffix, even for NULs and non-ASCII labels.
pub(super) fn key(id: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(23);
    let t = timestamp(id).expect("validated receipt key");
    out.extend_from_slice(&t.to_be_bytes()[2..]);
    if let Some(name) = id[12..].strip_prefix(':') {
        out.push(1);
        out.extend_from_slice(name.as_bytes());
    } else {
        out.push(0);
        out.extend_from_slice(&u128::from_str_radix(&id[12..], 16).unwrap().to_be_bytes());
    }
    out
}

// SQLite compares integer aliases separately from literal blob keys. Only
// intern a fresh fleet key. A later fleet must keep using an existing literal.
// The cache lives for one transaction, including recovery from a staged burst.
pub(super) struct Keys {
    shared: bool,
    mapped: bool,
    cached: Option<rusqlite::types::Value>,
}

impl Keys {
    pub fn new(db: &Connection, batches: &[Batch]) -> Result<Self> {
        let shared = batches.len() >= 32
            && batches
                .iter()
                .all(|b| b.request_id == batches[0].request_id);
        let mapped = db
            .prepare_cached("SELECT 1 FROM receipt_keys LIMIT 1")?
            .exists([])?;
        Ok(Self {
            shared,
            mapped,
            cached: None,
        })
    }

    pub fn intern(&mut self, db: &Connection, key: Vec<u8>) -> Result<rusqlite::types::Value> {
        use rusqlite::types::Value::{Blob, Integer};
        if let Some(value) = &self.cached {
            return Ok(value.clone());
        }
        let id = if self.mapped {
            db.prepare_cached("SELECT id FROM receipt_keys WHERE request_id=?")?
                .query_row([&key], |r| r.get::<_, i64>(0))
                .optional()?
        } else {
            None
        };
        let value = if let Some(id) = id {
            Integer(id)
        } else if self.shared
            && !db
                .prepare_cached("SELECT 1 FROM receipts WHERE key_id=? LIMIT 1")?
                .exists([&key])?
        {
            db.prepare_cached("INSERT INTO receipt_keys(request_id) VALUES(?)")?
                .execute([key])?;
            Integer(db.last_insert_rowid())
        } else {
            Blob(key)
        };
        if self.shared {
            self.cached = Some(value.clone());
        }
        Ok(value)
    }
}

// One range probe can rule out every pre-existing receipt in a fresh
// fleet. Both key formats begin with the same six big-endian time bytes.
// Callers must separately exclude duplicate pilots inside the transaction.
pub(super) fn may_exist(db: &Connection, batches: &[Batch]) -> Result<bool> {
    if batches.len() < 32 {
        return Ok(true);
    }
    let first = &batches[0];
    if batches.iter().all(|b| b.request_id == first.request_id) {
        if timestamp(&first.request_id).is_none() {
            return Ok(true);
        }
        let (lo, hi) = batches
            .iter()
            .fold((first.pilot, first.pilot), |(lo, hi), b| {
                (lo.min(b.pilot), hi.max(b.pilot))
            });
        let Ok(hi) = i64::try_from(hi) else {
            return Ok(true);
        };
        return Ok(db
            .prepare_cached(
                "SELECT 1 FROM receipts WHERE key_id=coalesce((SELECT id FROM receipt_keys WHERE request_id=?1),?1) AND pilot BETWEEN ? AND ? LIMIT 1",
            )?
            .exists(params![key(&first.request_id), lo as i64, hi])?);
    }
    let mut earliest = u64::MAX;
    for batch in batches {
        let Some(created) = timestamp(&batch.request_id) else {
            return Ok(true);
        };
        earliest = earliest.min(created);
    }
    Ok(db
        .prepare_cached("SELECT 1 FROM receipts WHERE key_id >= ?1 UNION ALL SELECT 1 FROM receipt_keys WHERE request_id >= ?1 LIMIT 1")?
        .exists([&earliest.to_be_bytes()[2..]])?)
}

impl Store {
    pub(super) fn window(&self) -> Window {
        Window {
            now: (self.receipt_clock)(),
            floor: self.receipt_floor,
        }
    }

    // One short transaction per chunk. Skip the write entirely on idle worlds.
    pub fn expire_receipts(&mut self) -> Result<bool> {
        let cutoff = self.window().cutoff();
        let upper = (cutoff + 1).to_be_bytes();
        let limit = &upper[2..];
        if !self
            .db
            .prepare_cached("SELECT 1 FROM receipts WHERE key_id >= x'' AND key_id < ?1 UNION ALL SELECT 1 FROM receipt_keys WHERE request_id < ?1 LIMIT 1")?
            .exists([limit])?
        {
            return Ok(false);
        }
        let tx = self.db.transaction()?;
        // Bound the combined cleanup across both key representations.
        let raw = tx.execute(
            "DELETE FROM receipts WHERE (key_id,pilot) IN
             (SELECT key_id,pilot FROM receipts WHERE key_id>=x'' AND key_id<? ORDER BY key_id,pilot LIMIT ?)",
            params![limit,CHUNK as i64],
        )?;
        let n = raw
            + tx.execute(
                "DELETE FROM receipts WHERE (key_id,pilot) IN
            (SELECT r.key_id,r.pilot FROM receipt_keys k CROSS JOIN receipts r ON r.key_id=k.id
             WHERE k.request_id < ? ORDER BY k.request_id,r.pilot LIMIT ?)",
                params![limit, (CHUNK - raw) as i64],
            )?;
        ensure!(tx.execute("UPDATE clock SET receipt_floor=? WHERE id=1 AND receipt_floor<=? AND NOT EXISTS(SELECT 1 FROM admission_log)", params![i64::try_from(cutoff)?, i64::try_from(cutoff)?])? == 1,"stale receipt cleanup");
        tx.commit()?;
        self.receipt_floor = cutoff;
        self.plans = Default::default();
        Ok(n == CHUNK)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TRIP;
    const START: u64 = 1_800_000_000_000;
    fn batch(pilot: usize) -> Batch {
        Batch {
            pilot,
            request_id: format!("{START:012x}:mine"),
            actions: TRIP.to_vec(),
        }
    }

    #[test]
    fn range_probe_checks_the_earliest_timestamp_in_either_key_format() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        s.receipt_clock = || START;
        let mut requests: Vec<_> = (0..32).map(batch).collect();
        for b in &mut requests {
            b.request_id = format!("{:012x}{:032x}", START + 1, b.pilot);
        }
        let mut earlier = batch(0);
        earlier.request_id = format!("{START:012x}{:032x}", 7);
        s.submit(0, earlier)?;
        assert!(!may_exist(&s.db, &requests)?);
        requests[17].request_id = format!("{START:012x}:named");
        assert!(may_exist(&s.db, &requests)?);
        requests[17].request_id = format!("{:012x}{:032x}", START - 1, 8);
        assert!(may_exist(&s.db, &requests)?);
        requests[17].request_id = "malformed".into();
        assert!(may_exist(&s.db, &requests)?);
        Ok(())
    }

    #[test]
    fn exact_boundary_clock_rollback_and_queue_lifetime() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("expiry.db");
        let mut s = Store::open(&path)?;
        s.receipt_clock = || START;
        let ack = s.submit(0, batch(0))?;
        let edit = || Edit {
            pilot: 0,
            request_id: format!("{START:012x}:pause"),
            revision: 1,
            change: Change::Pause,
        };
        let paused = s.edit_queue(0, edit())?;
        assert!(paused.get("error").is_none());
        s.receipt_clock = || START + WINDOW_MS - 1;
        assert_eq!(s.submit(0, batch(0))?, ack);
        assert_eq!(s.edit_queue(0, edit())?, paused);
        assert!(!s.expire_receipts()?);
        s.receipt_clock = || START + WINDOW_MS;
        assert_eq!(
            s.submit(0, batch(0))?,
            Submission::Invalid("receipt_expired")
        );
        assert_eq!(s.edit_queue(0, edit())?["error"], "receipt_expired");
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE UPDATE ON clock BEGIN SELECT RAISE(ABORT,'fail'); END;")?;
        assert!(s.expire_receipts().is_err());
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM receipts", [], |r| r.get::<_, i64>(0))?,
            2
        );
        s.db.execute_batch("DROP TRIGGER fail")?;
        assert!(!s.expire_receipts()?);
        assert!(!s.db.prepare("SELECT 1 FROM receipts")?.exists([])?);
        assert!(!s.db.prepare("SELECT 1 FROM receipt_keys")?.exists([])?);
        assert!(s.db.prepare("SELECT 1 FROM receipt_plans")?.exists([])?);
        let state = s.state();
        drop(s);
        let mut s = Store::open(&path)?;
        s.receipt_clock = || START;
        assert_eq!(
            s.submit(0, batch(0))?,
            Submission::Invalid("receipt_expired")
        );
        assert_eq!(s.edit_queue(0, edit())?["error"], "receipt_expired");
        assert_eq!(s.state(), state);
        s.receipt_clock = || START + WINDOW_MS;
        let resumed = s.edit_queue(
            0,
            Edit {
                request_id: format!("{:012x}:resume", START + WINDOW_MS),
                revision: 2,
                change: Change::Resume,
                ..edit()
            },
        )?;
        assert!(resumed.get("error").is_none());
        s.advance(40000)?;
        assert!(!s.db.prepare("SELECT 1 FROM receipt_plans")?.exists([])?);
        assert_eq!(s.world.delivered(), 10);
        Ok(())
    }

    #[test]
    fn shared_key_survives_partial_expiry_and_crosses_request_shapes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("shared.sqlite");
        let seed = Store::open(&path)?;
        seed.db.execute_batch(
            "WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<513)
             INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;",
        )?;
        drop(seed);
        let mut s = Store::open(&path)?;
        s.receipt_clock = || START;
        let fleet: Vec<_> = (0..CHUNK).map(batch).collect();
        let replies = s.submit_encoded(0, &fleet)?;
        assert!(replies.iter().all(|r| matches!(r, Submission::Accepted(_))));
        let last = s.submit_encoded(0, &[batch(CHUNK)])?;
        let single = Batch {
            request_id: format!("{START:012x}:single"),
            ..batch(0)
        };
        s.submit(0, single)?;
        assert_eq!(s.cursor(), (CHUNK + 2) as i64);
        drop(s);
        let mut s = Store::open(&path)?;
        s.receipt_clock = || START;
        assert_eq!(s.submit_encoded(0, &fleet[..1])?, replies[..1]);
        assert_eq!(s.submit_encoded(0, &[batch(CHUNK)])?, last);
        assert_eq!(s.cursor(), (CHUNK + 2) as i64);
        s.receipt_clock = || START + WINDOW_MS;
        assert!(s.expire_receipts()?);
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM receipts", [], |r| r.get::<_, i64>(0))?,
            2
        );
        assert!(s.db.prepare("SELECT 1 FROM receipt_keys")?.exists([])?);
        assert!(!s.expire_receipts()?);
        assert!(!s.db.prepare("SELECT 1 FROM receipt_keys")?.exists([])?);
        s.receipt_clock = || START;
        assert_eq!(
            s.submit(0, batch(CHUNK))?,
            Submission::Invalid("receipt_expired")
        );
        Ok(())
    }

    #[test]
    fn bounds_cleanup_and_never_reissues_old_keys() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        s.receipt_clock = || START;
        for id in [
            "bare".to_string(),
            format!("{START:012x}:"),
            format!("{:012x}:later", START + FUTURE_SKEW_MS + 1),
        ] {
            assert!(matches!(
                s.submit(
                    0,
                    Batch {
                        request_id: id,
                        ..batch(0)
                    }
                )?,
                Submission::Invalid(_)
            ));
        }
        assert_eq!(s.cursor(), 0);
        let edit = || Edit {
            pilot: 0,
            request_id: format!("{START:012x}:other"),
            revision: 1,
            change: Change::Pause,
        };
        let _ = s.submit(0, batch(0))?;
        for i in 0..CHUNK {
            let b = Batch {
                request_id: format!("{START:012x}:{i}"),
                actions: vec![Action::Dock],
                pilot: 1,
            };
            assert!(matches!(s.submit(0, b)?, Submission::Accepted(_)));
        }
        s.receipt_clock = || START + WINDOW_MS;
        assert!(s.expire_receipts()?);
        assert!(!s.expire_receipts()?);
        assert_eq!(s.edit_queue(0, edit())?["error"], "receipt_expired");
        assert!(!s.db.prepare("SELECT 1 FROM receipts")?.exists([])?);
        assert!(!s.db.prepare("SELECT 1 FROM receipt_keys")?.exists([])?);
        Ok(())
    }
}
