//! Isolated tactical rules and transport experiment. One decision every 500 ms.
use super::*;
use rusqlite::Connection;
use std::{
    net::{TcpListener, TcpStream},
    thread,
    time::Duration,
};
use tungstenite::{Message, WebSocket};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit {
    Fighter,
    Heavy,
    Disruptor,
    Logistics,
}
use Fit::*;
fn fit(i: usize) -> Fit {
    match i % 100 {
        0..10 => Logistics,
        10..20 => Disruptor,
        20..44 => Heavy,
        _ => Fighter,
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
struct Doctrine {
    focus: bool,
    hunt_support: bool,
    retreat_hp: u8,
}
const HOLD: Doctrine = Doctrine {
    focus: false,
    hunt_support: false,
    retreat_hp: 0,
};
const HUNT: Doctrine = Doctrine {
    focus: true,
    hunt_support: true,
    retreat_hp: 35,
};
const NONE: u16 = u16::MAX;
#[derive(Clone, Copy)]
struct Ship {
    b: Body,
    hp: u8,
    escaped: bool,
    withdrawing: bool,
    ready: u16,
    target: u16,
}
impl Ship {
    fn active(self) -> bool {
        self.hp > 0 && !self.escaped
    }
}
fn damage(a: Body, b: Body, gun: Fit, victim: Fit, jammed: bool) -> u8 {
    let (power, tracking, optimal, max) = match gun {
        Heavy => (36., 0.14, 3500., 5500.),
        Fighter => (18., 0.6, 2000., 3400.),
        _ => return 0,
    };
    let d2 = a.separation(b);
    if d2 >= max * max {
        return 0;
    }
    let angular = ((b.x - a.x) * (b.vy - a.vy) - (b.y - a.y) * (b.vx - a.vx)).abs() / d2.max(1.);
    let sig = match victim {
        Fighter => 0.55,
        Heavy => 1.6,
        _ => 1.,
    };
    let error = angular / (tracking * sig * if jammed { 0.3 } else { 1. });
    let falloff = ((max - d2.sqrt()) / (max - optimal)).min(1.);
    (power * falloff / (1. + error * error)).round() as u8
}

#[derive(Default, Debug, PartialEq)]
struct Stats {
    shots: u64,
    disruptions: u64,
    healed: u64,
    kills: u64,
    escaped: u64,
}
struct Battle {
    ships: Vec<Ship>,
    orders: Vec<Doctrine>,
    step: u16,
    radar: Radar,
}
impl Battle {
    fn new(orders: Vec<Doctrine>, burst: bool) -> Self {
        let n = orders.len() * 100;
        assert!(n <= 10000 && n.is_multiple_of(200));
        let ships = (0..n)
            .map(|i| {
                let jitter = |s| (weapon_key(s, i).1 % 4001) as f64 - 2000.;
                let side = if i / 100 % 2 == 0 { -1. } else { 1. };
                Ship {
                    b: Body {
                        x: jitter(13) + side * 900.,
                        y: jitter(29),
                        vx: -side * 350.,
                        vy: jitter(45) * 0.18,
                    },
                    hp: 100,
                    escaped: false,
                    withdrawing: false,
                    ready: if burst { 0 } else { (i % 6) as u16 },
                    target: NONE,
                }
            })
            .collect();
        Self {
            ships,
            orders,
            step: 0,
            radar: Radar::default(),
        }
    }
    fn advance(&mut self, log: &mut Stats) {
        let n = self.ships.len();
        let mut bodies: Vec<_> = self.ships.iter().map(|s| s.b).collect();
        let live: Vec<_> = self.ships.iter().map(|s| s.active()).collect();
        self.radar.sweep(Scan::Shared, &bodies, &live, n);
        let mut jams = vec![false; n];
        let mut hits = vec![0u32; n];
        let mut repairs = vec![0u16; n];
        let mut sides = [Vec::new(), Vec::new()];
        for (i, &active) in live.iter().enumerate() {
            if active {
                sides[i / 100 % 2].push(i);
            }
        }
        // Bound target evaluation per ship. Spread candidate sets across the
        // hostile coalition, retaining the previous lock as a candidate between decisions.
        for i in 0..n {
            let s = self.ships[i];
            if !s.active() {
                continue;
            }
            let org = i / 100;
            let order = self.orders[org];
            let ship = &mut self.ships[i];
            ship.target = NONE;
            ship.withdrawing |= s.hp <= order.retreat_hp;
            if ship.withdrawing {
                continue;
            }
            let mut best = f64::INFINITY;
            let medic = fit(i) == Logistics;
            let enemies = &sides[1 - org % 2];
            if !medic && enemies.is_empty() {
                continue;
            }
            let start = weapon_key(self.step as u64, i).1 as usize;
            for k in 0..if medic {
                100
            } else {
                enemies.len().min(24) + 1
            } {
                let j = if medic {
                    org * 100 + k
                } else if k == 0 {
                    if s.target == NONE {
                        continue;
                    }
                    s.target as usize
                } else {
                    enemies[start.wrapping_add((k - 1) * enemies.len() / enemies.len().min(24))
                        % enemies.len()]
                };
                if !live[j] || j == i {
                    continue;
                }
                let q = self.ships[j];
                let d = s.b.separation(q.b);
                let score = if medic {
                    if q.hp == 100 || d > 3000. * 3000. || repairs[j] >= u16::from(100 - q.hp) {
                        continue;
                    }
                    f64::from(q.hp) + f64::from(repairs[j])
                } else {
                    if self.radar.masks[j] & (1u128 << org) == 0 {
                        continue;
                    }
                    let support = matches!(fit(j), Logistics | Disruptor);
                    if fit(i) == Disruptor && (support || d > 4000. * 4000. || jams[j]) {
                        continue;
                    }
                    d + if order.focus {
                        q.hp as f64 * 90000.
                    } else {
                        0.
                    } - if order.hunt_support && support {
                        4e6
                    } else {
                        0.
                    }
                };
                if score < best {
                    best = score;
                    self.ships[i].target = j as u16
                }
            }
            let j = self.ships[i].target as usize;
            if j == NONE as usize || s.ready > self.step {
                continue;
            }
            match fit(i) {
                Disruptor => {
                    jams[j] = true;
                    log.disruptions += 1;
                    self.ships[i].ready = self.step + 2;
                }
                Logistics => {
                    repairs[j] += 15;
                    self.ships[i].ready = self.step + 3;
                }
                _ => {}
            }
        }
        // Simultaneous volleys. Jam and repair effects never depend on who shoots first.
        for (i, s) in self.ships.iter_mut().enumerate() {
            if !s.active() || s.target == NONE || s.ready > self.step {
                continue;
            }
            let j = s.target as usize;
            let hit = damage(s.b, bodies[j], fit(i), fit(j), jams[i]);
            if hit > 0 {
                hits[j] += u32::from(hit);
                log.shots += 1;
                s.ready = self.step + if fit(i) == Heavy { 8 } else { 4 };
            }
        }
        for (i, s) in self.ships.iter_mut().enumerate() {
            if !s.active() {
                continue;
            }
            let healed = repairs[i].min(u16::from(100 - s.hp));
            log.healed += u64::from(healed);
            s.hp = u32::from(u16::from(s.hp) + healed).saturating_sub(hits[i]) as u8;
            if s.hp == 0 {
                log.kills += 1;
            }
        }
        for _ in 0..5 {
            for s in &mut self.ships {
                if !s.active() {
                    continue;
                }
                if s.withdrawing {
                    let d = s.b.x.hypot(s.b.y);
                    let angle = s.b.y.atan2(s.b.x);
                    s.b.vx = angle.cos() * MAX_SPEED;
                    s.b.vy = angle.sin() * MAX_SPEED;
                    s.b = s.b.steer(None, 0.1);
                    if d + MAX_SPEED * 0.1 >= 6000. {
                        s.escaped = true;
                        log.escaped += 1;
                    }
                } else {
                    let j = s.target as usize;
                    s.b = s.b.steer((j < n && live[j]).then(|| bodies[j]), 0.1);
                }
            }
            for (b, s) in bodies.iter_mut().zip(&self.ships) {
                *b = s.b
            }
        }
        self.step += 1;
    }
}

// Fixed-width records double as private Org updates. Each commit is a full
// restart point. The snapshot never contains the derived spatial index.
const RECORD: usize = 38;
const BLOCK: usize = 3 + 100 * RECORD;
impl Battle {
    fn snapshot(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + self.orders.len() * BLOCK);
        out.extend(self.step.to_le_bytes());
        for (order, group) in self.orders.iter().zip(self.ships.chunks_exact(100)) {
            out.extend([
                order.focus as u8,
                order.hunt_support as u8,
                order.retreat_hp,
            ]);
            for s in group {
                for x in [s.b.x, s.b.y, s.b.vx, s.b.vy] {
                    out.extend(x.to_le_bytes())
                }
                out.extend([s.hp, s.escaped as u8 | ((s.withdrawing as u8) << 1)]);
                out.extend(s.ready.to_le_bytes());
                out.extend(s.target.to_le_bytes());
            }
        }
        out
    }
    fn restore(data: &[u8]) -> Self {
        let mut orders = Vec::new();
        let mut ships = Vec::new();
        assert_eq!((data.len() - 2) % BLOCK, 0);
        for group in data[2..].chunks_exact(BLOCK) {
            orders.push(Doctrine {
                focus: group[0] != 0,
                hunt_support: group[1] != 0,
                retreat_hp: group[2],
            });
            for r in group[3..].chunks_exact(RECORD) {
                let num = |i: usize| f64::from_le_bytes(r[i..i + 8].try_into().unwrap());
                ships.push(Ship {
                    b: Body {
                        x: num(0),
                        y: num(8),
                        vx: num(16),
                        vy: num(24),
                    },
                    hp: r[32],
                    escaped: r[33] & 1 != 0,
                    withdrawing: r[33] & 2 != 0,
                    ready: u16::from_le_bytes([r[34], r[35]]),
                    target: u16::from_le_bytes([r[36], r[37]]),
                });
            }
        }
        Self {
            ships,
            orders,
            step: u16::from_le_bytes([data[0], data[1]]),
            radar: Radar::default(),
        }
    }
}
fn db(path: &std::path::Path) -> Connection {
    let c = Connection::open(path).unwrap();
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS battle(id INTEGER PRIMARY KEY, state BLOB NOT NULL);").unwrap();
    c
}
fn load(c: &Connection) -> Vec<u8> {
    c.query_row("SELECT state FROM battle WHERE id=1", [], |r| r.get(0))
        .unwrap()
}
fn save(c: &Connection, data: &[u8]) {
    c.execute(
        "INSERT INTO battle VALUES(1,?) ON CONFLICT(id) DO UPDATE SET state=excluded.state",
        [data],
    )
    .unwrap();
}
#[test]
fn tracking_and_falloff() {
    let a = Body::default();
    let mut b = Body {
        x: 2000.,
        vy: 900.,
        ..a
    };
    let glancing = damage(a, b, Heavy, Fighter, false);
    assert!(glancing < damage(a, b, Heavy, Heavy, false));
    assert!(damage(a, b, Fighter, Fighter, true) < damage(a, b, Fighter, Fighter, false));
    b.vy = 0.;
    assert_eq!(damage(a, b, Heavy, Fighter, false), 36);
    b.x = 4500.;
    assert_eq!(damage(a, b, Heavy, Fighter, false), 18);
    b.x = 5500.;
    assert_eq!(damage(a, b, Heavy, Fighter, false), 0);
}
#[test]
fn restart_mid_melee() {
    let mut b = Battle::new(vec![HUNT, HOLD], true);
    let mut stats = Stats::default();
    for _ in 0..12 {
        b.advance(&mut stats)
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("battle.db");
    let c = db(&path);
    save(&c, &b.snapshot());
    c.execute_batch("BEGIN").unwrap();
    save(&c, &[]);
    drop(c);
    let mut recovered = Battle::restore(&load(&db(&path)));
    for _ in 0..48 {
        b.advance(&mut stats);
        recovered.advance(&mut Stats::default());
        assert_eq!(b.snapshot(), recovered.snapshot());
        for (i, s) in b.ships.iter().enumerate() {
            if s.target != NONE {
                assert_eq!(i / 100 == s.target as usize / 100, fit(i) == Logistics)
            }
            if i >= 100 {
                assert!(!s.escaped)
            }
        }
    }
    assert!(stats.healed > 0 && stats.disruptions > 0 && stats.escaped > 0 && stats.kills > 0);
}

type Socket = WebSocket<TcpStream>;
fn connect(count: usize) -> Vec<(Socket, Socket)> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let clients = thread::spawn(move || {
        (0..count)
            .map(|_| {
                let stream = TcpStream::connect(addr).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                tungstenite::client(format!("ws://{addr}/"), stream)
                    .unwrap()
                    .0
            })
            .collect::<Vec<_>>()
    });
    let servers: Vec<_> = (0..count)
        .map(|_| {
            let stream = listener.accept().unwrap().0;
            stream.set_nodelay(true).unwrap();
            tungstenite::accept(stream).unwrap()
        })
        .collect();
    servers.into_iter().zip(clients.join().unwrap()).collect()
}
#[derive(Debug, PartialEq, Clone, Copy)]
enum Feed {
    Offline,
    Full,
    Compact,
}
fn packet(block: &[u8], step: u16, mode: Feed) -> Vec<u8> {
    let mut out = Vec::with_capacity(if mode == Feed::Compact {
        805
    } else {
        BLOCK + 2
    });
    out.extend(step.to_le_bytes());
    if mode == Feed::Full {
        out.extend(block);
        return out;
    }
    out.extend(&block[..3]);
    for r in block[3..].chunks_exact(RECORD) {
        for i in [0, 8] {
            let x = f64::from_le_bytes(r[i..i + 8].try_into().unwrap()).round();
            assert!(x.abs() <= 32767.);
            out.extend((x as i16).to_le_bytes());
        }
        out.extend(&r[32..34]);
        out.extend(&r[36..38]);
    }
    out
}
fn written() -> u64 {
    std::fs::read_to_string("/proc/thread-self/io")
        .unwrap()
        .lines()
        .find_map(|s| s.strip_prefix("write_bytes: "))
        .unwrap()
        .parse()
        .unwrap()
}
#[test]
#[ignore = "Linux release workload"]
fn melee_bench() {
    let mut sockets = connect(100);
    for burst in [true, false] {
        let mut reference = None;
        for mode in [Feed::Offline, Feed::Full, Feed::Compact] {
            let dir = tempfile::tempdir_in("target").unwrap();
            let path = dir.path().join("battle.db");
            let c = db(&path);
            let mut battle = Battle::new(
                (0..100)
                    .map(|i| if i % 2 == 0 { HUNT } else { HOLD })
                    .collect(),
                burst,
            );
            let mut log = Stats::default();
            let mut frames = vec![];
            let mut bytes = 0;
            let mut client_ns = 0;
            let writes = written();
            let cpu = cpu_ns();
            let start = Instant::now();
            for tick in 1..=60 {
                let t = Instant::now();
                battle.advance(&mut log);
                let state = battle.snapshot();
                save(&c, &state);
                if mode != Feed::Offline {
                    for ((server, _), block) in
                        sockets.iter_mut().zip(state[2..].chunks_exact(BLOCK))
                    {
                        server
                            .send(Message::Binary(packet(block, tick, mode)))
                            .unwrap();
                    }
                    let read = cpu_ns();
                    for ((_, client), block) in
                        sockets.iter_mut().zip(state[2..].chunks_exact(BLOCK))
                    {
                        let msg = client.read().unwrap().into_data();
                        assert_eq!(msg, packet(block, tick, mode));
                        bytes += msg.len();
                    }
                    client_ns += cpu_ns() - read;
                }
                frames.push(t.elapsed().as_micros());
            }
            let wall = start.elapsed();
            let server_cpu = cpu_ns() - cpu - client_ns;
            let io = written() - writes;
            let growth: u64 = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().metadata().unwrap().len())
                .sum();
            frames.sort_unstable();
            let side = |parity| {
                battle
                    .ships
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| i / 100 % 2 == parity)
                    .fold((0, 0), |(k, e), (_, s)| {
                        (k + usize::from(s.hp == 0), e + usize::from(s.escaped))
                    })
            };
            eprintln!(
                "burst={burst} {mode:?} cpu={:.2} wall={:.2} ms frame_us={:?} writes={io} disk={growth} wire={bytes} hunt={:?} hold={:?} {log:?}",
                server_cpu as f64 / 1e6,
                wall.as_secs_f64() * 1000.,
                [frames[29], frames[56], frames[59]],
                side(0),
                side(1)
            );
            drop(c);
            let saved = load(&db(&path));
            assert_eq!(saved, battle.snapshot());
            assert_eq!(&*reference.get_or_insert_with(|| saved.clone()), &saved);
        }
    }
}

