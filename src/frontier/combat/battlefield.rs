//! In-memory experiment only. Run with cargo test --release --lib poi_bench -- --ignored --nocapture
use super::*;
use std::{collections::BinaryHeap, hint::black_box, time::Instant};

type Site = (u32, Place);
const RANGE: f64 = 10_000.;
const MAX_SPEED: f64 = 900.;
const ACCEL: f64 = 450.;
#[derive(Default, Clone, Copy)]
struct Body {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
}

impl Body {
    fn separation(self, other: Self) -> f64 {
        (self.x - other.x).powi(2) + (self.y - other.y).powi(2)
    }

    // Accelerate towards a preferred orbit. No search for a new enemy: a
    // neutral or a ship whose target died just continues on its last course.
    fn steer(self, target: Option<Self>, dt: f64) -> Self {
        let mut next = self;
        if let Some(q) = target {
            let d = self.separation(q).sqrt().max(1.);
            let (x, y) = ((q.x - self.x) / d, (q.y - self.y) / d);
            let inward = ((d - 2400.) * 0.6).clamp(-800., 800.);
            let tangent = (MAX_SPEED.powi(2) - inward * inward).sqrt();
            let ax = inward * x - tangent * y - self.vx;
            let ay = inward * y + tangent * x - self.vy;
            let gain = (ACCEL * dt / (ax * ax + ay * ay).sqrt().max(1.)).min(1.);
            next.vx += ax * gain;
            next.vy += ay * gain;
        }
        next.x += next.vx * dt;
        next.y += next.vy * dt;
        next
    }
}

struct Field {
    residents: Vec<usize>,
    waiting: Vec<(usize, usize, u64)>,
    active: bool,
}
struct Physics {
    fields: BTreeMap<Site, Field>,
    due: BinaryHeap<Reverse<(u64, Site)>>,
    bodies: Vec<Body>,
    scratch: Vec<Body>,
    period: u64,
    updates: u64,
    wakes: u64,
}
fn site(w: &World, id: usize) -> Site {
    let p = &w.pilots[id].record;
    (p.system(), p.place)
}
impl Physics {
    fn new(w: &World, period: u64, far: bool) -> Self {
        let mut fields = BTreeMap::new();
        let mut bodies = vec![Body::default(); w.pilots.len()];
        for (id, p) in w.pilots.iter().enumerate() {
            if p.record.docked {
                continue;
            }
            fields
                .entry(site(w, id))
                .or_insert_with(|| Field {
                    residents: vec![],
                    waiting: vec![],
                    active: false,
                })
                .residents
                .push(id);
            // Pair positions are deterministic. The close control starts
            // inside range, the approach workload starts outside it.
            let pair = id / 200 * 100 + id % 100;
            let sign = if id % 200 < 100 { -1. } else { 1. };
            let x = if far {
                6500. + (pair * 73 % 1800) as f64
            } else {
                3000.
            };
            bodies[id] = Body {
                x: x * sign,
                y: (pair * 719 % 20_000) as f64,
                vy: 30. * sign,
                ..Body::default()
            };
        }
        Self {
            fields,
            bodies,
            scratch: vec![],
            period,
            due: BinaryHeap::new(),
            updates: 0,
            wakes: 0,
        }
    }

    fn activate(&mut self, w: &World, id: usize) {
        let key = site(w, id);
        let f = self.fields.get_mut(&key).unwrap();
        if !f.active {
            f.active = true;
            self.due.push(Reverse((w.now + self.period, key)));
        }
    }

    // Roster is fixed for this experiment except for losses. Read old
    // positions in the first pass so pilot ID does not determine movement.
    fn tick(&mut self, w: &mut World) {
        let Reverse((at, key)) = self.due.pop().unwrap();
        let f = self.fields.get_mut(&key).unwrap();
        self.wakes += 1;
        f.residents
            .retain(|&i| !w.pilots[i].record.docked && site(w, i) == key);
        self.scratch.clear();
        let mut active = false;
        for &id in &f.residents {
            let target = match w.pilots[id].record.profile.as_ref().and_then(|p| p.target) {
                Some(Aim::Pilot(t)) if w.in_range(id, Aim::Pilot(t)) => {
                    active = true;
                    Some(self.bodies[t])
                }
                _ => None,
            };
            self.scratch
                .push(self.bodies[id].steer(target, self.period as f64 / 1000.));
        }
        f.active = active;
        if active {
            for (&id, &body) in f.residents.iter().zip(&self.scratch) {
                self.bodies[id] = body;
            }
            self.updates += f.residents.len() as u64;
            self.due.push(Reverse((at + self.period, key)));
        }
        // Positions cannot change between motion samples. Keep out-of-range
        // guns here and put them back on the weapon clock only at entry.
        f.waiting.retain(|&(id, target, first)| {
            if w.pilots[id].record.profile.as_ref().unwrap().target != Some(Aim::Pilot(target)) {
                return false;
            }
            if w.in_range(id, Aim::Pilot(target))
                && self.bodies[id].separation(self.bodies[target]) > RANGE * RANGE
            {
                return true;
            }
            // Keep the original sample phase, including for staggered locks.
            let next = first + (at - first).div_ceil(self.period) * self.period;
            w.weapons.insert(weapon_key(next, id));
            w.pilots[id].record.profile_mut().weapon_ready_ms = next;
            false
        });
    }

