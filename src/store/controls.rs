use super::*;

#[derive(schemars::JsonSchema, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub pilot: usize,
    pub request_id: String,
    pub revision: u64,
    pub change: Change,
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Debug)]
pub enum Change {
    Pause,
    Resume,
    Skip,
    Clear,
    ClearTail,
    Cancel(u64),
    Replace(Vec<Action>),
}

impl Store {
    pub fn inspect_queue(&self, id: usize) -> Value {
        let Some(p) = self.world.pilots.get(id) else {
            return json!({"error":"unknown_pilot"});
        };
        let entries: Vec<_> = p
            .ids()
            .zip(&p.queue)
            .map(|(id, a)| json!({"id":id,"action":a}))
            .collect();
        json!({"pilot":id,"revision":p.record.revision,"paused":p.record.paused,"pause_after":p.record.pause_after,"failure":p.record.failure,"due_ms":p.deadline.map(|d|d.0),"entries":entries})
    }

    pub fn edit_queue(&mut self, now: u64, edit: Edit) -> Result<Value> {
        Ok(self.edit_group(now, &[edit])?.remove(0))
    }

    pub fn edit_group(&mut self, now: u64, edits: &[Edit]) -> Result<Vec<Value>> {
        ensure!(now >= self.now(), "clock moved backwards");
        ensure!((1..=128).contains(&edits.len()), "invalid edit group size");
        self.advance(now)?;
        let window = self.window();
        let mut replies = Vec::with_capacity(edits.len());
        let mut changed = Vec::new();
        let streaming = self.listener.is_some();
        self.persist(|db, w, cursor| {
            for edit in edits {
                let before = *cursor;
                let reply = Self::apply_edit(db, w, cursor, now, edit, window)?;
                if streaming && before != *cursor {
                    changed.push((
                        edit.pilot,
                        wire::encode(&json!({"state":reply["pilot_state"],"edit":edit.change})),
                        None,
                        w.pilots[edit.pilot].record.org,
                    ));
                }
                replies.push(reply);
            }
            Ok(())
        })?;
        if !changed.is_empty()
            && let Some(publish) = &mut self.listener
        {
            publish(&mut changed);
        }
        Ok(replies)
    }