#[test]
fn reconnect_from_commit() {
    let mut b = Battle::new(vec![HUNT, HOLD], false);
    let dir = tempfile::tempdir().unwrap();
    let c = db(&dir.path().join("reconnect.db"));
    for tick in [1, 4] {
        while b.step < tick {
            b.advance(&mut Stats::default())
        }
        save(&c, &b.snapshot());
        let mut sockets = connect(1);
        let (server, client) = &mut sockets[0];
        let saved = load(&c);
        let block = &saved[2 + BLOCK..];
        server
            .send(Message::Binary(packet(block, tick, Feed::Compact)))
            .unwrap();
        let data = client.read().unwrap().into_data();
        assert_eq!(data.len(), 805);
        assert_eq!(&data[..2], &tick.to_le_bytes());
        for (row, s) in data[5..].chunks_exact(8).zip(&b.ships[100..]) {
            assert_eq!(i16::from_le_bytes([row[0], row[1]]), s.b.x.round() as i16);
            assert_eq!(i16::from_le_bytes([row[2], row[3]]), s.b.y.round() as i16);
            assert_eq!(row[4], s.hp);
            assert_eq!(row[5], s.escaped as u8 | ((s.withdrawing as u8) << 1));
            assert_eq!(u16::from_le_bytes([row[6], row[7]]), s.target);
        }
    }
}
