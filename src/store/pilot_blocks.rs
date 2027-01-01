//! Nearby pilots often share all record fields after a fleet action. Store
//! consecutive equal records once, retaining each absolute deadline and ordinal.
//! A block occupies its first pilot's row. Incomplete tails remain individual
//! rows so recruiting never has to resize a block.
use super::*;
use anyhow::Context;
use std::collections::VecDeque;

const WIDTH: usize = 16;

pub(super) fn save(db: &Connection, w: &World, ids: &[usize]) -> Result<()> {
    debug_assert!(ids.windows(2).all(|p| p[0] < p[1]));
    let mut single = db.prepare_cached(schema::UPDATE_PILOT)?;
    let mut span = db.prepare_cached("SELECT span FROM pilots WHERE id=?")?;
    let mut remove = db.prepare_cached("DELETE FROM pilots WHERE id>? AND id<?")?;
    let mut group =
        db.prepare_cached("UPDATE pilots SET data=?,due_ms=NULL,ordinal=NULL,span=? WHERE id=?")?;
    for dirty in ids.chunk_by(|a, b| a / WIDTH == b / WIDTH) {
        let base = dirty[0] / WIDTH * WIDTH;
        let block = w.pilots.get(base..base + WIDTH);
        let packed = block.is_some()
            && span.query_row([base as i64], |r| r.get::<_, i64>(0))? == WIDTH as i64;
        // A fleet can split up again. Use different entry and exit thresholds
        // so minor changes in membership don't repeatedly rebuild the rows.
        let bytes = if let Some(pilots) = block.filter(|_| packed || dirty.len() >= WIDTH / 2) {
            let entries: [_; WIDTH] = std::array::from_fn(|i| {
                let p = &pilots[i];
                let distinct = i == 0 || p.record != pilots[i - 1].record;
                (distinct.then_some(&p.record), p.deadline)
            });
            let distinct = entries
                .iter()
                .filter(|(record, _)| record.is_some())
                .count();
            let limit = if packed { 3 * WIDTH / 4 } else { WIDTH / 2 };
            (distinct <= limit)
                .then(|| wire::encode_typed(&entries))
                .transpose()?
        } else {
            None
        };
        // Leave space for the row header and avoid overflow pages.
        let Some(bytes) = bytes.filter(|b| b.len() <= schema::PAGE_SIZE as usize - 128) else {
            if packed {
                let mut restore = db.prepare_cached(schema::PILOT_SQL)?;
                for id in base..base + WIDTH {
                    schema::write_pilot(&mut restore, id, &w.pilots[id])?;
                }
            } else {
                for &id in dirty {
                    schema::write_pilot(&mut single, id, &w.pilots[id])?;
                }
            }
            continue;
        };
        if !packed {
            ensure!(
                remove.execute(params![base as i64, (base + WIDTH) as i64])? == WIDTH - 1,
                "incomplete pilot block"
            );
        }
        ensure!(
            group.execute(params![bytes, WIDTH as i64, base as i64])? == 1,
            "missing pilot block"
        );
    }
    Ok(())
}

