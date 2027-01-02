//! A convoy crossing an ambush, with several unrelated convoys per POI.
//! Role and hostility belong to this workload, not the production server.
use super::*;
use std::collections::HashMap;

const CELL: f64 = 4_000.;
const EXIT: f64 = 12_000.;
const STEPS: usize = 300;
#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    Cargo,
    Escort,
    Scout,
    Raider,
    Civilian,
}
use Role::*;
fn role(i: usize) -> Role {
    match i % 200 {
        0..20 => Cargo,
        20..44 => Escort,
        44..48 => Scout,
        100..132 => Raider,
        _ => Civilian,
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Orders {
    Guard,
    Intercept,
    Screen,
    Coordinate,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scan {
    Pairs,
    Grid,
    Shared,
}
#[derive(Default)]
struct Cell {
    ids: Vec<usize>,
    covered: u128,
}
#[derive(Default)]
struct Radar {
    cells: HashMap<(usize, i32, i32), Cell>,
    masks: Vec<u128>,
    candidates: u64,
}
fn cell(x: f64) -> i32 {
    (x / CELL).floor() as i32
}
impl Radar {
    // A bit per Org for the 100-Org fixture. Test exact circles even on cell
    // boundaries. Only skip a cell when the whole contents have been seen.
    fn sweep(&mut self, mode: Scan, ships: &[Body], live: &[bool], per: usize) {
        self.masks.resize(ships.len(), 0);
        self.masks.fill(0);
        if mode != Scan::Pairs {
            for c in self.cells.values_mut() {
                c.ids.clear();
                c.covered = 0;
            }
            for (id, b) in ships.iter().enumerate() {
                if live[id] {
                    self.cells
                        .entry((id / per, cell(b.x), cell(b.y)))
                        .or_default()
                        .ids
                        .push(id);
                }
            }
        }
        for (id, &b) in ships.iter().enumerate() {
            if !live[id] {
                continue;
            }
            let bit = 1u128 << (id / 100);
            let range = if role(id) == Scout { 9_000. } else { 4_000. };
            let mut see = |j: usize| {
                if mode == Scan::Shared && self.masks[j] & bit != 0 {
                    return true;
                }
                self.candidates += 1;
                if b.separation(ships[j]) <= range * range {
                    self.masks[j] |= bit;
                    return true;
                }
                false
            };
            let site = id / per;
            if mode == Scan::Pairs {
                for j in site * per..(site + 1) * per {
                    if live[j] {
                        see(j);
                    }
                }
            } else {
                for x in cell(b.x - range)..=cell(b.x + range) {
                    for y in cell(b.y - range)..=cell(b.y + range) {
                        let Some(c) = self.cells.get_mut(&(site, x, y)) else {
                            continue;
                        };
                        if c.covered & bit != 0 {
                            continue;
                        }
                        let mut all = true;
                        for &j in &c.ids {
                            all &= see(j);
                        }
                        if all && mode == Scan::Shared {
                            c.covered |= bit;
                        }
                    }
                }
            }
        }
        for (i, m) in self.masks.iter_mut().enumerate() {
            *m &= !(1u128 << (i / 100));
        }
    }
}

fn spawn(id: usize, per: usize, orders: Orders) -> Body {
    let pair = (id % per) / 200;
    let rand = |salt| (weapon_key(salt, id).1 % 2001) as f64 / 1000. - 1.;
    let (x, vx, width) = match role(id) {
        Cargo => (0., 480., 2200.),
        Escort => (800., 480., 2800.),
        Scout => (
            if matches!(orders, Orders::Screen | Orders::Coordinate) {
                5200.
            } else {
                0.
            },
            480.,
            3500.,
        ),
        Raider => (14600., -680., 3800.),
        Civilian => (if id % 200 < 100 { -6000. } else { 21600. }, 0., 16500.),
    };
    Body {
        x: x + rand(17) * 900. + (pair % 8) as f64 * 8_500.,
        y: rand(59) * width + (pair / 8) as f64 * 8_500.,
        vx,
        vy: 0.,
    }
}
#[derive(Debug, Default, PartialEq, Eq, Clone)]
struct ResultLog {
    delivered: usize,
    lost: usize,
    raiders: usize,
    guards: usize,
    shots: usize,
    sightings: u64,
    changes: u64,
    trace: u64,
}
struct Trial {
    result: ResultLog,
    cpu: f64,
    wall: f64,
    checks: u64,
    frames: Vec<u128>,
}
fn run_convoy(mut w: World, per: usize, orders: Orders, mode: Scan, save: bool) -> Trial {
    let n = w.pilots.len();
    assert!(n <= 10000 && n % per == 0 && per % 200 == 0);
    let mut ships: Vec<_> = (0..n).map(|id| spawn(id, per, orders)).collect();
    let mut live = vec![true; n];
    let mut moves = ships.clone();
    let mut radar = Radar::default();
    let mut seen = vec![0u128; n];
    let mut contacts = vec![Vec::new(); n / 100];
    let mut aim = vec![None; n];
    let mut reserved = vec![0u32; n];
    let mut log = ResultLog::default();
    let mut frames = vec![];
    let mut replay = Vec::new();
    let mut beams = vec![];
    let cpu = cpu_ns();
    let start = Instant::now();
    for frame in 0..STEPS {
        let t = Instant::now();
        let at = frame as u64 * 100;
        w.now = at;
        if frame % 5 == 0 {
            radar.sweep(mode, &ships, &live, per);
            for list in &mut contacts {
                list.clear();
            }
            for (j, &mask) in radar.masks.iter().enumerate() {
                log.sightings += u64::from(mask.count_ones());
                log.changes += u64::from((seen[j] ^ mask).count_ones());
                log.trace = log.trace.rotate_left(5) ^ (mask as u64) ^ ((mask >> 64) as u64);
                seen[j] = mask;
                // Only the designated rival is hostile. Contacts from other
                // convoys remain visible but are never automatically targeted.
                let rival = (j / 100) ^ 1;
                if mask & (1u128 << rival) != 0 && matches!(role(j), Raider | Cargo | Escort) {
                    contacts[rival].push(j);
                }
            }
            reserved.fill(0);
            for i in 0..n {
                if !live[i] || !matches!(role(i), Escort | Raider) {
                    continue;
                }
                let mut best = f64::INFINITY;
                aim[i] = None;
                for &j in &contacts[i / 100] {
                    let distance = ships[i].separation(ships[j]);
                    // Reserve only this volley. The escorts can finish wounded
                    // ships without wasting every gun on the same hull.
                    let score = if orders == Orders::Coordinate
                        && role(i) == Escort
                        && distance <= 3600. * 3600.
                    {
                        let hp = 100 - w.pilots[j].record.profile.as_ref().unwrap().damage;
                        if reserved[j] >= hp {
                            continue;
                        }
                        -1e9 + (hp - reserved[j]) as f64 * 1e6 + distance
                    } else if role(j) == Cargo {
                        distance * 0.30
                    } else {
                        distance
                    };
                    if score < best {
                        best = score;
                        aim[i] = Some(j);
                    }
                }
                if let Some(j) = aim[i]
                    && orders == Orders::Coordinate
                    && role(i) == Escort
                    && best < 0.
                    && w.pilots[i].record.profile.as_ref().unwrap().weapon_ready_ms <= at
                {
                    reserved[j] += w.pilots[i].record.firepower(w.now);
                }
            }
        }
        // Reconcile fire control at motion boundaries. No client action per
        // shot. Timers, damage, tie breaks and destruction use the real World.
        for i in 0..n {
            if !live[i] {
                continue;
            }
            let kind = role(i);
            let enemy = aim[i].filter(|&j| live[j]);
            let mut next = ships[i];
            if matches!(kind, Escort | Raider) {
                let range = if kind == Escort { 3600. } else { 3000. };
                let lock = enemy
                    .filter(|&j| ships[i].separation(ships[j]) <= range * range)
                    .map(Aim::Pilot);
                if w.pilots[i].record.profile.as_ref().unwrap().target != lock {
                    w.set_target(i, lock).unwrap();
                }
                if let Some(j) = enemy
                    && (kind == Raider || orders != Orders::Guard)
                {
                    next = ships[i].steer(Some(ships[j]), 0.1);
                    moves[i] = next;
                    continue;
                }
            }
            next.x += next.vx * 0.1;
            next.y += next.vy * 0.1;
            moves[i] = next;
        }
        while w.next_due_ms() == Some(at) {
            let r = w.step().unwrap();
            if r.motion {
                continue;
            }
            let shot = r.weapon.unwrap();
            let Aim::Pilot(j) = shot.target else {
                unreachable!()
            };
            if shot.damage == 0 {
                continue;
            }
            log.shots += 1;
            log.trace = log.trace.rotate_left(11) ^ at ^ ((r.pilot as u64) << 32) ^ j as u64;
            if save {
                beams.push([r.pilot, j]);
            }
            if w.pilots[j].record.docked {
                live[j] = false;
                match role(j) {
                    Cargo => log.lost += 1,
                    Raider => log.raiders += 1,
                    Escort => log.guards += 1,
                    _ => panic!("noncombatant targeted"),
                }
            }
        }
        if save && frame % 5 == 0 {
            let points: Vec<_> = ships
                .iter()
                .enumerate()
                .filter(|(i, _)| live[*i] && role(*i) != Civilian)
                .map(|(i, b)| {
                    [
                        i as i32,
                        b.x.round() as i32,
                        b.y.round() as i32,
                        w.pilots[i].record.profile.as_ref().unwrap().damage as i32,
                    ]
                })
                .collect();
            replay.push(serde_json::json!([
                points,
                beams,
                log.delivered,
                log.lost,
                log.raiders,
                log.guards
            ]));
            beams.clear();
        }
        std::mem::swap(&mut ships, &mut moves);
        for i in 0..n {
            if live[i]
                && role(i) == Cargo
                && ships[i].x >= EXIT + ((i % per) / 200 % 8) as f64 * 8_500.
            {
                live[i] = false;
                w.pilots[i].record.docked = true;
                log.delivered += 1;
            }
        }
        frames.push(t.elapsed().as_nanos());
    }
    let wall = start.elapsed().as_secs_f64() * 1000.;
    let cpu = (cpu_ns() - cpu) as f64 / 1e6;
    assert_eq!(log.delivered + log.lost, n / 10);
    if save {
        std::fs::write(
            format!("target/convoy-{orders:?}.json"),
            serde_json::to_vec(&replay).unwrap(),
        )
        .unwrap();
    }
    Trial {
        result: log,
        cpu,
        wall,
        checks: radar.candidates,
        frames,
    }
}

#[test]
fn convoy_equivalence() {
    let w = fixture(400, 400);
    for order in [
        Orders::Screen,
        Orders::Guard,
        Orders::Intercept,
        Orders::Coordinate,
    ] {
        let oracle = run_convoy(w.clone(), 400, order, Scan::Pairs, false);
        eprintln!("{order:?} {:?}", oracle.result);
        for mode in [Scan::Grid, Scan::Shared] {
            let indexed = run_convoy(w.clone(), 400, order, mode, false);
            assert_eq!(indexed.result, oracle.result);
        }
    }
}

#[test]
#[ignore = "release only"]
fn convoy_bench() {
    assert!(cfg!(target_os = "linux"));
    for order in [
        Orders::Guard,
        Orders::Intercept,
        Orders::Screen,
        Orders::Coordinate,
    ] {
        let demo = run_convoy(fixture(200, 200), 200, order, Scan::Shared, true);
        eprintln!("demo {order:?} {:?}", demo.result);
    }
    // Compare all four policies across the same 50 ambushes.
    for order in [
        Orders::Guard,
        Orders::Intercept,
        Orders::Screen,
        Orders::Coordinate,
    ] {
        let fleet = run_convoy(fixture(10000, 200), 200, order, Scan::Shared, false);
        eprintln!("policy {order:?} {:?}", fleet.result);
    }
    for (n, per) in [(10000, 200), (1000, 1000), (10000, 10000)] {
        let w = fixture(n, per);
        let mut oracle = None;
        for mode in [Scan::Pairs, Scan::Grid, Scan::Shared] {
            let mut results = vec![];
            for _ in 0..3 {
                let trial = run_convoy(w.clone(), per, Orders::Coordinate, mode, false);
                assert_eq!(
                    oracle.get_or_insert_with(|| trial.result.clone()),
                    &trial.result
                );
                results.push(trial);
            }
            results.sort_by(|a, b| a.wall.total_cmp(&b.wall));
            let sample = &results[1];
            let mut frames: Vec<_> = results
                .iter()
                .flat_map(|r| r.frames.iter().copied())
                .collect();
            frames.sort_unstable();
            let ms = |p: usize| frames[(frames.len() - 1) * p / 100] as f64 / 1e6;
            eprintln!(
                "n={n} per={per} {mode:?} cpu={:.2} wall={:.2} p50={:.3} p95={:.3} p99={:.3} max={:.3} checks={} {:?}",
                sample.cpu,
                sample.wall,
                ms(50),
                ms(95),
                ms(99),
                ms(100),
                sample.checks,
                sample.result
            );
        }
    }
}

#[test]
fn shared_scan_boundaries_and_expiry() {
    let mut ships: Vec<_> = (0..10000).map(|i| spawn(i, 5000, Orders::Guard)).collect();
    let mut live = vec![false; ships.len()];
    // Org 98's scout spans negative cells and sees right up to 9 km.
    for (id, x) in [
        (9844, -4000.),
        (5000, 5000.),
        (5001, 5000.01),
        (0, 5000.),
        (9800, -8000.),
        (5100, -12000.),
    ] {
        ships[id].x = x;
        ships[id].y = 0.;
        live[id] = true;
    }
    let mut shared = Radar::default();
    let mut pairs = Radar::default();
    for scout in [true, false] {
        live[9844] = scout;
        shared.sweep(Scan::Shared, &ships, &live, 5000);
        pairs.sweep(Scan::Pairs, &ships, &live, 5000);
        assert_eq!(shared.masks, pairs.masks);
        let sees = |j: usize| shared.masks[j] & (1u128 << 98) != 0;
        assert_eq!(sees(5000), scout);
        assert!(!sees(5001) && !sees(0) && !sees(9800));
        assert!(sees(5100));
    }
}

mod melee;
