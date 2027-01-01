//! Linux, fixed simulated admissions. Run tests/settlement-fixture.mjs first.
//! No sockets, clock sleeps or checkpoint worker in the measured interval.
use agentic_space::{
    Action,
    store::{Batch, Store, Submission, take_commit_timing},
};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

fn meter(path: &str, label: &str) -> Result<u64> {
    Ok(fs::read_to_string(path)?
        .lines()
        .find_map(|l| l.strip_prefix(label))
        .and_then(|s| s.split_whitespace().next())
        .context("missing process counter")?
        .parse()?)
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let fixture = PathBuf::from(args.next().context("missing fixture directory")?);
    let group: usize = args.next().context("missing group size")?.parse()?;
    ensure!(matches!(group, 100 | 200 | 10000));
    let dir = tempfile::tempdir_in(&fixture)?;
    let path = dir.path().join("world.sqlite");
    fs::copy(fixture.join("seed.sqlite"), &path)?;
    let mut store = Store::open(&path)?;
    let actions: Vec<Vec<Action>> =
        serde_json::from_slice(&fs::read(fixture.join("actions.json"))?)?;
    ensure!(actions.len() == 10000);
    let key = agentic_space::store::request_id("settlements");
    let orders = actions
        .into_iter()
        .enumerate()
        .map(|(pilot, actions)| Batch {
            pilot,
            actions,
            request_id: key.clone(),
        })
        .collect::<Vec<_>>();
    let count = Arc::new(Mutex::new(0usize));
    let marks = count.clone();
    store.on_results(move |rows| *marks.lock().unwrap() += rows.len());
    let old = meter("/proc/self/io", "wchar:")?;
    let written = meter("/proc/self/io", "write_bytes:")?;
    take_commit_timing();
    let start = Instant::now();
    let mut times = vec![];
    let mut replies = vec![];
    let seed: u64 = args.next().context("missing seed")?.parse()?;
    ensure!((1..=10).contains(&seed));
    let variant = args.next().context("expected grid or next")?;
    let mut rand = seed;
    let mut jitter = |max: u64| {
        rand = rand.wrapping_mul(6364136223846793005).wrapping_add(1);
        (rand >> 32) % max
    };
    for (i, b) in orders.chunks(group).enumerate() {
        let now = (i * group / 10) as u64 + seed * 7 + jitter(7);
        let t = Instant::now();
        store.submit_with_receipts(now, b, |a| {
            replies.push(t.elapsed().as_micros());
            assert_eq!(a.len(), group);
            assert!(a.iter().all(|r| matches!(r, Submission::Accepted(_))));
        })?;
    }
    // Paced submissions above already catch up every 10 or 20 ms.
    let mut delay = vec![];
    let mut wake_and_work = vec![];
    while let Some(first) = store.due().filter(|x| *x <= 90000) {
        let grid = first.next_multiple_of(50);
        let at = match variant.as_str() {
            "grid" => grid,
            "next" => store.next_wake().unwrap(),
            _ => anyhow::bail!("expected grid or next"),
        } + 1
            + jitter(2);
        delay.push(at - first);
        let t = Instant::now();
        store.advance(at)?;
        let work = t.elapsed().as_micros();
        times.push(work);
        wake_and_work.push(work + u128::from(at - first) * 1000);
    }
    let wall = start.elapsed().as_secs_f64();
    delay.sort_unstable();
    wake_and_work.sort_unstable();

    let (commits, _) = take_commit_timing();
    let writes = meter("/proc/self/io", "wchar:")? - old;
    let charged = meter("/proc/self/io", "write_bytes:")? - written;
    let peak = meter("/proc/self/status", "VmHWM:")?;
    ensure!(*count.lock().unwrap() == 210748);
    let cursor = store.cursor();
    drop(store);
    let store = Store::open(&path)?;
    ensure!(cursor == store.cursor());
    let state = store.state();
    ensure!(
        state["pilots"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["pending"] == 0)
    );
    // Compare recovered state and the retained completion history across builds.
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&state)?);
    let mut next = cursor - 100000 + 1;
    while next <= cursor {
        let page = store.replay_page(next)?;
        ensure!(!page.is_empty());
        for packet in page {
            hash.update((packet.len() as u64).to_le_bytes());
            hash.update(packet);
            next += 1;
        }
    }
    let digest = hash.finalize();
    times.sort_unstable();
    replies.sort_unstable();
    let pct = |v: &[u128], p: usize| v[(v.len() * p).div_ceil(100) - 1];
    eprintln!(
        "wake plus advance p99 us {}",
        wake_and_work[wake_and_work.len() * 99 / 100]
    );
    print!(
        "seed={seed} variant={variant} wake_p95={} ",
        delay[delay.len() * 95 / 100]
    );
    println!(
        "group={group} wall={wall:.4} commits={commits} write_chars={writes} charged={charged} peak_KiB={peak} events={cursor} ack_us={:?} advance_us={:?} hash={digest:x}",
        [pct(&replies, 95), pct(&replies, 99)],
        [pct(&times, 95), pct(&times, 99)]
    );
    Ok(())
}
