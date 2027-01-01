//! Isolate repeat fleet admissions after the first queue revision, without sockets.
mod fixture;
use agentic_space::{
    Action,
    store::{Batch, Store, Submission},
};
use anyhow::{Result, ensure};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn main() -> Result<()> {
    for group in [100, 10000] {
        for shared in [true, false] {
            let dir = tempfile::tempdir_in("target")?;
            let path = dir.path().join("probe.sqlite");
            drop(fixture::pilots(&path, 10000)?);
            let mut store = Store::open(&path)?;
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() - 100;
            let mut ack = Vec::new();
            let mut indexed = Vec::new();
            let mut saved = None;
            // Hold simulation time fixed. Each pilot appends to its existing queue.
            for wave in 0..=10 {
                let batches: Vec<_> = (0..10000)
                    .map(|pilot| Batch {
                        pilot,
                        actions: vec![Action::Undock, Action::Dock],
                        request_id: if shared {
                            format!("{:012x}:wave", stamp + wave)
                        } else {
                            format!("{:012x}{pilot:032x}", stamp + wave)
                        },
                    })
                    .collect();
                for part in batches.chunks(group) {
                    let start = Instant::now();
                    let mut response = None;
                    store
                        .submit_with_receipts(0, part, |r| response = Some((start.elapsed(), r)))?;
                    let elapsed = start.elapsed();
                    let (reply, rows) = response.unwrap();
                    ensure!(
                        rows.len() == part.len()
                            && rows.iter().all(|r| matches!(r, Submission::Accepted(_)))
                    );
                    if wave != 0 {
                        ack.push(reply.as_micros());
                        indexed.push(elapsed.as_micros());
                    }
                    if saved.is_none() {
                        saved = Some((
                            part.iter()
                                .map(|b| Batch {
                                    pilot: b.pilot,
                                    actions: b.actions.clone(),
                                    request_id: b.request_id.clone(),
                                })
                                .collect::<Vec<_>>(),
                            rows,
                        ));
                    }
                }
            }
            ensure!(store.cursor() == 110000);
            drop(store);
            let mut reopened = Store::open(&path)?;
            let (first, rows) = saved.unwrap();
            ensure!(reopened.submit_encoded(0, &first)? == rows && reopened.cursor() == 110000);
            for (stage, mut v) in [("receipt", ack), ("indexed", indexed)] {
                v.sort_unstable();
                println!(
                    "group={group} shared={shared} stage={stage} total_us={} p95_us={} p99_us={}",
                    v.iter().sum::<u128>(),
                    v[(v.len() * 95).div_ceil(100) - 1],
                    v[(v.len() * 99).div_ceil(100) - 1]
                );
            }
        }
    }
    Ok(())
}
