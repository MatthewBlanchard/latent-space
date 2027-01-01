//! A synchronized wave gets one durable record before building its SQL indexes.
//! No second writer or background queue: the store lock covers both transactions.
use super::*;
use anyhow::Context;

const MAX_LOG: usize = 16 * 1024 * 1024;

// Reuse the uncompressed journal instead of cloning each outgoing receipt.
pub(super) fn matches(mut log: &[u8], receipts: &[EncodedSubmission]) -> bool {
    for receipt in receipts {
        let Submission::Accepted(packet) = receipt else {
            return false;
        };
        let Some(tail) = log.strip_prefix(&(packet.len() as u32).to_le_bytes()) else {
            return false;
        };
        let Some(tail) = tail.strip_prefix(packet.as_slice()) else {
            return false;
        };
        log = tail;
    }
    log.is_empty()
}

impl Store {
    pub(super) fn recover_burst(&mut self) -> Result<()> {
        let pending = self
            .db
            .query_row("SELECT base,at_ms,orders FROM admission_log", [], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .optional()?;
        let Some((base, at, data)) = pending else {
            return Ok(());
        };
        let at = u64::try_from(at)?;
        ensure!(
            base == self.cursor && at >= self.now() && self.due().is_none_or(|t| t > at),
            "invalid admission base"
        );
        let size =
            u32::from_le_bytes(data.get(..4).context("truncated burst")?.try_into()?) as usize;
        ensure!((1..=MAX_LOG).contains(&size), "invalid burst length");
        let bytes = lz4_flex::decompress_size_prepended(&data)?;
        let mut pending = bytes.as_slice();
        let mut batches = Vec::new();
        while !pending.is_empty() {
            ensure!(batches.len() < COMMIT_LIMIT, "too many burst records");
            let (len, tail) = pending
                .split_at_checked(4)
                .context("truncated burst length")?;
            let (packet, tail) = tail
                .split_at_checked(u32::from_le_bytes(len.try_into()?) as usize)
                .context("truncated acceptance")?;
            let mut value = wire::decode(packet)?;
            ensure!(value.is_object(), "invalid acceptance");
            ensure!(
                value["request_id"]
                    .as_str()
                    .and_then(receipts::timestamp)
                    .is_some(),
                "invalid staged request ID"
            );
            batches.push(Batch {
                pilot: serde_json::from_value(value["pilot"].take())?,
                request_id: serde_json::from_value(value["request_id"].take())?,
                actions: serde_json::from_value(value["actions"].take())?,
            });
            pending = tail;
        }
        // Check every byte, including timestamps, request identity and cursor,
        // before deleting the recovery record in the same transaction.
        self.apply_orders(at, &batches, Some(&bytes), &mut |_| {})?;
        Ok(())
    }

    // Every pilot must be independent and every request new. Rejections, retries,
    // edits and repeated pilots go through the general admission transaction.
    fn stage_burst(
        &mut self,
        now: u64,
        batches: &[Batch],
    ) -> Result<Option<(Vec<EncodedSubmission>, Vec<u8>)>> {
        let window = self.window();
        let mut ids = std::collections::HashSet::with_capacity(batches.len());
        // Probe idempotency keys in the same snapshot as the append.
        // Otherwise each lookup opens and closes its own read transaction.
        let tx = self.db.transaction()?;
        let check_prior = receipts::may_exist(&tx, batches)?;
        let mut prior =
            tx.prepare_cached("SELECT 1 FROM receipts WHERE pilot=? AND request_id=?")?;
        let mut plan: Option<&[Action]> = None;
        let mut actions = Vec::new();
        let mut results = Vec::with_capacity(batches.len());
        let mut log = Vec::with_capacity((batches.len() * 256).min(MAX_LOG));
        for (i, b) in batches.iter().enumerate() {
            let Some(p) = self.world.pilots.get(b.pilot) else {
                return Ok(None);
            };
            let r = &p.record;
            if !ids.insert(b.pilot)
                || b.invalid_request().is_some()
                || window.check(&b.request_id).is_err()
                || r.revision >= i64::MAX as u64
                || r.queue_end > i64::MAX as u64 - b.actions.len() as u64
                || (check_prior
                    && r.queue_end != 0
                    && prior.exists(params![b.pilot as i64, receipts::key(&b.request_id)])?)
            {
                return Ok(None);
            }
            if plan != Some(b.actions.as_slice()) {
                if self.world.validate(&b.actions).is_err() {
                    return Ok(None);
                }
                actions = wire::encode(&json!(b.actions));
                plan = Some(&b.actions);
            }
            let event = b.acceptance(
                &actions,
                r.revision + 1,
                r.queue_end,
                self.cursor
                    .checked_add(i as i64 + 1)
                    .context("cursor overflow")?,
                now,
            )?;
            if log.len() + 4 + event.len() > MAX_LOG {
                return Ok(None);
            }
            log.extend_from_slice(&(event.len() as u32).to_le_bytes());
            log.extend_from_slice(&event);
            results.push(Submission::Accepted(event));
        }
        drop(prior);
        let packed = lz4_flex::compress_prepend_size(&log);
        ensure!(
            tx.execute(
                "INSERT INTO admission_log SELECT 1,cursor,?,? FROM clock WHERE id=1 AND cursor=?",
                params![i64::try_from(now)?, packed, self.cursor]
            )? == 1,
            "stale admission"
        );
        commit(tx)?;
        Ok(Some((results, log)))
    }

    /// The callback may run after the log commits but before indexing completes.
    /// A later failure must stop this writer. Reopening finishes the durable work.
    pub fn submit_with_receipts(
        &mut self,
        now: u64,
        batches: &[Batch],
        send: impl FnOnce(Vec<EncodedSubmission>),
    ) -> Result<()> {
        if (500..=COMMIT_LIMIT).contains(&batches.len()) {
            ensure!(now >= self.now(), "clock moved backwards");
            self.advance(now)?;
            if let Some((results, log)) = self.stage_burst(now, batches)? {
                send(results);
                self.apply_orders(now, batches, Some(&log), &mut |_| {})?;
                return Ok(());
            }
        }
        let mut send = Some(send);
        self.apply_orders(now, batches, None, &mut |results| {
            send.take().expect("one receipt group per commit")(results);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn orders(n: usize) -> Vec<Batch> {
        (0..n)
            .map(|pilot| Batch {
                pilot,
                request_id: crate::store::test_key(format!("wave-{pilot}")),
                actions: vec![Action::Undock, Action::Dock],
            })
            .collect()
    }

    #[test]
    fn range_probe_preserves_interior_retries_and_same_group_conflicts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("probe.sqlite");
        let seed = Store::open(&path)?;
        seed.db.execute_batch(
            "WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<499)
             INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;",
        )?;
        drop(seed);
        let mut s = Store::open(&path)?;
        let mut batches = orders(500);
        for b in &mut batches {
            b.request_id = crate::store::test_key("shared");
        }
        let original = s.submit_encoded(0, &batches[250..251])?;
        assert!(!receipts::may_exist(&s.db, &batches[..250])?);
        assert!(receipts::may_exist(&s.db, &batches)?);
        assert!(s.stage_burst(0, &batches)?.is_none());
        let first = s.submit_encoded(0, &batches)?;
        assert_eq!(first[250], original[0]);
        assert_eq!(s.cursor(), 500);

        // Even if every key is fresh on entry, the last two requests can
        // encounter a key inserted by the first pilot in this transaction.
        for b in &mut batches {
            b.request_id = crate::store::test_key("again");
        }
        batches[498].pilot = 0;
        batches[499].pilot = 0;
        batches[499].actions.pop();
        assert!(!receipts::may_exist(&s.db, &batches)?);
        assert!(s.stage_burst(0, &batches)?.is_none());
        let replies = s.submit_encoded(0, &batches)?;
        assert_eq!(replies[0], replies[498]);
        assert_eq!(replies[499], Submission::Conflict);
        assert_eq!(s.cursor(), 998);
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit_encoded(0, &batches)?, replies);
        assert_eq!(s.cursor(), 998);
        Ok(())
    }

    #[test]
    fn small_receipts_follow_commit_and_precede_feed_work() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("small.sqlite");
        let mut s = Store::open(&path)?;
        let reader = Connection::open(&path)?;
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_results(move |rows| {
            if !rows.is_empty() {
                tx.send(rows.len()).unwrap();
            }
        });
        let batches = orders(2);
        // Verify both a standalone transaction and one joined to a due action.
        for (i, batch) in batches.iter().enumerate() {
            let now = if i == 0 { 0 } else { s.due().unwrap() };
            let group = std::slice::from_ref(batch);
            s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE UPDATE ON clock BEGIN SELECT RAISE(ABORT,'full'); END;")?;
            assert!(
                s.submit_with_receipts(now, group, |_| panic!("premature receipt"))
                    .is_err()
            );
            assert!(rx.try_recv().is_err());
            s.db.execute_batch("DROP TRIGGER fail")?;
            let mut delivered = None;
            s.submit_with_receipts(now, group, |result| {
                assert!(rx.try_recv().is_err());
                let count: i64 = reader
                    .query_row("SELECT count(*) FROM receipts", [], |r| r.get(0))
                    .unwrap();
                assert_eq!(count, i as i64 + 1);
                assert!(matches!(result.as_slice(), [Submission::Accepted(_)]));
                delivered = Some(result);
            })?;
            assert_eq!(rx.try_iter().sum::<usize>(), i + 1);
            let original = delivered.unwrap();
            s.submit_with_receipts(now, group, |retry| assert_eq!(retry, original))?;
            assert!(rx.try_recv().is_err());
        }
        drop(s);
        let mut restored = Store::open(&path)?;
        assert_eq!(restored.cursor(), 3);
        assert_eq!(restored.submit_encoded(restored.now(), &batches)?.len(), 2);
        assert_eq!(restored.cursor(), 3);
        Ok(())
    }

    #[test]
    fn expired_committed_burst_is_recovered_but_cannot_execute_twice() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("delayed.sqlite");
        let mut store = Store::open(&path)?;
        store.receipt_clock = || 1_000_000;
        let mut batches = orders(2);
        for b in &mut batches {
            b.request_id = "0000000f4240:delayed".into();
        }
        let (original, _) = store.stage_burst(4, &batches)?.unwrap();
        drop(store);
        let mut reopened = Store::open(&path)?;
        assert_eq!(reopened.cursor(), 2);
        reopened.expire_receipts()?;
        assert!(reopened.stage_burst(5, &batches)?.is_none());
        for (i, result) in reopened.submit_encoded(5, &batches)?.iter().enumerate() {
            assert_eq!(result, &Submission::Invalid("receipt_expired"));
            assert_eq!(
                original[i],
                Submission::Accepted(reopened.event(i as i64 + 1)?.unwrap())
            );
            assert_eq!(
                reopened.inspect_queue(i)["entries"]
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
        }
        assert_eq!(reopened.cursor(), 2);
        Ok(())
    }

    #[test]
    fn backup_and_restart_replay_the_committed_burst_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("burst.db");
        let copy = dir.path().join("copy.db");
        let mut store = Store::open(&path)?;
        let mut batches = orders(2);
        batches[1].request_id = format!(
            "{:012x}000000000000000000000000000000ab",
            receipts::wall_ms()
        );
        let (accepted, _) = store.stage_burst(10, &batches)?.unwrap();
        // A backup can begin immediately after a durable acknowledgment.
        assert_eq!(backup(&path, &copy)?, 2);
        drop(store);
        for file in [&path, &copy] {
            let mut s = Store::open(file)?;
            assert_eq!(s.cursor(), 2);
            assert_eq!(s.submit_encoded(10, &batches)?, accepted);
            assert!(s.stage_burst(10, &batches[1..])?.is_none());
            for (i, r) in accepted.iter().enumerate() {
                assert_eq!(r, &Submission::Accepted(s.event(i as i64 + 1)?.unwrap()));
                assert_eq!(s.inspect_queue(i)["entries"].as_array().unwrap().len(), 2);
            }
            drop(s);
            assert_eq!(Store::open(file)?.cursor(), 2);
        }
        Ok(())
    }

