// Generate once from the world seed. Spatial bins accelerate proximity queries
// but never constrain which stars can connect to one another.
use super::*;

type Point = (i32, i32);

#[derive(Debug, PartialEq)]
pub(super) struct Network {
    pub positions: Vec<Point>,
    pub lanes: Vec<Vec<u32>>,
    pub deep: Vec<bool>,
}
impl Rules {
    pub(super) fn network(&self) -> &Network {
        self.network.get_or_init(|| Network::generate(self))
    }
}
fn distance(a: Point, b: Point) -> i64 {
    i64::from(a.0 - b.0).pow(2) + i64::from(a.1 - b.1).pow(2)
}

// One linked list per search cell, padded with an empty border.
struct Bins {
    width: usize,
    size: i32,
    heads: Vec<usize>,
    next: Vec<usize>,
}
impl Bins {
    fn new(points: &[Point], size: i32) -> Self {
        let extent = points
            .iter()
            .map(|p| p.0.abs().max(p.1.abs()))
            .max()
            .unwrap();
        let mut bins = Self::empty(extent, size);
        for &p in points {
            bins.insert(p);
        }
        bins
    }
    fn empty(extent: i32, size: i32) -> Self {
        let width = 2 * (extent / size + 2) as usize + 1;
        Self {
            width,
            size,
            heads: vec![usize::MAX; width * width],
            next: Vec::new(),
        }
    }
    fn insert(&mut self, p: Point) {
        let cell = self.cell(p);
        self.next.push(self.heads[cell]);
        self.heads[cell] = self.next.len() - 1;
    }
    fn cell(&self, (x, y): Point) -> usize {
        let mid = (self.width / 2) as i32;
        (mid + y.div_euclid(self.size)) as usize * self.width
            + (mid + x.div_euclid(self.size)) as usize
    }
    fn nearby(&self, p: Point, mut visit: impl FnMut(usize)) {
        let c = self.cell(p);
        for row in [c - self.width, c, c + self.width] {
            for &first in &self.heads[row - 1..=row + 1] {
                let mut j = first;
                while j != usize::MAX {
                    visit(j);
                    j = self.next[j];
                }
            }
        }
    }
}
// Unwind the disk into four spokes. Use the same frame for star density
// and shortcuts so a gap in the chart is also a barrier to travel.
fn winding(x: i32, y: i32, radius: i64) -> (i64, i64) {
    let radial = distance((x, y), (0, 0)).isqrt();
    let t = radial * 2000 / radius - 1000;
    let (x, y) = (i64::from(x), i64::from(y));
    let c = 1000000 - t * t;
    let s = 2000 * t;
    let norm = 1000000 + t * t;
    ((x * c - y * s) / norm, (x * s + y * c) / norm)
}
fn disk_radius(r: &Rules) -> i32 {
    // Keep disk area proportional to population, independent of the viewport.
    const RADIUS_SQUARED_PER_SYSTEM: u64 = 14_566;
    (u64::from(r.systems) * RADIUS_SQUARED_PER_SYSTEM).isqrt() as i32
}
fn arm(r: &Rules, (x, y): Point) -> Option<u8> {
    let radius = i64::from(disk_radius(r));
    let (u, v) = winding(x, y, radius);
    if u * u + v * v < (radius / 5).pow(2) {
        return None;
    }
    Some(u8::from(u > v) + 2 * u8::from(u > -v))
}
fn scatter(r: &Rules) -> Vec<Point> {
    const LOCAL: i32 = 280;
    const LIMIT: usize = 8;

    let radius = disk_radius(r);
    // Smooth seeded density varies across the disk. The fade at the rim
    // breaks up the outline without assigning stars to groups.
    let spacing = (radius / 5).max(650);
    let density = |(x, y): Point| {
        let sample =
            |a: i32, b: i32| (r.hash((a + 64) as u32 * 256 + (b + 64) as u32) % 1024) as i64;
        let (a, b) = (x.div_euclid(spacing), y.div_euclid(spacing));
        let mix =
            |lo, hi, v: i32| lo + (hi - lo) * i64::from(v.rem_euclid(spacing)) / i64::from(spacing);
        mix(
            mix(sample(a, b), sample(a + 1, b), x),
            mix(sample(a, b + 1), sample(a + 1, b + 1), x),
            y,
        )
    };
    let mut seq = 100000;
    let mut roll = |limit: i32| {
        seq += 1;
        (r.hash(seq) % limit as u64) as i32
    };
    let mut points = Vec::with_capacity(r.systems as usize);
    let mut bins = Bins::empty(radius, LOCAL);
    let mut counts = vec![0u8; r.systems as usize];
    let outer = i64::from(radius).pow(2);
    while points.len() < r.systems as usize {
        let x = roll(2 * radius + 1) - radius;
        let y = roll(2 * radius + 1) - radius;
        let d = distance((x, y), (0, 0));
        if d > outer {
            continue;
        }
        let (u, v) = winding(x, y, i64::from(radius));
        let wave = density((u as i32, v as i32)) - 512;
        let span = u.abs().max(v.abs()).max(i64::from(radius) / 4);
        let offset = u.abs().min(v.abs()) * 1000 / span;
        let ridge = (720 - offset + wave / 3).max(0);
        let weight = (28 + ridge + wave / 16).clamp(12, 850);
        if i64::from(roll(850)) * outer < weight * ((outer - d) * 4).min(outer) {
            let p = (x, y);
            let mut near = [0; LIMIT];
            let mut count = 0;
            let mut valid = true;
            bins.nearby(p, |i| {
                let dist = distance(points[i], p);
                if dist <= i64::from(LOCAL).pow(2) {
                    if dist < 115 * 115 || count == LIMIT || counts[i] as usize >= LIMIT {
                        valid = false;
                        return;
                    }
                    near[count] = i;
                    count += 1;
                }
            });
            if !valid {
                continue;
            }
            for &i in &near[..count] {
                counts[i] += 1;
            }
            counts[points.len()] = count as u8;
            bins.insert(p);
            points.push(p);
        }
    }
    // IDs below the core threshold must actually occupy the centre.
    points.sort_unstable_by_key(|&p| (distance(p, (0, 0)), p));
    points
}