pub(super) fn read(row: &rusqlite::Row<'_>, id: usize) -> Result<VecDeque<Pilot>> {
    ensure!(row.get::<_, i64>(0)? == id as i64, "missing pilot {id}");
    let span = usize::try_from(row.get::<_, i64>(4)?)?;
    let at: Option<u64> = row
        .get::<_, Option<i64>>(2)?
        .map(u64::try_from)
        .transpose()?;
    let seq: Option<u64> = row
        .get::<_, Option<i64>>(3)?
        .map(u64::try_from)
        .transpose()?;
    if span == 1 {
        let mut p: Pilot = match row.get_ref(1)? {
            rusqlite::types::ValueRef::Blob(bytes) => serde_json::from_value(wire::decode(bytes)?)?,
            other => serde_json::from_str(other.as_str()?)?,
        };
        p.deadline = at.zip(seq);
        return Ok(VecDeque::from([p]));
    }
    ensure!(
        id % WIDTH == 0 && span == WIDTH && at.is_none() && seq.is_none(),
        "invalid pilot block"
    );
    let data = wire::decode(row.get_ref(1)?.as_blob()?)?;
    type Entry = (Option<crate::PilotRecord>, Option<(u64, u64)>);
    let entries: [Entry; WIDTH] = serde_json::from_value(data)?;
    let mut pilots = VecDeque::<Pilot>::with_capacity(WIDTH);
    for (record, deadline) in entries {
        let record = match record {
            Some(r) => r,
            None => pilots
                .back()
                .context("missing first pilot record")?
                .record
                .clone(),
        };
        pilots.push_back(Pilot {
            record,
            deadline,
            queue: VecDeque::new(),
        });
    }
    Ok(pilots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalescing_is_atomic_and_preserves_individual_queues() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("group.db");
        let seed = Store::open(&path)?;
        for i in 2..WIDTH + 1 {
            seed.db.execute(
                "INSERT INTO pilots(id,data) SELECT ?,data FROM pilots WHERE id=0",
                [i as i64],
            )?;
        }
        drop(seed);
        let mut s = Store::open(&path)?;
        let batches: Vec<_> = (0..=WIDTH)
            .rev()
            .map(|pilot| Batch {
                pilot,
                request_id: "fleet".into(),
                actions: vec![Action::Undock, Action::Dock],
            })
            .collect();
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE UPDATE ON pilots WHEN new.span>1 BEGIN SELECT RAISE(ABORT,'full'); END;")?;
        assert!(s.submit_encoded(1, &batches).is_err());
        assert_eq!(s.cursor(), 0);
        assert_eq!(s.world.pilots.len(), WIDTH + 1);
        assert!(s.world.pilots.iter().all(|p| p.queue.is_empty()));
        s.db.execute_batch("DROP TRIGGER fail")?;
        let replies = s.submit_encoded(1, &batches)?;
        assert_eq!(
            s.db.query_row("SELECT count(*) FROM pilots", [], |r| r.get::<_, i64>(0))?,
            2
        );
        let deadlines = |s: &Store| {
            s.world
                .pilots
                .iter()
                .map(|p| p.deadline)
                .collect::<Vec<_>>()
        };
        let before = deadlines(&s);
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(before, deadlines(&s));
        assert_eq!(s.submit_encoded(1, &batches)?, replies);
        let edit = Edit {
            pilot: 7,
            request_id: "pause".into(),
            revision: s.world.pilots[7].record.revision,
            change: Change::Pause,
        };
        let result = s.edit_queue(1, edit)?;
        assert!(result.get("error").is_none());
        let state = s.state();
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.state(), state);
        s.advance(10000)?;
        let state = s.state();
        assert_ne!(s.world.pilots[7].record, s.world.pilots[8].record);
        drop(s);
        let s = Store::open(&path)?;
        assert_eq!(s.state(), state);
        s.db.execute("UPDATE pilots SET data=x'05' WHERE id=0", [])?;
        drop(s);
        assert!(Store::open(&path).is_err());
        Ok(())
    }
    #[test]
    fn divergent_records_return_to_individual_rows() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("split.db");
        let seed = Store::open(&path)?;
        for id in 2..WIDTH {
            seed.db.execute(
                "INSERT INTO pilots(id,data) SELECT ?,data FROM pilots WHERE id=0",
                [id as i64],
            )?;
        }
        drop(seed);
        let mut s = Store::open(&path)?;
        let all: Vec<_> = (0..WIDTH).collect();
        let tx = s.db.transaction()?;
        save(&tx, &s.world, &all)?;
        assert_eq!(
            tx.query_row("SELECT count(*) FROM pilots", [], |r| r.get::<_, i64>(0))?,
            1
        );
        for (i, p) in s.world.pilots.iter_mut().enumerate() {
            p.record.credits = 1000 + i as u64;
        }
        save(&tx, &s.world, &all)?;
        assert_eq!(
            tx.query_row("SELECT count(*) FROM pilots WHERE span=1", [], |r| r
                .get::<_, i64>(0))?,
            WIDTH as i64
        );
        tx.commit()?;
        let expected = s.state();
        drop(s);
        assert_eq!(Store::open(&path)?.state(), expected);
        Ok(())
    }
}
