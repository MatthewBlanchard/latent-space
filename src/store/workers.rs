//! Equal-time navigation waves. Workers borrow disjoint pilot queues and a
//! read-only galaxy. The writer keeps ownership of time, ordinals and SQLite.
use super::*;
use rayon::prelude::*;
use std::sync::OnceLock;

// Amortize header and observation encoding first. Only wake other cores
// when each can process a useful chunk of the same deadline.
pub(super) const MIN_BATCH: usize = 32;
const PARALLEL_THRESHOLD: usize = 192;

fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let n = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4);
        #[cfg(feature = "fleet-bench")]
        let n = std::env::var("AGENTIC_BENCH_WORKERS")
            .ok()
            .map_or(n, |v| v.parse::<usize>().unwrap_or(n).clamp(1, n));
        if n < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .thread_name(|i| format!("system-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

fn independent(w: &World, p: &Pilot) -> bool {
    // Arrivals in wild systems can mutate hive state in queue order.
    if !matches!(p.queue.front(), Some(Action::Dock))
        && w.catalog
            .frontier
            .as_ref()
            .is_some_and(|r| p.record.system() >= r.core)
    {
        return false;
    }
    matches!(
        p.queue.front(),
        Some(Action::Fly(_) | Action::Dock | Action::Undock)
    ) && p
        .record
        .profile
        .as_ref()
        .is_none_or(|v| v.target.is_none() && v.flight.is_none())
}

pub(super) fn ready(w: &World) -> bool {
    let Some((at, id)) = w.queue_head() else {
        return false;
    };
    // Facilities and frontier jobs have already been drained by the writer.
    if w.next_due_ms() != Some(at) || !independent(w, &w.pilots[id]) {
        return false;
    }
    #[cfg(not(feature = "scheduler-bench"))]
    {
        use std::cmp::Reverse;
        let Some(Reverse((last, _, _))) = w.due.iter().rev().nth(MIN_BATCH - 1) else {
            return false;
        };
        if *last != at {
            return false;
        }
    }
    true
}

type Job<'a> = ((u32, bool), usize, usize, &'a mut Pilot);

pub(super) struct Output {
    pub id: usize,
    pub moved: bool,
    pub event: Vec<u8>,
    pub private: Option<Vec<u8>>,
}
pub(super) fn run(
    w: &mut World,
    limit: usize,
    cursor: i64,
    streaming: bool,
) -> Result<Vec<Output>> {
    let at = w.queue_due().unwrap();
    w.now = at;
    let mut ids = Vec::with_capacity(limit);
    let mut observations = BTreeMap::new();
    // Stop at the first shared-state operation, even in the same system.
    let mut budget = limit;
    while let Some((due, id)) = w.queue_head() {
        let p = &w.pilots[id];
        if due != at || !independent(w, p) {
            break;
        }
        // Do not split off a tiny second transaction for the end of a
        // navigation wave. Preserve the first boundary of large waves.
        if ids.len() == budget {
            let extra = history::MAX_EVENTS as usize;
            #[cfg(feature = "scheduler-bench")]
            let fits = w.due.short_tail(at, extra);
            #[cfg(not(feature = "scheduler-bench"))]
            let fits = w
                .due
                .iter()
                .rev()
                .nth(extra)
                .is_none_or(|std::cmp::Reverse((next, ..))| *next != at);
            if budget != limit || !fits {
                break;
            }
            budget += extra;
            ids.reserve_exact(extra);
        }
        let system = p.record.system();
        let org = p.record.org;
        let key = (system, w.surveyed(org, system));
        if w.catalog.frontier.is_some() {
            observations
                .entry(key)
                .or_insert_with(|| wire::encode(&w.observation(system, org)));
        }
        ids.push((id, ids.len(), key));
        w.due.pop_last();
    }
    let catalog = &w.catalog;
    let galaxy = w.industry.frontier.as_deref();
    let mut prefix = wire::Record::new();
    prefix.typed("delivered", &w.delivered())?;
    prefix.typed("ore_balance", &w.ore_balance())?;
    prefix.typed("field_ore", &w.field["ore"])?;
    prefix.typed("field", &w.field)?;
    prefix.typed("depot", &w.depot)?;
    // Borrow only the due pilots. No scan, pilot copies or queue clones.
    ids.sort_unstable_by_key(|v| v.0);
    let mut tail = &mut w.pilots[..];
    let mut base = 0;
    let mut jobs = Vec::with_capacity(ids.len());
    for (id, index, key) in ids {
        let (_, rest) = tail.split_at_mut(id - base);
        let (pilot, rest) = rest.split_first_mut().unwrap();
        tail = rest;
        base = id + 1;
        jobs.push((key, index, id, pilot));
    }
    jobs.sort_unstable_by_key(|(key, index, ..)| (key.0, *index));
    let simulate = |job: Job<'_>| -> Result<(usize, Output)> {
        let ((system, surveyed), index, id, p) = job;
        p.deadline = None;
        let action = p.queue[0].clone();
        let action_id = p.record.queue_cursor;
        let outcome = p.navigate(&action, catalog, galaxy, at);
        p.finish_action(&outcome, false);
        let moved = outcome.is_ok();
        let receipt = crate::Receipt {
            action_id: Some(action_id),
            weapon: None,
            encounter: None,
            motion: false,
            continuing: false,
            refuel: None,
            fill: None,
            at_ms: at,
            pilot: id,
            action: Some(action),
            outcome,
            moved: Default::default(),
        };
        let mut event = wire::Record::with_capacity(1024);
        event.typed("type", "result")?;
        event.typed("cursor", &(cursor + 1 + index as i64))?;
        event.append_fields(&prefix);
        if !p.record.docked
            && let Some(bytes) = observations.get(&(system, surveyed))
        {
            event.encoded("observation", &bytes[1..]);
        }
        let mut private = streaming.then(|| wire::Record::with_capacity(640));
        let bytes = event.typed("receipt", &receipt)?;
        if let Some(v) = &mut private {
            v.encoded("receipt", bytes);
        }
        let bytes = event.typed("pilot_state", &Store::view(p, catalog, at))?;
        if let Some(v) = &mut private {
            v.encoded("state", bytes);
        }
        Ok((
            index,
            Output {
                id,
                moved,
                event: event.finish(),
                private: private.map(wire::Record::finish),
            },
        ))
    };
    let mut results: Vec<_> = if jobs.len() >= PARALLEL_THRESHOLD
        && let Some(pool) = pool()
    {
        pool.install(|| {
            jobs.into_par_iter()
                .with_min_len(64)
                .map(simulate)
                .collect::<Result<Vec<_>>>()
        })?
    } else {
        jobs.into_iter().map(simulate).collect::<Result<Vec<_>>>()?
    };
    results.sort_unstable_by_key(|v| v.0);
    Ok(results.into_iter().map(|v| v.1).collect())
}

#[cfg(test)]
mod tests;