    // A ready weapon just outside reach waits for the next motion sample.
    // This is a benchmark adapter, not a persisted change to the live clock.
    fn wait_for_range(&mut self, w: &mut World, at: u64, parked: bool) -> bool {
        let Some(&(due, _, id)) = w.weapons.first() else {
            return false;
        };
        if due != at || w.queue_due() == Some(at) {
            return false;
        }
        let Some(Aim::Pilot(t)) = w.pilots[id].record.profile.as_ref().unwrap().target else {
            return false;
        };
        if !w.in_range(id, Aim::Pilot(t))
            || self.bodies[id].separation(self.bodies[t]) <= RANGE * RANGE
        {
            return false;
        }
        w.weapons.pop_first();
        if parked {
            self.fields
                .get_mut(&site(w, id))
                .unwrap()
                .waiting
                .push((id, t, at));
        } else {
            w.weapons.insert(weapon_key(at + self.period, id));
            w.pilots[id].record.profile_mut().weapon_ready_ms = at + self.period;
        }
        true
    }
}

fn fixture(n: usize, per_site: usize) -> World {
    let mut w = World::new(vec![Pilot::new(0); n]);
    for (id, p) in w.pilots.iter_mut().enumerate() {
        let index = id / per_site;
        p.record.org = id / 100;
        p.record.docked = false;
        p.record.profile_mut().system = 100 + (index / 2) as u32;
        p.record.place = if index % 2 == 0 {
            Place::Port
        } else {
            Place::Field
        };
    }
    w
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    shots: usize,
    losses: usize,
    last_shot: u64,
    trace: u64,
}
struct Sample {
    outcome: Outcome,
    updates: u64,
    wakes: u64,
    windows: Vec<u128>,
    elapsed: f64,
    cpu: f64,
}

#[cfg(target_os = "linux")]
fn cpu_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is writable for the duration of this call.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) },
        0
    );
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

#[cfg(not(target_os = "linux"))]
fn cpu_ns() -> u64 {
    0
}

fn run(mut w: World, fighters: usize, period: u64, paced: bool, far: bool, parked: bool) -> Sample {
    let mut physics = (period != 0).then(|| Physics::new(&w, period, far));
    let mut outcome = Outcome {
        shots: 0,
        losses: 0,
        last_shot: 0,
        trace: 0,
    };
    let mut issued = 0;
    let mut windows = Vec::new();
    let mut bucket = 0;
    let cpu = cpu_ns();
    let start = Instant::now();
    let mut begin = start;
    loop {
        // Spread paired orders over 3 s, or submit the entire burst at t=0.
        let order = if issued == fighters {
            u64::MAX
        } else if paced {
            issued as u64 * 3000 / fighters as u64
        } else {
            0
        };
        let motion = physics
            .as_ref()
            .and_then(|p| p.due.peek().map(|Reverse((at, _))| *at))
            .unwrap_or(u64::MAX);
        let at = order.min(motion).min(w.next_due_ms().unwrap_or(u64::MAX));
        if at == u64::MAX {
            break;
        }
        assert!(at < 60_000, "unresolved target");
        if at / 100 != bucket {
            windows.push(begin.elapsed().as_nanos());
            begin = Instant::now();
            bucket = at / 100;
        }
        if at == order {
            w.now = at;
            let pair = issued / 2;
            let id = pair / 100 * 200 + pair % 100 + issued % 2 * 100;
            let enemy = if id % 200 < 100 { id + 100 } else { id - 100 };
            w.submit(
                id,
                &[Action::Frontier(Box::new(Command::Target(Some(
                    Aim::Pilot(enemy),
                ))))],
            )
            .unwrap();
            issued += 1;
        } else if at == motion {
            physics.as_mut().unwrap().tick(&mut w);
        } else {
            if physics
                .as_mut()
                .is_some_and(|p| p.wait_for_range(&mut w, at, parked))
            {
                continue;
            }
            let r = w.step().unwrap();
            assert!(r.outcome.is_ok());
            if let Some(shot) = r.weapon {
                outcome.shots += 1;
                outcome.last_shot = at;
                outcome.trace =
                    outcome.trace.rotate_left(11) ^ at.wrapping_mul(65537) ^ (r.pilot as u64);
                assert_eq!(shot.damage, 25);
            } else if let Some(p) = physics.as_mut() {
                p.activate(&w, r.pilot);
            }
        }
    }
    windows.push(begin.elapsed().as_nanos());
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    let cpu = (cpu_ns() - cpu) as f64 / 1e6;
    outcome.losses = w.pilots.iter().filter(|p| p.record.docked).count();
    assert_eq!(outcome.losses, fighters / 2);
    if let Some(p) = &physics {
        assert!(p.fields.values().all(|f| !f.active && f.waiting.is_empty()));
        black_box(&p.bodies);
    }
    Sample {
        outcome,
        updates: physics.as_ref().map_or(0, |p| p.updates),
        wakes: physics.as_ref().map_or(0, |p| p.wakes),
        windows,
        elapsed,
        cpu,
    }
}

