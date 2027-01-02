// One wake per active pilot. Between steering impulses the ship coasts.
// Sampling another ship at the same instant never advances its simulation.
use super::*;
mod asteroids;
mod spacing;
pub(crate) use spacing::Grid;

const STEP: u64 = 1000;
pub(super) const RANGE: f64 = 10_000.;

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Approach,
    Maintain,
    Orbit,
    Withdraw,
    Escort,
    Face,
}

#[derive(schemars::JsonSchema, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Course {
    pub mode: Mode,
    pub target: Aim,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distance: Option<u32>,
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
    pub course: Option<Course>,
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

    fn steer(&mut self, q: Self, course: Course, ship: &crate::catalog::Ship, dt: f64) {
        let (x, y, d) = self.offset(q);
        let (ux, uy) = if d < 1. { (1., 0.) } else { (x / d, y / d) };
        let agility = (80. / f64::from(ship.mass_t.get())).sqrt().clamp(0.3, 1.);
        let speed = (900. * f64::from(ship.speed.get()) / 104.).min(1200.);
        let standoff = f64::from(course.distance.unwrap_or(match course.mode {
            Mode::Approach => 500,
            Mode::Escort => 1200,
            Mode::Orbit => 2400,
            _ => 5000,
        }));
        // Approach only closes distance. Maintain also backs off. Escort
        // follows the point behind a moving leader and matches its velocity.
        let (vx, vy) = (f64::from(q.vx), f64::from(q.vy));
        let close = ((d - standoff) * 0.6).clamp(-speed, speed);
        let (tx, ty) = match course.mode {
            Mode::Withdraw => (-speed * ux, -speed * uy),
            Mode::Approach => (ux * close.max(0.), uy * close.max(0.)),
            Mode::Escort if vx.hypot(vy) > 1. => {
                let lag = standoff / vx.hypot(vy);
                (vx + 0.6 * (x - vx * lag), vy + 0.6 * (y - vy * lag))
            }
            Mode::Orbit => (
                ux * close - uy * speed * 0.76,
                uy * close + ux * speed * 0.76,
            ),
            _ => (vx + ux * close, vy + uy * close),
        };
        let ax = tx - f64::from(self.vx);
        let ay = ty - f64::from(self.vy);
        let thrust = if course.mode == Mode::Face {
            0.
        } else {
            ax.hypot(ay).min(450. * agility * dt)
        };
        let desired = if thrust < 10. {
            angle(x, y)
        } else {
            angle(ax, ay)
        };
        let limit = (90_000. * agility * dt).round() as i32;
        self.heading =
            (self.heading + delta(self.heading, desired).clamp(-limit, limit)).rem_euclid(360_000);
        if thrust >= 10. && delta(self.heading, desired).abs() <= 30_000 {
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
    pub(in crate::frontier) fn maneuver(
        &mut self,
        id: usize,
        course: Option<Course>,
    ) -> Result<(), Failure> {
        if let Some(order) = course {
            require(
                self.in_range(id, order.target),
                "maneuver target out of range",
            )?;
            require(
                order.distance.is_none_or(|d| {
                    (200..=20_000).contains(&d)
                        && !matches!(order.mode, Mode::Face | Mode::Withdraw)
                }),
                "invalid maneuver distance",
            )?;
        }
        self.unschedule_combat(id);
        let p = &mut self.pilots[id].record;
        let body = p.body(id, self.now);
        let profile = p.profile_mut();
        if course.is_some() || profile.flight.is_some() {
            let f = profile.flight.get_or_insert_with(|| {
                Box::new(Flight {
                    body,
                    course,
                    tick: None,
                    retry: 0,
                })
            });
            // Reissuing orders cannot grant additional thrust or turn rate.
            f.body = body;
            f.course = course;
            f.tick = (self.catalog.drill_seed.is_some()
                || course.is_some()
                || body.vx != 0
                || body.vy != 0)
                .then(|| f.tick.unwrap_or(self.now + STEP));
        }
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
            if let Some(order) = f.course {
                if self.in_range(id, order.target) {
                    body.steer(self.body_of(order.target), order, ship, 1.);
                    f.tick = Some(self.now + STEP);
                } else {
                    f.course = None;
                }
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
                course: None,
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
                let can_fire = |heading| {
                    if obstructed {
                        return false;
                    }
                    d <= RANGE && (d < 1. || delta(heading, angle(x, y)).abs() <= half_arc)
                };
                fire = can_fire(body.heading);
                if !fire {
                    let f = flight.get_or_insert(Flight {
                        body,
                        course: None,
                        tick: None,
                        retry: 0,
                    });
                    if f.course.is_none() && f.retry != 0 {
                        let mode = if d > RANGE {
                            Mode::Approach
                        } else {
                            Mode::Face
                        };
                        body.steer(
                            q,
                            Course {
                                mode,
                                target: aim,
                                distance: None,
                            },
                            ship,
                            1.,
                        );
                    }
                    f.body = body;
                    fire = can_fire(body.heading);
                    f.retry = if fire { 0 } else { self.now + STEP };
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
    fn course(mode: Mode) -> Option<Course> {
        Some(Course {
            mode,
            target: Aim::Pilot(1),
            distance: None,
        })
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
        let q = Body {
            x: -3000,
            ..Body::default()
        };
        for (body, hull) in [(&mut b, "kestrel"), (&mut heavy, "atlas")] {
            body.steer(q, course(Mode::Face).unwrap(), &w.catalog.ships[hull], 1.);
            assert_eq!((body.vx, body.vy), (100, 200));
        }
        assert_eq!(delta(0, b.heading).abs(), 90_000);
        assert!(delta(0, heavy.heading).abs() < 45_000);
        assert_eq!(b.at(3000).x, 300);
    }
    #[test]
    fn range_and_arc_do_not_consume_a_shot() {
        let mut w = arena();
        w.maneuver(0, course(Mode::Face)).unwrap();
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
        w.maneuver(0, course(Mode::Approach)).unwrap();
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
        w.maneuver(0, course(Mode::Face)).unwrap();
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
        assert_eq!(w.step().unwrap().weapon.unwrap().damage, 25);
    }
    #[test]
    fn escort_and_fire_are_independent_and_departure_clears_both() {
        let mut w = arena();
        w.maneuver(0, course(Mode::Escort)).unwrap();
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
        assert!(w.maneuver(0, course(Mode::Orbit)).is_err());
    }
    #[test]
    fn maneuver_never_refreshes_a_gun_or_survives_a_kill() {
        let mut w = arena();
        w.set_target(0, Some(Aim::Pilot(1))).unwrap();
        assert!(w.step().unwrap().weapon.is_some());
        w.maneuver(0, course(Mode::Orbit)).unwrap();
        assert!(w.step().unwrap().motion);
        w.maneuver(0, None).unwrap();
        assert_eq!(w.next_due_ms(), Some(2000));
        assert!(w.step().unwrap().motion); // Coasting still checks for collisions.
        assert_eq!(w.next_due_ms(), Some(3000));
        assert!(w.hit(0, 200));
        assert!(w.weapons.is_empty());
        assert!(w.pilots[0].record.profile_mut().flight.is_none());
    }

    fn place_ship(w: &mut World, id: usize, body: Body) {
        let mut face = course(Mode::Face).unwrap();
        face.target = Aim::Pilot(1 - id);
        w.maneuver(id, Some(face)).unwrap();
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
            assert!(w.step().unwrap().motion && replay.step().unwrap().motion);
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
                w.maneuver(
                    id,
                    Some(Course {
                        mode: Mode::Orbit,
                        target: Aim::Pilot(id ^ 1),
                        distance: Some(200),
                    }),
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
                assert!(w.step().unwrap().motion);
            }
            eprintln!(
                "{n} pilots, group {group}, paced {paced}: {} updates in {:?}",
                n * 20,
                start.elapsed()
            );
        }
    }
}