    #[test]
    fn rejected_or_dependent_orders_never_stage_partial_work() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        let mut batch = orders(2);
        batch[1].pilot = 0;
        assert!(s.stage_burst(1, &batch)?.is_none());
        batch[1].pilot = 1;
        batch[1].actions.clear();
        assert!(s.stage_burst(1, &batch)?.is_none());
        assert_eq!(s.cursor(), 0);
        assert!(!s.db.prepare("SELECT 1 FROM admission_log")?.exists([])?);
        let replies = s.submit_encoded(1, &batch)?;
        assert!(matches!(replies[0], Submission::Accepted(_)));
        assert!(matches!(replies[1], Submission::Invalid(_)));
        assert_eq!(s.cursor(), 1);
        Ok(())
    }

    #[test]
    fn corrupt_burst_does_not_publish_or_clear() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("burst.db");
        let mut s = Store::open(&path)?;
        s.stage_burst(1, &orders(2))?.unwrap();
        // The log timestamp must match the exact receipt bytes.
        s.db.execute("UPDATE admission_log SET at_ms=2", [])?;
        drop(s);
        assert!(Store::open(&path).is_err());
        let db = Connection::open(path)?;
        assert!(db.prepare("SELECT 1 FROM admission_log")?.exists([])?);
        assert!(!db.prepare("SELECT 1 FROM receipts")?.exists([])?);
        Ok(())
    }

    #[test]
    fn failure_before_or_after_durable_append() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("burst.db");
        let s = Store::open(&path)?;
        s.db.execute_batch(
            "WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<499)
          INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;",
        )?;
        drop(s);
        let mut s = Store::open(&path)?;
        let batches = orders(500);
        s.db.execute_batch("CREATE TEMP TRIGGER reject BEFORE INSERT ON admission_log BEGIN SELECT RAISE(ABORT,'full'); END;")?;
        assert!(
            s.submit_with_receipts(1, &batches, |_| panic!("uncommitted acknowledgment"))
                .is_err()
        );
        assert_eq!(s.cursor(), 0);
        s.db.execute_batch("DROP TRIGGER reject; CREATE TEMP TRIGGER reject BEFORE INSERT ON receipts BEGIN SELECT RAISE(ABORT,'full'); END;")?;
        let mut sent = None;
        assert!(
            s.submit_with_receipts(1, &batches, |r| sent = Some(r))
                .is_err()
        );
        let accepted = sent.unwrap();
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.cursor(), 500);
        assert_eq!(s.submit_encoded(1, &batches)?, accepted);
        assert_eq!(s.cursor(), 500);
        Ok(())
    }

    fn seed_wave(path: &std::path::Path) -> Result<()> {
        let seed = Store::open(path)?;
        seed.db.execute_batch(
            "WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<576)
             INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;",
        )?;
        Ok(())
    }

    #[test]
    fn tail_never_includes_the_next_deadline_even_during_catch_up() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("catch-up.sqlite");
        seed_wave(&path)?;
        let mut s = Store::open(path)?;
        let batches = orders(535);
        s.submit_encoded(0, &batches[..534])?;
        s.submit_encoded(1, &batches[534..])?;
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_results(move |rows| tx.send(rows.len()).unwrap());
        s.advance(s.due().unwrap() + 1)?;
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [534, 1]);
        Ok(())
    }

    #[test]
    fn large_synchronized_wave_keeps_the_normal_commit_boundary() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("large.sqlite");
        seed_wave(&path)?;
        let mut s = Store::open(path)?;
        s.submit_encoded(0, &orders(577))?;
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_results(move |rows| tx.send(rows.len()).unwrap());
        s.advance(s.due().unwrap())?;
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [512, 65]);
        Ok(())
    }

    #[test]
    fn failed_tail_of_due_wave_recovers_only_the_unsettled_pilot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("due.sqlite");
        seed_wave(&path)?;
        let mut s = Store::open(&path)?;
        let batches = orders(577);
        let mut accepted = s.submit_encoded(0, &batches[..576])?;
        accepted.extend(s.submit_encoded(1, &batches[576..])?);
        assert!(
            accepted
                .iter()
                .all(|r| matches!(r, Submission::Accepted(_)))
        );
        let at = s.due().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_results(move |rows| {
            tx.send(rows.iter().map(|r| r.0).collect::<Vec<_>>())
                .unwrap()
        });
        s.db.execute_batch(
            "CREATE TEMP TRIGGER fail_tail BEFORE UPDATE ON clock WHEN NEW.cursor > 1153
             BEGIN SELECT RAISE(ABORT,'full'); END;",
        )?;
        assert!(s.advance(at + 1).is_err());
        assert_eq!(s.cursor(), 1153);
        assert_eq!(rx.try_recv()?, (0..576).collect::<Vec<_>>());
        assert!(rx.try_recv().is_err());
        assert!(s.event(1154)?.is_none());
        let partial = s.state();
        drop(s);

        let mut s = Store::open(&path)?;
        assert_eq!(s.state(), partial);
        assert_eq!(s.due(), Some(at + 1));
        s.advance(at + 1)?;
        assert_eq!(s.cursor(), 1154);
        let tail = wire::decode(&s.event(1154)?.unwrap())?;
        assert_eq!(tail["receipt"]["pilot"], 576);
        assert_eq!(tail["receipt"]["at_ms"], at + 1);
        assert_eq!(s.submit_encoded(at + 1, &batches)?, accepted);
        s.advance(s.due().unwrap() + 1)?;
        assert_eq!(s.cursor(), 1731);
        assert_eq!(s.due(), None);
        let finished = s.state();
        drop(s);
        assert_eq!(Store::open(&path)?.state(), finished);
        Ok(())
    }
}