fn side(a: Point, b: Point, c: Point) -> i64 {
    i64::from(b.0 - a.0) * i64::from(c.1 - a.1) - i64::from(b.1 - a.1) * i64::from(c.0 - a.0)
}
fn crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    side(a, b, c).signum() * side(a, b, d).signum() < 0
        && side(c, d, a).signum() * side(c, d, b).signum() < 0
}
fn hub(r: &Rules, id: usize) -> bool {
    r.hash(id as u32 ^ 0x817564a3).is_multiple_of(7)
}
impl Network {
    fn candidates(r: &Rules) -> Self {
        let positions = scatter(r);
        let mut chart = Self {
            lanes: vec![vec![]; positions.len()],
            deep: vec![true; positions.len()],
            positions,
        };
        chart.connect(r, 360);
        chart.bridge();
        chart.spokes(r);
        chart
    }
    fn generate(r: &Rules) -> Self {
        let mut chart = Self::candidates(r);
        chart.thin_lanes(r);
        // Mark the inner 19 jumps once, using final lanes and ignoring wormholes.
        chart.deep[0] = false;
        let mut queue = std::collections::VecDeque::from([(0, 0)]);
        while let Some((i, distance)) = queue.pop_front() {
            for &next in &chart.lanes[i] {
                let j = next as usize;
                if std::mem::replace(&mut chart.deep[j], false) && distance + 1 < 19 {
                    queue.push_back((j, distance + 1));
                }
            }
        }
        chart
    }
    // Greedy graph spanner. Prioritize hub spokes, then favor shorter links. A lane may be
    // omitted only if its replacement already exists and stays in the graph.
    fn thin_lanes(&mut self, r: &Rules) {
        let arms: Vec<_> = self.positions.iter().map(|&p| arm(r, p)).collect();
        let mut edges = Vec::new();
        for (a, lanes) in self.lanes.iter_mut().enumerate() {
            for b in lanes.drain(..).map(|id| id as usize) {
                if a < b {
                    // Build local routes first. Only add an inter-arm pass when
                    // the existing route would require a substantial detour.
                    let limit = match (arms[a], arms[b]) {
                        (Some(i), Some(j)) if i != j => 24,
                        _ if hub(r, a) || hub(r, b) => 3,
                        _ => 5,
                    };
                    let jitter = r.hash((a as u32).wrapping_mul(100003) ^ b as u32) % 100;
                    edges.push((
                        limit,
                        distance(self.positions[a], self.positions[b]) * (50 + jitter as i64),
                        a,
                        b,
                    ));
                }
            }
        }
        edges.sort_unstable();
        let mut seen = vec![usize::MAX; self.positions.len()];
        let mut queue = std::collections::VecDeque::new();
        for (epoch, (limit, _, a, b)) in edges.into_iter().enumerate() {
            queue.clear();
            queue.push_back((a, 0));
            seen[a] = epoch;
            while let Some((i, depth)) = queue.pop_front() {
                if depth == limit || seen[b] == epoch {
                    break;
                }
                for &next in &self.lanes[i] {
                    let j = next as usize;
                    if seen[j] != epoch {
                        seen[j] = epoch;
                        queue.push_back((j, depth + 1));
                    }
                }
            }
            if seen[b] != epoch {
                self.lanes[a].push(b as u32);
                self.lanes[b].push(a as u32);
            }
        }
    }
    // Boruvka's algorithm. Extend only disconnected regions, so a lone
    // outlier never expands the local lane search across the entire disk.
    fn bridge(&mut self) {
        let mut radius = 720;
        loop {
            let mut group = vec![usize::MAX; self.lanes.len()];
            let mut count = 0;
            for root in 0..group.len() {
                if group[root] != usize::MAX {
                    continue;
                }
                group[root] = count;
                let mut stack = vec![root];
                while let Some(i) = stack.pop() {
                    for &next in &self.lanes[i] {
                        let j = next as usize;
                        if group[j] == usize::MAX {
                            group[j] = count;
                            stack.push(j);
                        }
                    }
                }
                count += 1;
            }
            if count == 1 {
                return;
            }
            let mut best = vec![(i64::MAX, 0, 0); count];
            let bins = Bins::new(&self.positions, radius);
            for (i, &p) in self.positions.iter().enumerate() {
                if group[i] == 0 {
                    continue;
                }
                let edge = &mut best[group[i]];
                bins.nearby(p, |j| {
                    if group[i] != group[j] {
                        *edge = (*edge).min((distance(p, self.positions[j]), i.min(j), i.max(j)));
                    }
                });
            }
            for (d, a, b) in best {
                if d <= i64::from(radius).pow(2) && !self.lanes[a].contains(&(b as u32)) {
                    self.lanes[a].push(b as u32);
                    self.lanes[b].push(a as u32);
                }
            }
            radius *= 2;
        }
    }
    // A junction can span a bend instead of forcing every nearby system
    // to participate in the through route.
    fn spokes(&mut self, r: &Rules) {
        let points = &self.positions;
        let bins = Bins::new(points, 340);
        for (a, &p) in points.iter().enumerate() {
            if !hub(r, a) {
                continue;
            }
            let mut nearby = Vec::new();
            bins.nearby(p, |b| {
                if a != b {
                    nearby.push((distance(p, points[b]), b))
                }
            });
            nearby.sort_unstable();
            for &(d, b) in &nearby {
                if d > 340 * 340 || self.lanes[a].len() >= 7 {
                    break;
                }
                if self.lanes[a].contains(&(b as u32)) {
                    continue;
                }
                let q = points[b];
                if nearby.iter().any(|&(u, c)| {
                    let v = distance(q, points[c]);
                    4 * (u + v) < 3 * d
                        || self.lanes[c]
                            .iter()
                            .any(|&j| crosses(p, q, points[c], points[j as usize]))
                }) {
                    continue;
                }
                self.lanes[a].push(b as u32);
                self.lanes[b].push(a as u32);
            }
        }
    }
    fn connect(&mut self, r: &Rules, radius: i32) {
        let points = &self.positions;
        let bins = Bins::new(points, radius);
        let mut near = Vec::new();
        for (a, &p) in points.iter().enumerate() {
            near.clear();
            bins.nearby(p, |b| {
                let d = distance(p, points[b]);
                if a != b && d <= i64::from(radius).pow(2) {
                    near.push((d, b));
                }
            });
            near.sort_unstable();
            for &(d, b) in &near {
                if a >= b {
                    continue;
                }
                // Retain relative neighbours, plus a seeded fraction of short
                // Gabriel edges for bypasses. Only exact ties can cross.
                let bypass = hub(r, a) || hub(r, b);
                let blocked = near.iter().take_while(|&&(u, _)| u < d).any(|&(u, c)| {
                    let v = distance(points[b], points[c]);
                    if bypass { u + v < d } else { v < d }
                });
                if blocked {
                    continue;
                }
                if near.iter().take_while(|&&(u, _)| u <= d).any(|&(_, c)| {
                    self.lanes[c]
                        .iter()
                        .any(|&j| crosses(p, points[b], points[c], points[j as usize]))
                }) {
                    continue;
                }
                self.lanes[a].push(b as u32);
                self.lanes[b].push(a as u32);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    #[test]
    fn local_detours_stay_short_and_inter_arm_passes_are_sparse() {
        let rules = Catalog::bundled().frontier.unwrap();
        let candidates = Network::candidates(&rules);
        let chart = rules.network();
        assert_eq!(chart.positions, candidates.positions);
        let mut passes = 0;
        let mut omitted_passes = 0;
        for (a, neighbors) in candidates.lanes.iter().enumerate() {
            let mut hops = vec![usize::MAX; chart.lanes.len()];
            hops[a] = 0;
            let mut queue = std::collections::VecDeque::from([a]);
            while let Some(i) = queue.pop_front() {
                if hops[i] == 24 {
                    break;
                }
                for &j in &chart.lanes[i] {
                    let j = j as usize;
                    if hops[j] == usize::MAX {
                        hops[j] = hops[i] + 1;
                        queue.push_back(j);
                    }
                }
            }
            for &b in neighbors {
                if b as usize <= a {
                    continue;
                }
                let left = arm(&rules, chart.positions[a]);
                let right = arm(&rules, chart.positions[b as usize]);
                let limit = if left.is_some() && right.is_some() && left != right {
                    if hops[b as usize] == 1 {
                        passes += 1;
                    } else {
                        omitted_passes += 1;
                    }
                    24
                } else if hub(&rules, a) || hub(&rules, b as usize) {
                    3
                } else {
                    5
                };
                assert!(hops[b as usize] <= limit);
            }
        }
        eprintln!("{passes} inter-arm lanes, {omitted_passes} bypasses omitted");
        assert!(passes > 0 && omitted_passes >= passes);
    }
    #[test]
    fn stars_fill_a_circular_disk() {
        let rules = Catalog::bundled().frontier.unwrap();
        let radius = disk_radius(&rules);
        let points = &rules.network().positions;
        assert!(
            points
                .iter()
                .all(|&p| distance(p, (0, 0)) <= i64::from(radius).pow(2))
        );
        for extent in [
            points.iter().map(|p| p.0.abs()).max(),
            points.iter().map(|p| p.1.abs()).max(),
        ] {
            assert!(extent.unwrap() > radius * 9 / 10);
        }
    }
    #[test]
    fn extreme_densities_are_rare_in_the_interior() {
        let rules = Catalog::bundled().frontier.unwrap();
        let points = &rules.network().positions;
        // Sample equal areas inside the default disk, excluding the fading rim.
        let mut counts = Vec::new();
        for x in -25..=25 {
            for y in -25..=25 {
                if x * x + y * y <= 25 * 25 {
                    counts.push(
                        points
                            .iter()
                            .filter(|&&p| distance(p, (x * 177, y * 177)) <= 550 * 550)
                            .count(),
                    );
                }
            }
        }
        let mean = counts.iter().sum::<usize>() as f64 / counts.len() as f64;
        let sparse = counts.iter().filter(|&&n| (n as f64) < mean * 0.5).count();
        let crowded = counts.iter().filter(|&&n| n as f64 > mean * 1.5).count();
        assert!(sparse * 10 < counts.len() && crowded * 10 < counts.len());
    }
    #[test]
    fn close_neighbors_do_not_pile_up() {
        let rules = Catalog::bundled().frontier.unwrap();
        let points = &rules.network().positions;
        // Check local crowding around each star, including the rim.
        let bins = Bins::new(points, 280);

        for (i, &p) in points.iter().enumerate() {
            let mut neighbors = 0;
            bins.nearby(p, |j| {
                if i != j && distance(p, points[j]) <= 280 * 280 {
                    neighbors += 1;
                }
            });
            assert!(neighbors <= 8);
        }
    }
    #[test]
    fn connected_spaced_reproducible() {
        for n in [2, 26, 101, 2499, 2500, 100000] {
            let mut r = Catalog::bundled().frontier.unwrap();
            r.systems = n;
            let graph = r.network();
            let mut depth = vec![usize::MAX; n as usize];
            let mut queue = std::collections::VecDeque::from([0]);
            depth[0] = 0;
            while let Some(a) = queue.pop_front() {
                assert!(!graph.lanes[a].is_empty());
                for &b in &graph.lanes[a] {
                    assert_ne!(a, b as usize);
                    assert!(graph.lanes[b as usize].contains(&(a as u32)));
                    if depth[b as usize] == usize::MAX {
                        depth[b as usize] = depth[a] + 1;
                        queue.push_back(b as usize);
                    }
                }
            }
            assert!(!depth.contains(&usize::MAX));
            for (i, &jumps) in depth.iter().enumerate() {
                assert_eq!(graph.deep[i], jumps >= 20);
            }
            // Spatial buckets bound the separation check even on large charts.
            let mut buckets: HashMap<_, Vec<Point>> = HashMap::new();
            for &p in &graph.positions {
                let (x, y) = (p.0.div_euclid(115), p.1.div_euclid(115));
                for i in x - 1..=x + 1 {
                    for j in y - 1..=y + 1 {
                        if let Some(q) = buckets.get(&(i, j)) {
                            assert!(q.iter().all(|&other| distance(other, p) >= 115 * 115));
                        }
                    }
                }
                buckets.entry((x, y)).or_default().push(p);
            }
            assert!(
                graph
                    .positions
                    .windows(2)
                    .all(|p| distance(p[0], (0, 0)) <= distance(p[1], (0, 0)))
            );
            if n == 2500 {
                let mut segments = Vec::new();
                for (i, lanes) in graph.lanes.iter().enumerate() {
                    for &j in lanes {
                        if i >= j as usize {
                            continue;
                        }
                        let a = graph.positions[i];
                        let b = graph.positions[j as usize];
                        assert!(!segments.iter().any(|&(c, d)| crosses(a, b, c, d)));
                        segments.push((a, b));
                    }
                }
                assert_eq!(&Network::generate(&r), graph);
                let edges = graph.lanes.iter().map(Vec::len).sum::<usize>() / 2;
                let dead = graph.lanes.iter().filter(|l| l.len() == 1).count();
                let span = depth.iter().max().unwrap();
                eprintln!("edges {edges} dead ends {dead} farthest from New Sol {span}");
                assert!(edges > n as usize && dead > 0 && *span >= 20);
                r.seed += 1;
                assert_ne!(
                    Network::generate(&r).positions,
                    r.network.get().unwrap().positions
                );
            }
        }
    }
}
