//! Store adjacent replay packets together within one transaction. Block keys
//! are the last cursor, so a range seek also finds a partially expired block.
use super::*;
use anyhow::Context;
use std::collections::VecDeque;

const MAX_BYTES: usize = 65536;
const MAX_EVENTS: i64 = 64;
// Reuse the encoder workspace on this writer thread. Each block remains
// an independent frame so replay can start anywhere in retained history.
thread_local! {
    static ENCODER: std::cell::RefCell<zstd::zstd_safe::CCtx<'static>> = Default::default();
}

#[derive(Default)]
pub(super) struct History {
    data: Vec<u8>,
    count: i64,
}

impl History {
    pub fn push(&mut self, db: &Connection, id: i64, packet: &[u8]) -> Result<()> {
        if self.count == MAX_EVENTS || self.data.len() + packet.len() + 4 > MAX_BYTES {
            self.flush(db, id - 1)?;
        }
        if packet.len() + 4 > MAX_BYTES {
            return insert(db, id, 1, packet);
        }
        self.data
            .extend_from_slice(&(packet.len() as u32).to_le_bytes());
        self.data.extend_from_slice(packet);
        self.count += 1;
        Ok(())
    }

    pub fn flush(&mut self, db: &Connection, id: i64) -> Result<()> {
        match self.count {
            0 => return Ok(()),
            1 => insert(db, id, 1, &self.data[4..])?,
            n => {
                let mut block =
                    Vec::with_capacity(zstd::zstd_safe::compress_bound(self.data.len()));
                ENCODER
                    .with_borrow_mut(|ctx| ctx.compress(&mut block, &self.data, -1))
                    .map_err(|code| anyhow::anyhow!(zstd::zstd_safe::get_error_name(code)))?;
                insert(db, id, n, &block)?;
            }
        }
        self.count = 0;
        self.data.clear();
        Ok(())
    }
}

fn insert(db: &Connection, id: i64, count: i64, data: &[u8]) -> Result<()> {
    db.prepare_cached("INSERT INTO events(id,span,data) VALUES(?,?,?)")?
        .execute(params![id, count, data])?;
    Ok(())
}

fn size(bytes: &[u8]) -> Result<usize> {
    Ok(u32::from_le_bytes(
        bytes
            .get(..4)
            .context("truncated event length")?
            .try_into()?,
    ) as usize)
}

fn visit(data: &[u8], span: i64, mut packet: impl FnMut(&[u8])) -> Result<()> {
    if span == 1 {
        packet(data);
        return Ok(());
    }
    ensure!((2..=MAX_EVENTS).contains(&span), "invalid history span");
    let len = zstd::zstd_safe::get_frame_content_size(data)
        .ok()
        .flatten()
        .context("missing history size")?;
    ensure!(
        (1..=MAX_BYTES as u64).contains(&len),
        "invalid history size"
    );
    ensure!(
        zstd::zstd_safe::find_frame_compressed_size(data) == Ok(data.len()),
        "invalid history frame"
    );
    let len = len as usize;
    let decoded = zstd::bulk::decompress(data, len)?;
    ensure!(decoded.len() == len, "short history block");
    let mut rest = &decoded[..];
    for _ in 0..span {
        let len = size(rest)?;
        let (bytes, tail) = rest[4..].split_at_checked(len).context("truncated event")?;
        ensure!(
            bytes.first() == Some(&wire::PACKET),
            "invalid history packet"
        );
        packet(bytes);
        rest = tail;
    }
    ensure!(rest.is_empty(), "trailing history data");
    Ok(())
}

pub(super) fn validate(db: &Connection, cursor: i64) -> Result<()> {
    ensure!(cursor >= 0, "invalid cursor");
    let mut next = cursor;
    let oldest = (cursor - schema::HISTORY).max(0);
    let mut stmt = db.prepare("SELECT id,span FROM events ORDER BY id DESC")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let span: i64 = row.get(1)?;
        ensure!(
            id == next && id > oldest && (1..=MAX_EVENTS).contains(&span) && span <= id,
            "discontinuous event history"
        );
        next -= span;
    }
    ensure!(next <= oldest, "missing event history");
    Ok(())
}