    fn apply_edit(
        db: &Connection,
        w: &mut World,
        cursor: &mut i64,
        now: u64,
        edit: &Edit,
        window: receipts::Window,
    ) -> Result<Value> {
        use Change::*;
        let id = edit.pilot;
        let Some(p) = w.pilots.get(id) else {
            return Ok(json!({"error":"unknown_pilot"}));
        };
        if edit.request_id.trim().is_empty() || edit.request_id.len() > 128 {
            return Ok(json!({"error":"invalid_request_id"}));
        }
        if let Err(reason) = window.check(&edit.request_id) {
            return Ok(json!({"error":reason}));
        }
        let key = receipts::key(&edit.request_id);
        let prior: Option<Option<Vec<u8>>> = db
            .query_row(
                "SELECT edit FROM receipts WHERE pilot=? AND key_id=coalesce((SELECT id FROM receipt_keys WHERE request_id=?2),?2)",
                params![id as i64, key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(data) = prior {
            let Some(data) = data else {
                return Ok(json!({"error":"request_conflict"}));
            };
            let ack: Value = wire::decode(&data)?;
            return Ok(if ack["edit"] == json!(edit) {
                ack
            } else {
                json!({"error":"request_conflict"})
            });
        }
        let r = &p.record;
        let rejected = |error: &str| json!({"error":error,"revision":r.revision,"pilot":id});
        if let Cancel(pos) = edit.change {
            if pos >= r.queue_end {
                return Ok(rejected("unknown_action"));
            }
            if pos < r.queue_cursor || r.cancelled.iter().any(|range| range.contains(&pos)) {
                let cancelled: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM queue_cancellations
                     WHERE pilot=?1 AND start_pos<=?2 AND end_pos>?2)",
                    params![id as i64, pos as i64],
                    |r| r.get(0),
                )?;
                return Ok(rejected(if cancelled {
                    "already_cancelled"
                } else {
                    "already_completed"
                }));
            }
        }
        if r.revision != edit.revision {
            return Ok(rejected("stale_revision"));
        }
        match &edit.change {
            Replace(actions) => {
                if actions.len() > 256 {
                    return Ok(rejected("too_many_actions"));
                }
                if let Err(reason) = w.validate(actions) {
                    return Ok(rejected(reason));
                }
            }
            Skip if !r.paused => return Ok(rejected("not_paused")),
            Resume if !r.paused && !r.pause_after => return Ok(rejected("not_paused")),
            _ if p.queue.is_empty() => return Ok(rejected("empty_queue")),
            _ => {}
        }
        w.now = now;
        let p = &mut w.pilots[id];
        let head = p.record.queue_cursor;
        let end = p.record.queue_end;
        let cancelled = match &edit.change {
            Cancel(pos) => Some(*pos..*pos + 1),
            Skip => Some(head..head + 1),
            Clear | Replace(_) => Some(head..end),
            ClearTail => Some(head + 1..end),
            _ => None,
        };
        if let Some(range) = cancelled.filter(|r| !r.is_empty()) {
            db.execute(
                "INSERT INTO queue_cancellations VALUES(?,?,?)",
                params![id as i64, range.start as i64, range.end as i64],
            )?;
            if range.start == head {
                if let Some((at, seq)) = p.deadline.take() {
                    w.due.remove(&std::cmp::Reverse((at, seq, id)));
                }
                p.record.failure = None;
                p.record.last_gather = None;
                p.record.pause_after = false;
                if matches!(edit.change, Clear | Replace(_)) {
                    p.queue.clear();
                    p.record.cancelled.clear();
                    p.record.queue_cursor = end;
                } else {
                    p.pop_head();
                }
            } else {
                if matches!(edit.change, ClearTail) {
                    p.queue.truncate(1);
                    p.record.cancelled.clear();
                } else {
                    let index = p
                        .ids()
                        .position(|pos| pos == range.start)
                        .expect("validated pending action");
                    p.queue.remove(index);
                }
                let holes = &mut p.record.cancelled;
                let index = holes.partition_point(|r| r.start > range.start);
                holes.insert(index, range);
            }
        }
        match edit.change {
            Pause => p.record.pause_after = !p.record.paused,
            Resume | Skip => {
                p.record.paused = false;
                p.record.pause_after = false;
                p.record.failure = None;
            }
            _ => {}
        }
        if p.queue.is_empty() {
            p.record.paused = false;
            p.record.pause_after = false;
        }
        if let Replace(actions) = &edit.change {
            w.submit(id, actions).map_err(anyhow::Error::msg)?;
            schema::append(
                &mut db.prepare_cached(schema::APPEND_SQL)?,
                id,
                w.pilots[id].record.queue_end,
                actions.len(),
                None,
                Some(&wire::encode(&json!(actions))),
            )?;
        } else {
            p.record.revision += 1;
            w.schedule(id);
        }
        let p = &w.pilots[id];
        db.execute(
            "DELETE FROM queue_batches WHERE pilot=? AND end_pos<=?",
            params![id as i64, p.record.queue_cursor as i64],
        )?;
        super::pilot_blocks::save(db, w, &[id])?;
        *cursor += 1;
        let event = json!({"type":"queue_edited","cursor":*cursor,"at_ms":now,"pilot":id,"edit":edit,"revision":p.record.revision,"pilot_state":Self::pilot_state(w,id)});
        let data = wire::encode(&event);
        db.execute(
            "INSERT INTO events(id,data) VALUES(?,?)",
            params![*cursor, data],
        )?;
        db.execute(
            "INSERT INTO receipts(pilot,key_id,edit) VALUES(?,?,?)",
            params![
                id as i64,
                receipts::Keys::new(db, &[])?.intern(db, key)?,
                data
            ],
        )?;
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Change::*;
    fn edit(revision: u64, change: Change) -> Edit {
        Edit {
            pilot: 0,
            revision,
            change,
            request_id: crate::store::test_key(format!("edit-{revision}")),
        }
    }
    fn setup(s: &mut Store) -> Result<()> {
        s.submit(
            0,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("plan"),
                actions: vec![Action::Undock, Action::Dock, Action::Sell, Action::Undock],
            },
        )?;
        Ok(())
    }
    #[test]
    fn packed_edit_keys_conflict_with_orders_after_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("edit.sqlite");
        let mut store = Store::open(&path)?;
        setup(&mut store)?;
        let key = "000000000000000000000000000000aa";
        let pause = || Edit {
            request_id: crate::store::test_key(key),
            ..edit(1, Pause)
        };
        let first = store.edit_queue(1, pause())?;
        assert!(first.get("error").is_none());
        drop(store);
        let mut store = Store::open(path)?;
        assert_eq!(store.edit_queue(2, pause())?, first);
        let batch = |id: String| Batch {
            pilot: 0,
            request_id: crate::store::test_key(id),
            actions: vec![Action::Dock],
        };
        assert_eq!(store.submit(2, batch(key.into()))?, Submission::Conflict);
        for id in [
            key.to_uppercase(),
            "+00000000000000000000000000000aa".into(),
            "000000000000000000000000000000ab".into(),
            "x\0y".into(),
        ] {
            let reply = store.submit(2, batch(id.clone()))?;
            assert!(matches!(reply, Submission::Accepted(_)));
            assert_eq!(store.submit(2, batch(id))?, reply);
        }
        Ok(())
    }
    #[test]
    fn pause_cancel_reload_and_resume() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("queue.sqlite");
        let mut s = Store::open(&path)?;
        setup(&mut s)?;
        let first = s.edit_queue(100, edit(1, Pause))?;
        assert_eq!(s.due(), Some(1000));
        s.advance(1000)?;
        assert_eq!(s.due(), None);
        assert_eq!(
            s.edit_queue(1001, edit(2, Clear))?["error"],
            "stale_revision"
        );
        s.edit_queue(1002, edit(3, Cancel(2)))?;
        drop(s);
        let mut s = Store::open(path)?;
        assert_eq!(s.edit_queue(1100, edit(1, Pause))?, first);
        assert_eq!(
            s.inspect_queue(0)["entries"],
            json!([{"id":1,"action":"Dock"},{"id":3,"action":"Undock"}])
        );
        s.edit_queue(1200, edit(4, Resume))?;
        s.advance(3200)?;
        assert_eq!(s.due(), None);
        assert_eq!(s.state()["pilots"][0]["queue_cursor"], 4);
        assert_eq!(
            s.edit_queue(3200, edit(7, Cancel(2)))?["error"],
            "already_cancelled"
        );
        assert_eq!(
            s.edit_queue(3200, edit(7, Cancel(1)))?["error"],
            "already_completed"
        );
        Ok(())
    }
    #[test]
    fn replace_and_skip_failure_without_stale_deadlines() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        setup(&mut s)?;
        let replace = || edit(1, Replace(vec![Action::Sell, Action::Undock]));
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON clock BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.edit_queue(200, replace()).is_err());
        assert_eq!(s.due(), Some(1000));
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.edit_queue(200, replace())?;
        s.advance(450)?;
        assert_eq!(s.inspect_queue(0)["failure"], "InsufficientCargo");
        s.edit_queue(500, edit(3, Skip))?;
        assert_eq!(s.due(), Some(1500));
        s.advance(1500)?;
        assert_eq!(s.inspect_queue(0)["entries"], json!([]));
        assert_eq!(s.due(), None);
        Ok(())
    }
    #[test]
    fn clear_tail_preserves_running_deadline_and_future_appends() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        setup(&mut s)?;
        s.edit_queue(100, edit(1, ClearTail))?;
        s.submit(
            200,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("next"),
                actions: vec![Action::Dock],
            },
        )?;
        assert_eq!(s.due(), Some(1000));
        s.advance(1000)?;
        assert_eq!(s.inspect_queue(0)["entries"][0]["id"], 4);
        s.edit_queue(1200, edit(4, Clear))?;
        assert_eq!(s.due(), None);
        assert_eq!(s.inspect_queue(0)["entries"], json!([]));
        Ok(())
    }
}
