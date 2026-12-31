//! Isolate the pilot deadline index from the rest of the simulation.
use agentic_space::scheduler::{Deadlines, Key};
use std::{
    cmp::Reverse,
    hint::black_box,
    time::{Duration, Instant},
};

const PILOTS: usize = 10_000;
const N: usize = 500_000;
const BACKENDS: [&str; 3] = ["tree", "heap", "wheel"];

fn delay(seq: u64, burst: bool) -> u64 {
    if burst {
        1000
    } else {
        // Deterministic 1 ms to 90 s, crossing the wheel's 64 s horizon.
        1 + seq.wrapping_mul(0x9e3779b97f4a7c15).rotate_left(19) % 90_000
    }
}

fn run(
    name: &str,
    systems: usize,
    burst: bool,
    edits: bool,
    mut check: impl FnMut(Key),
) -> Duration {
    let per = PILOTS / systems;
    let mut queues: Vec<_> = (0..systems).map(|_| Deadlines::new(name)).collect();
    let mut live: Vec<_> = (0..PILOTS)
        .map(|id| {
            let key = Reverse((delay(id as u64, burst), id as u64, id));
            queues[id / per].insert(key);
            key
        })
        .collect();
    let mut seq = PILOTS as u64;
    let start = Instant::now();
    for i in 0..N {
        let system = i % systems;
        let queue = &mut queues[system];
        let Reverse((at, _, id)) = black_box(queue.last().unwrap());
        let key = queue.pop_last().unwrap();
        check(key);
        live[id] = Reverse((at + delay(seq, burst), seq, id));
        queue.insert(live[id]);
        seq += 1;
        if edits && (i / systems + system).is_multiple_of(5) {
            let target =
                system * per + ((seq.wrapping_mul(0x9e3779b97f4a7c15) >> 32) as usize % per);
            queue.remove(&live[target]);
            live[target] = Reverse((at + delay(seq, false), seq, target));
            queue.insert(live[target]);
            seq += 1;
        }
    }
    let elapsed = start.elapsed();
    // Include surviving deadlines in equivalence checks outside the timer.
    for mut queue in queues {
        while let Some(key) = queue.pop_last() {
            check(key)
        }
    }
    elapsed
}

fn main() {
    for systems in [1, 1000] {
        for (label, burst, edits) in [
            ("burst", true, false),
            ("varied", false, false),
            ("edits", false, true),
        ] {
            let mut reference = Vec::with_capacity(N + PILOTS);
            run("tree", systems, burst, edits, |k| reference.push(k));
            assert_eq!(reference.len(), N + PILOTS);
            for name in BACKENDS {
                let mut expected = reference.iter();
                run(name, systems, burst, edits, |k| {
                    assert_eq!(Some(&k), expected.next())
                });
                assert_eq!(expected.next(), None);
            }
            let mut samples = [Vec::new(), Vec::new(), Vec::new()];
            for trial in 0..6 {
                for index in 0..3 {
                    let which = (trial + index) % 3;
                    let time = run(BACKENDS[which], systems, burst, edits, |k| {
                        black_box(k);
                    });
                    samples[which].push(time.as_secs_f64() * 1e9 / N as f64);
                }
            }
            let ns = samples.map(|mut s| {
                s.sort_by(f64::total_cmp);
                (s[2] + s[3]) / 2.
            });
            println!(
                "{systems} {label} tree {:.1} heap {:.1} wheel {:.1} ns per completion",
                ns[0], ns[1], ns[2]
            );
        }
    }
}