impl Store {
    pub fn event(&self, id: i64) -> Result<Option<Vec<u8>>> {
        if id < 1 || !self.can_resume(id - 1) {
            return Ok(None);
        }
        Ok(self.history_page(id, 1)?.pop_front())
    }

    pub fn replay_page(&self, first: i64) -> Result<VecDeque<Vec<u8>>> {
        ensure!(
            first > 0 && self.can_resume(first - 1),
            "expired replay cursor"
        );
        self.history_page(first, 32)
    }

    fn history_page(&self, first: i64, limit: usize) -> Result<VecDeque<Vec<u8>>> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT id,span,data FROM events WHERE id>=? ORDER BY id LIMIT 32")?;
        let mut rows = stmt.query([first])?;
        let mut page = VecDeque::new();
        let mut total = 0;
        while let Some(row) = rows.next()? {
            let last: i64 = row.get(0)?;
            let span: i64 = row.get(1)?;
            let mut cursor = last - span;
            visit(row.get_ref(2)?.as_blob()?, span, |bytes| {
                cursor += 1;
                if cursor >= first && page.len() < limit && total < MAX_BYTES {
                    total += bytes.len();
                    page.push_back(bytes.to_vec());
                }
            })?;
            if page.len() >= limit || total >= MAX_BYTES {
                break;
            }
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_replay_skips_retries_and_rejections() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("orders.sqlite");
        let order = |id: usize| Batch {
            pilot: id % 2,
            request_id: crate::store::test_key(format!("order-{id}")),
            actions: vec![Action::Undock],
        };
        let mut group: Vec<_> = (0..65).map(order).collect();
        group.insert(3, order(1));
        group.insert(
            64,
            Batch {
                actions: vec![],
                ..order(100)
            },
        );
        let mut s = Store::open(&path)?;
        let replies = s.submit_encoded(0, &group)?;
        assert_eq!(replies[3], replies[1]);
        assert!(matches!(replies[64], Submission::Invalid(_)));
        assert_eq!(s.cursor(), 65);
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))?,
            2
        );
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit_encoded(0, &group)?, replies);
        assert_eq!(s.cursor(), 65);
        for (id, reply) in replies.iter().enumerate() {
            if let Submission::Accepted(bytes) = reply {
                let cursor = wire::decode(bytes)?["cursor"].as_i64().unwrap();
                assert_eq!(&s.event(cursor)?.unwrap(), bytes, "reply {id}");
            }
        }
        Ok(())
    }

    #[test]
    fn replay_across_blocks_and_expired_prefix() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("events.sqlite");
        let mut s = Store::open(&path)?;
        let packet = |id| wire::encode(&json!({"cursor":id, "value":"repeated"}));
        let last = schema::HISTORY + 7;
        s.persist(|db, _, cursor| {
            let mut history = History::default();
            for id in 1..=last {
                history.push(db, id, &packet(id))?;
            }
            history.flush(db, last)?;
            *cursor = last;
            Ok(())
        })?;
        drop(s);
        let s = Store::open(&path)?;
        assert!(s.event(7)?.is_none());
        assert!(s.replay_page(7).is_err());
        assert_eq!(s.event(8)?, Some(packet(8)));
        assert_eq!(
            s.replay_page(57)?,
            (57..89).map(packet).collect::<VecDeque<_>>()
        );
        assert_eq!(s.replay_page(last)?, [packet(last)]);
        assert!(s.replay_page(last + 1)?.is_empty());
        s.db.execute("DELETE FROM events WHERE id=128", [])?;
        drop(s);
        assert!(Store::open(&path).is_err());
        Ok(())
    }

    #[test]
    fn cached_commit_and_prune_rebind_after_failed_delete() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("prune.sqlite");
        let mut s = Store::open(&path)?;
        let append = |s: &mut Store, end| {
            s.persist(|db, _, cursor| {
                let mut history = History::default();
                while *cursor < end {
                    *cursor += 1;
                    history.push(db, *cursor, &wire::encode(&json!({"cursor":*cursor})))?;
                }
                history.flush(db, *cursor)
            })
        };
        // Warm both statements before crossing the first physical block boundary.
        let first = schema::HISTORY + 1;
        append(&mut s, first)?;
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE DELETE ON events BEGIN SELECT RAISE(ABORT,'prune failure'); END;")?;
        let second = schema::HISTORY + MAX_EVENTS;
        assert!(append(&mut s, second).is_err());
        assert_eq!(s.cursor(), first);
        assert!(s.event(2)?.is_some());
        assert!(s.event(second)?.is_none());
        s.db.execute_batch("DROP TRIGGER fail")?;
        append(&mut s, second)?;
        append(&mut s, second + MAX_EVENTS)?;
        drop(s);
        let restored = Store::open(&path)?;
        assert_eq!(restored.cursor(), second + MAX_EVENTS);
        assert!(restored.event(2 * MAX_EVENTS)?.is_none());
        assert!(restored.event(2 * MAX_EVENTS + 1)?.is_some());
        Ok(())
    }

    #[test]
    fn packed_completion_bytes_survive_backup_and_resume() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("original.sqlite");
        let copy = dir.path().join("copy.sqlite");
        let mut s = Store::open(&path)?;
        s.enable_checkpoints()?;
        for pilot in 0..2 {
            s.submit(
                0,
                Batch {
                    pilot,
                    request_id: crate::store::test_key(format!("queue-{pilot}")),
                    actions: vec![Action::Undock, Action::Dock],
                },
            )?;
        }
        s.advance(60000)?;
        let history = s.replay_page(1)?;
        assert_eq!(history.len(), 6);
        assert!(
            s.db.prepare("SELECT 1 FROM events WHERE span>1")?
                .exists([])?
        );
        assert_eq!(backup(&path, &copy)?, 6);
        for file in [&path, &copy] {
            let recovered = Store::open(file)?;
            assert_eq!(s.state(), recovered.state());
            for (i, packet) in history.iter().enumerate() {
                let id = (i + 1) as i64;
                assert_eq!(wire::decode(packet)?["cursor"], id);
                assert_eq!(recovered.event(id)?.as_ref(), Some(packet));
                assert_eq!(
                    recovered.replay_page(id)?,
                    history.iter().skip(i).cloned().collect::<VecDeque<_>>()
                );
            }
        }
        Ok(())
    }

    #[test]
    fn oversized_packet_and_corrupt_blocks() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        let small = wire::encode(&json!(1));
        let big = wire::encode(&json!("a".repeat(MAX_BYTES)));
        s.persist(|db, _, cursor| {
            let mut history = History::default();
            for (i, data) in [&small, &small, &big, &small].into_iter().enumerate() {
                history.push(db, i as i64 + 1, data)?;
            }
            history.flush(db, 4)?;
            *cursor = 4;
            Ok(())
        })?;
        assert_eq!(s.replay_page(2)?, [small.clone(), big]);
        assert_eq!(s.replay_page(4)?, [small]);
        for invalid in [
            vec![0],
            zstd::bulk::compress(&vec![0; MAX_BYTES + 1], -1)?,
            zstd::bulk::compress(&[255, 255, 255, 255], -1)?,
            zstd::bulk::compress(&[1, 0, 0, 0, wire::PACKET], -1)?.repeat(2),
        ] {
            s.db.execute("UPDATE events SET data=? WHERE id=2", [invalid])?;
            assert!(s.replay_page(1).is_err());
        }
        Ok(())
    }
}
