// The disposable drill pins one seed in its catalog. Reconstruct just the
// live spawn slots from simulation time, including after a reload. Keep the
// integer sequence and geometry in sync with viewer/asteroids.mjs.
use super::Body;

#[derive(Clone, Copy, Debug)]
pub(super) struct Rock {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    radius: f64,
}

pub(super) fn field(seed: u32, system: u32, now: u64) -> impl Iterator<Item = Rock> {
    let slot = (now / 4000) as i64;
    (slot - 7..=slot).filter_map(move |i| {
        let mut state =
            seed ^ system.wrapping_mul(2654435761) ^ (i as u32).wrapping_mul(2246822519);
        let mut draw = |n| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 8) % n
        };
        let age = now as i64 - i * 4000 - i64::from(draw(2500));
        let duration = 19000 + i64::from(draw(7001));
        if !(0..duration).contains(&age) {
            return None;
        }
        let edge = draw(4);
        let radius = 300. + f64::from(draw(351));
        let start = f64::from(draw(9201)) - 4600.;
        let end = f64::from(draw(9201)) - 4600.;
        let origin = if edge % 2 == 0 { -7600. } else { 7600. };
        let u = origin * (1. - 2. * age as f64 / duration as f64);
        let v = start + (end - start) * age as f64 / duration as f64;
        let du = -2000. * origin / duration as f64;
        let dv = 1000. * (end - start) / duration as f64;
        let (x, y, vx, vy) = if edge < 2 {
            (u, v, du, dv)
        } else {
            (v, u, dv, du)
        };
        Some(Rock {
            x,
            y,
            vx,
            vy,
            radius,
        })
    })
}

impl Rock {
    pub(super) fn blocks(self, a: Body, b: Body) -> bool {
        let (x, y) = (self.x - a.x as f64, self.y - a.y as f64);
        let (dx, dy, _) = a.offset(b);
        let t = ((x * dx + y * dy) / (dx * dx + dy * dy).max(1.)).clamp(0., 1.);
        (x - t * dx).hypot(y - t * dy) <= self.radius
    }

    // Project out of penetration, then sweep one steering interval in the
    // moving rock's frame. Retain the ship's tangential sliding velocity.
    pub(super) fn deflect(self, body: &mut Body, radius: u32) {
        let r = self.radius + f64::from(radius) + 1.;
        let (mut x, mut y) = (body.x as f64 - self.x, body.y as f64 - self.y);
        let d = x.hypot(y);
        let (nx, ny) = if d > 0. { (x / d, y / d) } else { (1., 0.) };
        if d < r {
            x = nx * r;
            y = ny * r;
            body.x = (self.x + x).round() as i64;
            body.y = (self.y + y).round() as i64;
        }
        let vx = f64::from(body.vx) - self.vx;
        let vy = f64::from(body.vy) - self.vy;
        let approach = -(nx * vx + ny * vy);
        if approach <= 0. {
            return;
        }
        let t = (approach * d.max(r) / (vx * vx + vy * vy)).min(1.);
        if (x + t * vx).hypot(y + t * vy) >= r {
            return;
        }
        let correction = approach - (d - r).max(0.);
        body.vx = (f64::from(body.vx) + nx * correction).round() as i32;
        body.vy = (f64::from(body.vy) + ny * correction).round() as i32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewer_field_matches_and_swept_contact_stops_crossings() {
        let sample: Vec<_> = field(123, 100, 10000)
            .map(|r| (r.x.round() as i32, r.y.round() as i32, r.radius as i32))
            .collect();
        assert_eq!(
            sample,
            [
                (-5128, -2879, 589),
                (-437, -2656, 542),
                (1120, -2919, 559),
                (1484, 3222, 514),
                (3443, -1563, 465),
                (-7548, 1357, 482)
            ]
        );
        let rock = Rock {
            x: 650.,
            y: 0.,
            vx: -650.,
            vy: 0.,
            radius: 300.,
        };
        let mut b = Body {
            vx: 900,
            vy: 80,
            ..Default::default()
        };
        rock.deflect(&mut b, 80);
        assert!(b.vx <= -380);
        assert_eq!(b.vy, 80);
        let mut resting = Body::default();
        rock.deflect(&mut resting, 196);
        assert!(resting.vx <= -496);
        assert!(!rock.blocks(
            b,
            Body {
                x: 200,
                ..Default::default()
            }
        ));
        assert!(rock.blocks(
            b,
            Body {
                x: 1300,
                ..Default::default()
            }
        ));
    }
}
