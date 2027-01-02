// Derived only from committed pilot bodies. Never mutate a neighbour behind
// its own deadline: each motion receipt still has exactly one writer.
use super::*;

const CELL: i64 = 1200;
// At most one second of drift since the last stored body, plus one second
// of relative travel and the two largest avoidance radii.
const SEARCH: i64 = 1201 * 3 + 4 * Ship::MAX_RADIUS as i64;
type Site = (u32, Place);
type Cell = (i64, i64);
type Bucket = BTreeMap<usize, Collider>;

#[derive(Clone, Copy)]
struct Collider {
    body: Body,
    mass: f64,
    radius: f64,
}

#[derive(Clone, Default)]
pub(crate) struct Grid {
    sites: BTreeMap<Site, BTreeMap<Cell, Bucket>>,
    keys: Vec<Option<(Site, Cell)>>,
}

impl Grid {
    fn update(&mut self, id: usize, p: &PilotRecord, catalog: &Catalog) {
        if self.keys.len() <= id {
            self.keys.resize(id + 1, None);
        }
        let next = (!p.docked).then(|| {
            let body = p
                .profile
                .as_ref()
                .and_then(|p| p.flight.as_ref())
                .map_or_else(|| Body::spawn(id), |f| f.body);
            let ship = &catalog.ships[&p.ship];
            let cell = (body.x.div_euclid(CELL), body.y.div_euclid(CELL));
            (
                ((p.system(), p.place), cell),
                Collider {
                    body,
                    mass: f64::from(ship.mass_t.get()),
                    radius: f64::from(ship.radius_m()),
                },
            )
        });
        let key = next.map(|(key, _)| key);
        if self.keys[id] != key {
            if let Some((site, cell)) = self.keys[id] {
                let cells = self.sites.get_mut(&site).unwrap();
                let bucket = cells.get_mut(&cell).unwrap();
                bucket.remove(&id);
                if bucket.is_empty() {
                    cells.remove(&cell);
                }
                if cells.is_empty() {
                    self.sites.remove(&site);
                }
            }
            self.keys[id] = key;
        }
        if let Some(((site, cell), collider)) = next {
            self.sites
                .entry(site)
                .or_default()
                .entry(cell)
                .or_default()
                .insert(id, collider);
        }
    }
}

impl World {
    pub(crate) fn refresh_spacing(&mut self, id: usize) {
        if let Some(grid) = &mut self.spacing {
            grid.update(id, &self.pilots[id].record, &self.catalog);
        }
    }

    pub(super) fn separate(&mut self, id: usize, body: &mut Body) -> bool {
        let grid = self.spacing.get_or_insert_with(|| {
            let mut grid = Grid::default();
            for (i, p) in self.pilots.iter().enumerate() {
                grid.update(i, &p.record, &self.catalog);
            }
            grid
        });
        let p = &self.pilots[id].record;
        let ship = &self.catalog.ships[&p.ship];
        let Some(cells) = grid.sites.get(&(p.system(), p.place)) else {
            return false;
        };
        let radius = f64::from(ship.radius_m());
        let mass = f64::from(ship.mass_t.get());
        let start = weapon_key(self.now, id).1 as usize % self.pilots.len();
        let mut push = (0., 0.);
        let mut velocity = (f64::from(body.vx), f64::from(body.vy));
        let mut contacts = 0;
        let bounds = |v: i64| {
            v.saturating_sub(SEARCH).div_euclid(CELL)..=v.saturating_add(SEARCH).div_euclid(CELL)
        };
        let ys = bounds(body.y);
        for x in bounds(body.x) {
            let key = |y| (x, y);
            for (_, ids) in cells.range(key(*ys.start())..=key(*ys.end())) {
                // Rotate the sample in a crushed bucket so no fixed subset
                // dominates and a stacked fleet cannot force all-pairs work.
                for (&j, other) in ids.range(start..).chain(ids.range(..start)).take(48) {
                    if j == id {
                        continue;
                    }
                    let b = other.body.at(self.now);
                    let hard = radius + other.radius;
                    let soft = hard * 2.;
                    let x = b.x as f64 - body.x as f64;
                    let y = b.y as f64 - body.y as f64;
                    let vx = velocity.0 - f64::from(b.vx);
                    let vy = velocity.1 - f64::from(b.vy);
                    if x.abs() > soft + vx.abs() || y.abs() > soft + vy.abs() {
                        continue;
                    }
                    let d = (x * x + y * y).sqrt();
                    let share = other.mass / (mass + other.mass);
                    let (nx, ny) = if d > 0. {
                        (x / d, y / d)
                    } else {
                        // Opposite reproducible normals even at exact coincidence.
                        let angle = (weapon_key(id.min(j) as u64, id.max(j)).1 % 3600) as f64
                            * std::f64::consts::PI
                            / 1800.;
                        let sign = if id < j { 1. } else { -1. };
                        (sign * angle.cos(), sign * angle.sin())
                    };
                    if d < hard {
                        let depth = (hard - d + 1.) * share;
                        push.0 -= nx * depth;
                        push.1 -= ny * depth;
                        contacts += 1;
                    }
                    // Sweep the next second. Remove inward speed only, never
                    // convert a neighbour's momentum into a free speed boost.
                    let closing = vx * nx + vy * ny;
                    let inward = velocity.0 * nx + velocity.1 * ny;
                    if closing <= 0. || inward <= 0. || d - closing >= soft {
                        continue;
                    }
                    let t = (closing * d / (vx * vx + vy * vy)).min(1.);
                    let miss = (x - t * vx).hypot(y - t * vy);
                    if miss >= soft {
                        continue;
                    }
                    let brake = (closing - (d - hard).max(0.))
                        .max(0.)
                        .max(share * closing * (1. - miss / soft))
                        .min(inward);
                    velocity.0 -= brake * nx;
                    velocity.1 -= brake * ny;
                }
            }
        }
        if contacts > 0 {
            let scale = (contacts as f64)
                .sqrt()
                .max(push.0.hypot(push.1) / f64::from(ship.radius_m() * 2));
            body.x = body.x.saturating_add((push.0 / scale).round() as i64);
            body.y = body.y.saturating_add((push.1 / scale).round() as i64);
        }
        body.vx = velocity.0.round() as i32;
        body.vy = velocity.1.round() as i32;
        contacts > 0
    }
}
