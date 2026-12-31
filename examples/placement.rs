//! Isolate timer placement for one of four equally loaded workers.
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap},
    hint::black_box,
    time::Instant,
};

const PILOTS: usize = 2500;
const STEPS: usize = 250_000;
type Event = (u64, usize, u64, usize);

fn run(split: bool, systems: usize, burst: bool, mut observe: impl FnMut(Event)) -> f64 {
    let mut seed = 12345_u64;
    let mut delay = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        if burst {
            1000
        } else {
            1 + (seed >> 32) % 90000
        }
    };
    let mut local = vec![BTreeSet::new(); systems];
    let mut shared = BTreeSet::new();
    for id in 0..PILOTS {
        let system = id % systems;
        let at = delay();
        if split {
            local[system].insert(Reverse((at, id as u64, id)));
        } else {
            shared.insert(Reverse((at, system, id as u64, id)));
        }
    }
    let mut seq = PILOTS as u64;
    let end = seq + STEPS as u64;
    let mut heads = BinaryHeap::new();
    if split {
        for (s, q) in local.iter().enumerate() {
            let &Reverse((at, ..)) = q.last().unwrap();
            heads.push(Reverse((at, s)));
        }
    }
    let start = Instant::now();
    if split {
        while seq < end {
            let mut head = heads.peek_mut().unwrap();
            let Reverse((due, s)) = *head;
            let q = &mut local[s];
            // Refresh the outer heap once per system and timestamp.
            while seq < end {
                let &Reverse((at, old, id)) = q.last().unwrap();
                if at != due {
                    break;
                }
                q.pop_last();
                observe((at, s, old, id));
                q.insert(Reverse((at + delay(), seq, id)));
                seq += 1;
            }
            let &Reverse((next, ..)) = q.last().unwrap();
            *head = Reverse((next, s));
        }
    } else {
        while seq < end {
            let Reverse(event @ (at, s, _, id)) = shared.pop_last().unwrap();
            observe(event);
            shared.insert(Reverse((at + delay(), s, seq, id)));
            seq += 1;
        }
    }
    let ns = start.elapsed().as_nanos() as f64 / STEPS as f64;
    for (s, q) in local.into_iter().enumerate() {
        shared.extend(
            q.into_iter()
                .map(|Reverse((at, old, id))| Reverse((at, s, old, id))),
        );
    }
    for Reverse(event) in shared {
        observe(event);
    }
    ns
}

fn main() {
    for systems in [2, 250] {
        for burst in [true, false] {
            let mut trace = Vec::new();
            run(false, systems, burst, |e| trace.push(e));
            let mut expected = trace.into_iter();
            run(true, systems, burst, |e| {
                assert_eq!(expected.next(), Some(e))
            });
            assert_eq!(expected.next(), None);
            let mut times = [vec![], vec![]];
            for trial in 0..10 {
                for i in [trial % 2, 1 - trial % 2] {
                    times[i].push(run(i == 1, systems, burst, |e| {
                        black_box(e);
                    }));
                }
            }
            let [worker, system] = times.map(|mut t| {
                t.sort_by(f64::total_cmp);
                (t[4] + t[5]) / 2.
            });
            println!(
                "{systems} systems/worker burst={burst} ns/completion worker={worker:.1} system={system:.1}"
            );
        }
    }
}
