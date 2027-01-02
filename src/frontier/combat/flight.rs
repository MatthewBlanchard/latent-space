// One wake per active pilot. Between steering impulses the ship coasts.
// Sampling another ship at the same instant never advances its simulation.
use super::*;
mod asteroids;
mod spacing;
pub(crate) use spacing::Grid;

const STEP: u64 = 1000;
pub(super) const RANGE: f64 = 10_000.;

// Private, validated fields exclude NaN, so queued actions have total equality.
#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Steering {
    #[serde(deserialize_with = "turn")]
    #[schemars(range(min = -1., max = 1.))]
    turn: f64,
    #[serde(deserialize_with = "thrust")]
    #[schemars(range(min = 0., max = 1.))]
    thrust: f64,
}
impl Eq for Steering {}

fn turn<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = f64::deserialize(d)?;
    if (-1.0..=1.0).contains(&v) {
        Ok(v)
    } else {
        Err(serde::de::Error::custom("turn must be between -1 and 1"))
    }
}
fn thrust<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let v = f64::deserialize(d)?;
    if (0.0..=1.0).contains(&v) {
        Ok(v)
    } else {
        Err(serde::de::Error::custom("thrust must be between 0 and 1"))
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Body {
    pub x: i64,
    pub y: i64,
    pub vx: i32,
    pub vy: i32,
    // Millidegrees clockwise in the chart's x-right, y-down plane.
    pub heading: i32,
    pub at_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Flight {
    pub body: Body,
    pub input: Option<Steering>,
    pub tick: Option<u64>,
    pub retry: u64,
}

impl Profile {
    pub(crate) fn combat_due(&self) -> Option<u64> {
        let f = self.flight.as_deref();
        let gun = self
            .target
            .map(|_| self.weapon_ready_ms.max(f.map_or(0, |v| v.retry)));
        gun.into_iter().chain(f.and_then(|v| v.tick)).min()
    }
}

fn angle(x: f64, y: f64) -> i32 {
    (y.atan2(x).to_degrees() * 1000.).round() as i32
}
fn delta(from: i32, to: i32) -> i32 {
    (to - from + 180_000).rem_euclid(360_000) - 180_000
}

impl Body {
    fn spawn(id: usize) -> Self {
        let a = (id as u64).wrapping_mul(137_508) % 360_000;
        let (s, c) = (a as f64 / 1000.).to_radians().sin_cos();
        Self {
            x: (3200. * c).round() as i64,
            y: (3200. * s).round() as i64,
            heading: (a as i32 + 180_000) % 360_000,
            ..Self::default()
        }
    }

    fn at(mut self, now: u64) -> Self {
        let dt = now.saturating_sub(self.at_ms) as f64 / 1000.;
        self.x = self
            .x
            .saturating_add((dt * f64::from(self.vx)).round() as i64);
        self.y = self
            .y
            .saturating_add((dt * f64::from(self.vy)).round() as i64);
        self.at_ms = now;
        self
    }

    fn offset(self, q: Self) -> (f64, f64, f64) {
        let x = q.x as f64 - self.x as f64;
        let y = q.y as f64 - self.y as f64;
        (x, y, x.hypot(y))
    }

    fn steer(&mut self, input: Steering, ship: &Ship) {
        let agility = (80. / f64::from(ship.mass_t.get())).sqrt().clamp(0.3, 1.);
        let turn = (90_000. * agility * input.turn).round() as i32;
        self.heading = (self.heading + turn).rem_euclid(360_000);
        if input.thrust > 0. {
            let speed = (900. * f64::from(ship.speed.get()) / 104.).min(1200.);
            let thrust = 450. * agility * input.thrust;
            let (sin, cos) = (f64::from(self.heading) / 1000.).to_radians().sin_cos();
            let vx = f64::from(self.vx) + cos * thrust;
            let vy = f64::from(self.vy) + sin * thrust;
            let scale = speed / vx.hypot(vy).max(speed);
            self.vx = (vx * scale).round() as i32;
            self.vy = (vy * scale).round() as i32;
        }
    }
}

impl PilotRecord {
    pub(crate) fn body(&self, id: usize, now: u64) -> Body {
        self.profile
            .as_ref()
            .and_then(|p| p.flight.as_ref())
            .map_or_else(|| Body::spawn(id), |f| f.body)
            .at(now)
    }
}

impl World {
    fn body_of(&self, aim: Aim) -> Body {
        match aim {
            Aim::Pilot(i) => self.pilots[i].record.body(i, self.now),
            _ => Body::default(),
        }
    }
    pub(super) fn reschedule_combat(&mut self, id: usize) {
        if let Some(at) = self.pilots[id]
            .record
            .profile
            .as_ref()
            .and_then(|p| p.combat_due())
        {
            self.weapons.insert(weapon_key(at, id));
        }
    }
    pub(super) fn unschedule_combat(&mut self, id: usize) {
        if let Some(at) = self.pilots[id]
            .record
            .profile
            .as_ref()
            .and_then(|p| p.combat_due())
        {
            self.weapons.remove(&weapon_key(at, id));
        }
    }
    pub(in crate::frontier) fn steer(&mut self, id: usize, input: Steering) -> Result<(), Failure> {
        require(!self.pilots[id].record.docked, "undock before steering")?;
        self.unschedule_combat(id);
        let p = &mut self.pilots[id].record;
        let body = p.body(id, self.now);
        let f = p.profile_mut().flight.get_or_insert_with(|| {
            Box::new(Flight {
                body,
                input: None,
                tick: None,
                retry: 0,
            })
        });
        // Replace the pending sample without moving the deadline or integrating
        // motion again. Consume it once, even if a gun wakes in between.
        f.input = Some(input);
        f.tick.get_or_insert(self.now + STEP);
        self.reschedule_combat(id);
        Ok(())
    }

    // Called with the combined deadline already removed. Return true only
    // for an actual shot or a lost weapon lock.
    pub(super) fn advance_flight(&mut self, id: usize) -> bool {
        let p = &self.pilots[id].record;
        let profile = p.profile.as_ref().unwrap();
        let target = profile.target;
        let ready = profile.weapon_ready_ms;
        let mut flight = profile.flight.as_deref().copied();
        let mut body = p.body(id, self.now);
        let ship = &self.catalog.ships[&p.ship];
        if let Some(f) = &mut flight
            && f.tick == Some(self.now)
        {
            f.tick = None;
            if let Some(input) = f.input.take() {
                body.steer(input, ship);
                // Give a stationary pilot a deadline for the next sample.
                f.tick = Some(self.now + STEP);
            }
            f.body = body;
        }
        let contact = self.separate(id, &mut body);
        let p = &self.pilots[id].record;
        let ship = &self.catalog.ships[&p.ship];
        let seed = self.catalog.drill_seed;
        if let Some(seed) = seed {
            for rock in asteroids::field(seed, p.system(), self.now) {
                rock.deflect(&mut body, ship.radius_m());
            }
        }
        if (contact || seed.is_some()) && flight.is_none() {
            flight = Some(Flight {
                body,
                input: None,
                tick: None,
                retry: 0,
            });
        }
        let mut fire = false;
        if let Some(aim) = target
            && self.now >= ready
            && flight.is_none_or(|f| f.retry <= self.now)
        {
            if !self.in_range(id, aim) {
                fire = true;
            } else {
                let q = self.body_of(aim);
                let (x, y, d) = body.offset(q);
                let half_arc = if p.fitting() == "laser" {
                    60_000
                } else {
                    90_000
                };
                let obstructed = seed.is_some_and(|seed| {
                    asteroids::field(seed, p.system(), self.now).any(|rock| rock.blocks(body, q))
                });
                fire = !obstructed
                    && d <= RANGE
                    && (d < 1. || delta(body.heading, angle(x, y)).abs() <= half_arc);
                if !fire {
                    let f = flight.get_or_insert(Flight {
                        body,
                        input: None,
                        tick: None,
                        retry: 0,
                    });
                    f.retry = self.now + STEP;
                } else if let Some(f) = &mut flight {
                    f.retry = 0;
                }
            }
        }
        if let Some(mut f) = flight {
            f.body = body;
            if seed.is_some() || body.vx != 0 || body.vy != 0 {
                f.tick.get_or_insert(self.now + STEP);
            }

            let profile = self.pilots[id].record.profile_mut();
            **profile.flight.get_or_insert_with(|| Box::new(f)) = f;
        }
        fire
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arena() -> World {
        let mut w = World::new(vec![Pilot::new(0); 3]);
        for p in &mut w.pilots {
            p.record.docked = false;
            p.record.profile_mut().system = 100;
        }
        w
    }
    const COAST: Steering = Steering {
        turn: 0.,
        thrust: 0.,
    };
    const BURN: Steering = Steering {
        turn: 0.,
        thrust: 1.,
    };
    #[test]
    fn inputs_replace_once_and_reject_invalid_values() {
        let mut w = arena();
        for json in [
            r#"{"turn":2,"thrust":0}"#,
            r#"{"turn":0,"thrust":-1}"#,
            r#"{"turn":0,"thrust":1.01}"#,
            r#"{"turn":0,"thrust":1,"mode":"Orbit"}"#,
        ] {
            assert!(serde_json::from_str::<Steering>(json).is_err());
        }
        w.steer(0, BURN).unwrap();
        w.now = 500;
        w.steer(
            0,
            Steering {
                turn: -1.,
                thrust: 0.5,
            },
        )
        .unwrap();
        assert_eq!(w.next_due_ms(), Some(1000));
        for _ in 0..3 {
            assert!(w.step().unwrap().motion);
            let b = w.pilots[0].record.body(0, w.now);
            assert_eq!((b.heading, b.vx, b.vy), (90000, 0, 225));
        }
        w.pilots[2].record.docked = true;
        assert!(w.steer(2, BURN).is_err());
    }

    #[test]
    fn coasting_face_preserves_velocity_and_mass_limits_turns() {
        let w = arena();
        let mut b = Body {
            vx: 100,
            vy: 200,
            ..Default::default()
        };
        let mut heavy = b;
        for (body, hull) in [(&mut b, "kestrel"), (&mut heavy, "atlas")] {
            body.steer(
                Steering {
                    turn: 1.,
                    thrust: 0.,
                },
                &w.catalog.ships[hull],
            );
            assert_eq!((body.vx, body.vy), (100, 200));
        }
        assert_eq!(delta(0, b.heading).abs(), 90_000);
        assert!(delta(0, heavy.heading).abs() < 45_000);
        assert_eq!(b.at(3000).x, 300);
    }
    #[test]
    fn range_and_arc_do_not_consume_a_shot() {
        let mut w = arena();
        w.steer(0, COAST).unwrap();
        let f = w.pilots[0].record.profile_mut().flight.as_mut().unwrap();
        f.body = Body {
            x: 14000,
            ..Body::default()
        };
        w.set_target(0, Some(Aim::Pilot(1))).unwrap();
        for _ in 0..4 {
            let r = w.step().unwrap();
            assert!(r.motion && r.weapon.is_none() && r.action_id.is_none());
        }
        assert_eq!(w.pilots[0].record.profile_mut().weapon_ready_ms, 0);
        assert_eq!(w.pilots[0].record.body(0, w.now).x, 14000);
        w.steer(
            0,
            Steering {
                turn: 1.,
                thrust: 0.,
            },
        )
        .unwrap();
        w.step().unwrap();
        w.steer(
            0,
            Steering {
                turn: 1.,
                thrust: 1.,
            },
        )
        .unwrap();
        let first = (0..30).find_map(|_| w.step().unwrap().weapon).unwrap();
        assert_eq!(first.damage, 25);
        assert!(
            w.pilots[0]
                .record
                .body(0, w.now)
                .offset(w.pilots[1].record.body(1, w.now))
                .2
                <= RANGE
        );
        let mut w = arena();
        w.steer(0, COAST).unwrap();
        w.pilots[0]
            .record
            .profile_mut()
            .flight
            .as_mut()
            .unwrap()
            .body
            .heading = 0;
        w.set_target(0, Some(Aim::Pilot(1))).unwrap();
        assert!(w.step().unwrap().motion);
        assert!(w.step().unwrap().motion);
        assert_eq!(w.pilots[0].record.body(0, w.now).heading, 0);
        w.steer(
            0,
            Steering {
                turn: 1.,
                thrust: 0.,
            },
        )
        .unwrap();
        assert_eq!(w.step().unwrap().weapon.unwrap().damage, 25);
    }
    #[test]
    fn steering_and_fire_are_independent_and_departure_clears_both() {
        let mut w = arena();
        w.steer(0, BURN).unwrap();
        w.set_target(0, Some(Aim::Pilot(2))).unwrap();
        assert_eq!(w.step().unwrap().weapon.unwrap().target, Aim::Pilot(2));
        w.set_target(0, None).unwrap();
        assert!(w.step().unwrap().motion);
        let body = w.pilots[0].record.body(0, w.now);
        assert!(body.vx != 0 || body.vy != 0);
        w.submit(0, &[Action::Fly(Place::Field)]).unwrap();
        while w.step().is_some() {}
        assert!(w.pilots[0].record.profile_mut().flight.is_none());
        assert!(w.weapons.is_empty());
        assert!(w.steer(0, BURN).is_ok());
    }
    #[test]
    fn steering_never_refreshes_a_gun_or_survives_a_kill() {
        let mut w = arena();
        w.set_target(0, Some(Aim::Pilot(1))).unwrap();
        assert!(w.step().unwrap().weapon.is_some());
        w.steer(0, BURN).unwrap();
        assert!(w.step().unwrap().motion);
        w.steer(0, COAST).unwrap();
        assert_eq!(w.next_due_ms(), Some(2000));
        assert!(w.step().unwrap().motion); // Coasting still checks for collisions.
        assert_eq!(w.next_due_ms(), Some(3000));
        assert!(w.hit(0, 200));
        assert!(w.weapons.is_empty());
        assert!(w.pilots[0].record.profile_mut().flight.is_none());
    }

    fn place_ship(w: &mut World, id: usize, body: Body) {
        w.steer(id, COAST).unwrap();
        w.pilots[id]
            .record
            .profile_mut()
            .flight
            .as_mut()
            .unwrap()
            .body = body;
    }

    #[test]
    fn drill_cover_holds_fire_until_clear() {
        let mut w = arena();
        Arc::get_mut(&mut w.catalog).unwrap().drill_seed = Some(123);
        w.now = 10000;
        for (id, x) in [(0, -1800), (1, 500)] {
            place_ship(
                &mut w,
                id,
                Body {
                    x,
                    y: -2656,
                    at_ms: 10000,
                    ..Default::default()
                },
            );
        }
        w.set_target(0, Some(Aim::Pilot(1))).unwrap();
        let first = w.step().unwrap();
        assert!(first.motion && first.weapon.is_none());
        let p = w.pilots[0].record.profile.as_ref().unwrap();
        assert_eq!(p.weapon_ready_ms, 10000);
        assert_eq!(p.target, Some(Aim::Pilot(1)));
        let shot = (0..20).find_map(|_| w.step().unwrap().weapon).unwrap();
        assert_eq!(shot.damage, 25);
    }

    #[test]
    fn mass_weighted_separation_survives_index_rebuild() {
        let mut w = arena();
        w.pilots[1].record.ship = "atlas".into();
        for i in 0..2 {
            place_ship(&mut w, i, Body::default());
        }
        let radius = |name: &str| w.catalog.ships[name].radius_m();
        assert_eq!((radius("kestrel"), radius("atlas")), (80, 196));
        let mut light = Body::default();
        let mut heavy = light;
        assert!(w.separate(0, &mut light) && w.separate(1, &mut heavy));
        assert!(light.offset(Body::default()).2 > heavy.offset(Body::default()).2);
        assert!(light.x * heavy.x + light.y * heavy.y < 0);
        let mut replay = w.clone();
        for _ in 0..12 {
            replay.spacing = None;
            let r = w.step().unwrap();
            assert!(r.motion && replay.step().unwrap().motion);
            w.steer(r.pilot, COAST).unwrap();
            replay.steer(r.pilot, COAST).unwrap();
            for id in 0..2 {
                assert_eq!(
                    w.pilots[id].record.body(id, w.now),
                    replay.pilots[id].record.body(id, replay.now)
                );
            }
        }
        assert!(
            w.pilots[0]
                .record
                .body(0, w.now)
                .offset(w.pilots[1].record.body(1, w.now))
                .2
                >= 275.
        );
        assert!(
            w.pilots
                .iter()
                .all(|p| p.record.profile.as_ref().unwrap().damage == 0)
        );
    }

    #[test]
    fn sweep_brakes_head_on_and_preserves_tangential_motion() {
        let mut w = arena();
        place_ship(
            &mut w,
            1,
            Body {
                x: 500,
                ..Default::default()
            },
        );
        let mut b = Body {
            vx: 900,
            vy: 40,
            ..Default::default()
        };
        assert!(!w.separate(0, &mut b));
        assert!(b.vx <= 340);
        assert_eq!(b.vy, 40);
        let mut slide = Body {
            x: 380,
            vy: 400,
            ..Default::default()
        };
        assert!(w.separate(0, &mut slide));
        assert!(slide.x < 380);
        assert_eq!((slide.vx, slide.vy), (0, 400));
        let mut near = Body {
            x: 200,
            vx: 50,
            ..Default::default()
        };
        assert!(!w.separate(0, &mut near));
        assert!((1..50).contains(&near.vx));
        for change in 0..3 {
            let q = &mut w.pilots[1].record;
            match change {
                0 => q.place = Place::Field,
                1 => {
                    q.place = Place::Port;
                    q.profile_mut().system = 101;
                }
                _ => {
                    q.profile_mut().system = 100;
                    q.docked = true;
                }
            }
            w.refresh_spacing(1);
            let mut b = Body {
                vx: 900,
                ..Default::default()
            };
            assert!(!w.separate(0, &mut b));
            assert_eq!(b.vx, 900);
        }
    }

    #[test]
    #[ignore = "release-mode combat physics benchmark"]
    fn spacing_bench() {
        for (n, group, paced) in [(10000, 10, false), (10000, 10, true), (1000, 1000, false)] {
            let mut w = World::new(vec![Pilot::new(0); n]);
            for id in 0..n {
                let p = &mut w.pilots[id].record;
                p.docked = false;
                p.profile_mut().system = 100 + (id / group) as u32;
                if id % 3 == 0 {
                    p.ship = "atlas".into();
                }
            }
            for id in 0..n {
                w.now = if paced { id as u64 % STEP } else { 0 };
                w.steer(
                    id,
                    Steering {
                        turn: 0.4,
                        thrust: 0.6,
                    },
                )
                .unwrap();
                if group == n {
                    w.pilots[id]
                        .record
                        .profile_mut()
                        .flight
                        .as_mut()
                        .unwrap()
                        .body = Body::default();
                }
            }
            let start = std::time::Instant::now();
            for _ in 0..n * 20 {
                let r = w.step().unwrap();
                assert!(r.motion);
                w.steer(
                    r.pilot,
                    Steering {
                        turn: 0.4,
                        thrust: 0.6,
                    },
                )
                .unwrap();
            }
            eprintln!(
                "{n} pilots, group {group}, paced {paced}: {} updates in {:?}",
                n * 20,
                start.elapsed()
            );
        }
    }
}
