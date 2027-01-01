//! Nearby pilots often share all record fields after a fleet action. Store
//! consecutive equal records once, retaining each absolute deadline and ordinal.
//! A block occupies its first pilot's row. Incomplete tails remain individual
//! rows so recruiting never has to resize a block.
use super::*;
use anyhow::Context;
use std::collections::VecDeque;

// Fit four full blocks per fleet of 100. Divergent or oversized blocks
// still fall back to single rows. Only packed rows use the tagged format.
const WIDTH: usize = 25;
const COMPRESSED: u8 = 1;
const MAX_RAW: usize = 16 * 1024;
const INLINE: usize = schema::PAGE_SIZE as usize - 64;
const MAX_PACKED: usize = 2 * INLINE;

fn pack(bytes: Vec<u8>) -> Vec<u8> {
    if !(INLINE + 1..=MAX_RAW).contains(&bytes.len()) {
        return bytes;
    }
    let mut data = vec![COMPRESSED];
    data.extend_from_slice(&lz4_flex::compress_prepend_size(&bytes));
    if data.len() < bytes.len() {
        data
    } else {
        bytes
    }
}

fn unpack(bytes: &[u8]) -> Result<Value> {
    if bytes.first() != Some(&COMPRESSED) {
        return wire::decode(bytes);
    }
    let size = u32::from_le_bytes(
        bytes
            .get(1..5)
            .context("truncated pilot block")?
            .try_into()?,
    ) as usize;
    ensure!((1..=MAX_RAW).contains(&size), "invalid pilot block size");
    let raw = lz4_flex::decompress_size_prepended(&bytes[1..])?;
    ensure!(raw.len() == size, "short pilot block");
    wire::decode(&raw)
}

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
            let mut entries = [(0usize, None, None); WIDTH];
            let mut used = 0;
            let mut distinct = 0;
            let mut previous = None;
            // A fleet often schedules its next step in pilot order. Only
            // elide deadlines when the exact ordinal can be reconstructed.
            for run in pilots.chunk_by(|a, b| {
                a.record == b.record
                    && match (a.deadline, b.deadline) {
                        (None, None) => true,
                        (Some((t, i)), Some((u, j))) => t == u && i.checked_add(1) == Some(j),
                        _ => false,
                    }
            }) {
                let p = &run[0];
                let changed = previous != Some(&p.record);
                distinct += usize::from(changed);
                entries[used] = (run.len(), changed.then_some(&p.record), p.deadline);
                used += 1;
                previous = Some(&p.record);
            }
            let limit = if packed { 3 * WIDTH / 4 } else { WIDTH / 2 };
            let runs = &entries[..used];
            (distinct <= limit)
                .then(|| wire::encode_typed(&runs).map(pack))
                .transpose()?
        } else {
            None
        };
        // Allow one overflow page before falling back to individual rows.
        let Some(bytes) = bytes.filter(|b| b.len() <= MAX_PACKED) else {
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
    let data = unpack(row.get_ref(1)?.as_blob()?)?;
    type Entry = (usize, Option<crate::PilotRecord>, Option<(u64, u64)>);
    let entries: Vec<Entry> = serde_json::from_value(data)?;
    let mut pilots = VecDeque::<Pilot>::with_capacity(WIDTH);
    for (count, record, deadline) in entries {
        ensure!(
            (1..=WIDTH - pilots.len()).contains(&count),
            "invalid pilot run length"
        );
        let record = match record {
            Some(r) => r,
            None => pilots
                .back()
                .context("missing first pilot record")?
                .record
                .clone(),
        };
        for i in 0..count {
            let deadline = match deadline {
                Some((at, ordinal)) => Some((
                    at,
                    ordinal
                        .checked_add(i as u64)
                        .context("pilot ordinal overflow")?,
                )),
                None => None,
            };
            pilots.push_back(Pilot {
                record: record.clone(),
                deadline,
                queue: VecDeque::new(),
            });
        }
    }
    ensure!(pilots.len() == WIDTH, "incomplete pilot block");
    Ok(pilots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_blocks_round_trip_and_reject_bad_lengths() -> Result<()> {
        let value = json!({"items": vec!["repeated"; 200]});
        let raw = wire::encode(&value);
        let mut packed = pack(raw.clone());
        assert_eq!(packed[0], COMPRESSED);
        assert!(packed.len() < raw.len());
        assert_eq!(unpack(&packed)?, value);
        assert!(unpack(&packed[..3]).is_err());
        assert!(unpack(&packed[..packed.len() - 1]).is_err());
        for len in [0, raw.len() + 1, MAX_RAW + 1] {
            packed[1..5].copy_from_slice(&(len as u32).to_le_bytes());
            assert!(unpack(&packed).is_err());
        }
        let small = wire::encode(&json!([1, 2, 3]));
        assert_eq!(pack(small.clone()), small);
        Ok(())
    }

    #[test]
    fn deadline_runs_preserve_gaps_order_and_idle_pilots() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        let seed = s.world.pilots[0].clone();
        s.world.pilots.resize(WIDTH, seed);
        for id in 2..WIDTH {
            s.db.execute(
                "INSERT INTO pilots(id,data) SELECT ?,data FROM pilots WHERE id=0",
                [id as i64],
            )?;
        }
        for (p, deadline) in s.world.pilots.iter_mut().zip([
            Some((10, 3)),
            Some((10, 4)),
            Some((10, 7)),
            Some((10, 6)),
            Some((11, 7)),
            Some((11, 8)),
            None,
            None,
            Some((12, 9)),
        ]) {
            p.deadline = deadline;
        }
        // Consecutive ordinals across a record change must remain distinct.
        s.world.pilots[1].record.credits += 1;
        let tx = s.db.transaction()?;
        save(&tx, &s.world, &(0..WIDTH).collect::<Vec<_>>())?;
        let load = || -> Result<_> {
            let mut stmt =
                tx.prepare("SELECT id,data,due_ms,ordinal,span FROM pilots WHERE id=0")?;
            let mut rows = stmt.query([])?;
            read(rows.next()?.unwrap(), 0)
        };
        let actual = load()?;
        assert_eq!(actual.len(), WIDTH);
        for (actual, expected) in actual.iter().zip(&s.world.pilots) {
            assert_eq!(actual.deadline, expected.deadline);
            assert_eq!(actual.record, expected.record);
        }
        let bytes: Vec<u8> =
            tx.query_row("SELECT data FROM pilots WHERE id=0", [], |r| r.get(0))?;
        let original = unpack(&bytes)?;
        assert_eq!(original[4][0], 2);
        for bad in [json!(0), json!(WIDTH + 1), json!(2)] {
            let mut data = original.clone();
            data[0][0] = bad;
            tx.execute("UPDATE pilots SET data=? WHERE id=0", [wire::encode(&data)])?;
            assert!(load().is_err());
        }
        let mut overflow = original;
        overflow[4][2][1] = json!(u64::MAX);
        tx.execute(
            "UPDATE pilots SET data=? WHERE id=0",
            [wire::encode(&overflow)],
        )?;
        assert!(load().is_err());
        Ok(())
    }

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
                request_id: crate::store::test_key("fleet"),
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
            request_id: crate::store::test_key("pause"),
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
        assert_eq!(
            s.db.query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0))?,
            schema::PAGE_SIZE
        );
        // A long resource identifier can spill onto a second page without splitting the fleet.
        for p in &mut s.world.pilots {
            p.record.last_gather = Some((256..530).filter_map(char::from_u32).collect());
        }
        let tx = s.db.transaction()?;
        save(&tx, &s.world, &all)?;
        assert_eq!(
            tx.query_row("SELECT count(*) FROM pilots", [], |r| r.get::<_, i64>(0))?,
            1
        );
        let len = tx.query_row("SELECT length(data) FROM pilots", [], |r| {
            r.get::<_, i64>(0)
        })?;
        assert!(
            (schema::PAGE_SIZE..=MAX_PACKED as i64).contains(&len),
            "{len}"
        );
        tx.commit()?;
        let packed = s.world.pilots[0].record.clone();
        drop(s);
        let mut s = Store::open(&path)?;
        assert!(s.world.pilots.iter().all(|p| p.record == packed));
        let tx = s.db.transaction()?;
        for (i, p) in s.world.pilots.iter_mut().enumerate() {
            p.record.last_gather = None;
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