#[test]
fn independent_pairs_and_bystanders() {
    let mut w = fixture(800, 600);
    w.pilots[400].record.docked = true;
    let mut sim = Physics::new(&w, 100, false);
    let neutral = sim.bodies[401];
    let dormant = sim.bodies[600];
    for (a, b) in [(0, 100), (200, 300)] {
        w.set_target(a, Some(Aim::Pilot(b))).unwrap();
        sim.activate(&w, a);
    }
    assert_eq!(sim.due.len(), 1);
    w.clear_target(0);
    sim.tick(&mut w);
    assert_eq!(sim.updates, 599);
    assert_eq!(sim.bodies[0].x, -3000.);
    assert!(sim.bodies[200].x > -3000.);
    assert_eq!(sim.bodies[401].y, neutral.y + neutral.vy * 0.1);
    assert_eq!(sim.bodies[600].y, dormant.y);
    w.clear_target(200);
    sim.tick(&mut w);
    assert!(sim.due.is_empty());
}

#[test]
fn approach_delays_first_hit_and_close_matches_control() {
    let w = fixture(600, 400);
    let base = run(w.clone(), 400, 0, false, false, true);
    assert_eq!(
        base.outcome,
        run(w.clone(), 400, 100, false, false, true).outcome
    );
    let far = run(w.clone(), 400, 100, false, true, true);
    assert_eq!(far.outcome, run(w, 400, 100, false, true, false).outcome);
    assert!(far.outcome.last_shot > base.outcome.last_shot);
}

#[test]
#[ignore = "release CPU benchmark"]
fn poi_bench() {
    assert!(cfg!(target_os = "linux"), "CPU benchmark requires Linux");
    for (fighters, per_site) in [(200, 400), (10_000, 200), (10_000, 10_000)] {
        let w = fixture(10_000, per_site);
        for paced in [false, true] {
            let mut control = None;
            for (period, far, parked) in [
                (0, false, false),
                (200, false, true),
                (100, false, true),
                (100, true, false),
                (100, true, true),
            ] {
                let mut trials: Vec<_> = (0..5)
                    .map(|_| run(w.clone(), fighters, period, paced, far, parked))
                    .collect();
                trials.sort_by(|a, b| a.elapsed.total_cmp(&b.elapsed));
                let s = &trials[2];
                if period == 0 || (far && !parked) {
                    control = Some(s.outcome.clone());
                }
                assert!(trials.iter().all(|t| Some(&t.outcome) == control.as_ref()));
                let mut windows: Vec<_> = trials
                    .iter()
                    .flat_map(|s| s.windows.iter().copied())
                    .collect();
                windows.sort_unstable();
                let ms = |p: usize| windows[(windows.len() - 1) * p / 100] as f64 / 1e6;
                let mut cpus: Vec<_> = trials.iter().map(|s| s.cpu).collect();
                cpus.sort_by(f64::total_cmp);
                println!(
                    "fighters={fighters} residents={per_site} paced={paced} step={period} far={far} parked={parked} shots={} losses={} sim_ms={} cpu_ms={:.3} wall_ms={:.3} windows_p50/95/99/max_ms={:.3}/{:.3}/{:.3}/{:.3} moves={} wakes={}",
                    s.outcome.shots,
                    s.outcome.losses,
                    s.outcome.last_shot,
                    cpus[2],
                    s.elapsed,
                    ms(50),
                    ms(95),
                    ms(99),
                    ms(100),
                    s.updates,
                    s.wakes
                );
            }
        }
    }
}

mod convoy;
