// Generate once from the world seed. Spatial bins accelerate proximity queries
// but never constrain which stars can connect to one another.
use super::*;

type Point = (i32, i32);

#[derive(Debug, PartialEq)]
pub(super) struct Network {
    pub positions: Vec<Point>,
    pub lanes: Vec<Vec<u32>>,
    pub names: Vec<String>,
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
    (u64::from(r.systems) * RADIUS_SQUARED_PER_SYSTEM)
        .isqrt()
        .max(400) as i32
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
    let inner = radius / 6;
    // Only the starter neighborhood is planted. The rest of the core uses
    // the same winding density field and lane rules as the outer arms.
    for p in [
        (inner, 0),
        (inner + 12, -152),
        (inner + 55, 162),
        (inner + 138, -22),
    ]
    .into_iter()
    .take(r.systems as usize)
    {
        bins.nearby(p, |i| {
            if distance(points[i], p) <= i64::from(LOCAL).pow(2) {
                counts[i] += 1;
                counts[points.len()] += 1;
            }
        });
        bins.insert(p);
        points.push(p);
    }
    let outer = i64::from(radius).pow(2);
    while points.len() < r.systems as usize {
        let x = roll(2 * radius + 1) - radius;
        let y = roll(2 * radius + 1) - radius;
        let d = distance((x, y), (0, 0));
        if d > outer || d < i64::from(inner + 35).pow(2) {
            continue;
        }
        let (u, v) = winding(x, y, i64::from(radius));
        let wave = density((u as i32, v as i32)) - 512;
        let span = u.abs().max(v.abs()).max(i64::from(radius) / 4);
        let offset = u.abs().min(v.abs()) * 1000 / span;
        // Leave uneven inlets between the four arm roots.
        let gap = (offset - 180 - wave / 2).clamp(0, 800);
        if d < (i64::from(inner + 35) + gap * i64::from(radius) / 10000).pow(2) {
            continue;
        }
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
    // The policed core wraps around the central void.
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
// The perpendicular foot is inside the segment only when the squared
// endpoint radii differ by less than the squared length of the lane.
fn clear(a: Point, b: Point, exclusion: i64) -> bool {
    let len = distance(a, b);
    (distance(a, (0, 0)) - distance(b, (0, 0))).abs() >= len
        || i128::from(side(a, b, (0, 0))).pow(2) >= i128::from(exclusion.pow(2)) * i128::from(len)
}
fn hub(r: &Rules, id: usize) -> bool {
    r.hash(id as u32 ^ 0x817564a3).is_multiple_of(7)
}
impl Network {
    fn candidates(r: &Rules) -> Self {
        let positions = scatter(r);
        let mut chart = Self {
            lanes: vec![vec![]; positions.len()],
            names: Vec::new(),
            deep: vec![true; positions.len()],
            positions,
        };
        chart.connect(r, 360);
        chart.bridge(r);
        chart.spokes(r);
        chart
    }
    fn generate(r: &Rules) -> Self {
        let mut chart = Self::candidates(r);
        chart.thin_lanes(r);
        chart.place_patrols(r);
        chart.names = r.chart_names(&chart.lanes);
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
    // Choose station neighborhoods after routing so security never changes
    // the physical lanes. Keep the wire format's contiguous policed ID range.
    fn place_patrols(&mut self, r: &Rules) {
        let core = r.core.min(r.systems) as usize;
        let reach = (core * 4).min(self.lanes.len());
        let mut centers: Vec<_> = (0..reach).collect();
        // Favor the inner edge, with scattered outposts up the arms.
        centers.sort_unstable_by_key(|&i| {
            (
                (r.hash(i as u32 ^ 0xd391) % reach as u64) as usize + i / 3,
                i,
            )
        });
        let mut policed = vec![false; self.lanes.len()];
        policed[0] = true;
        let mut remaining = core - 1;
        // Secure the starter markets first. Other stations come in small
        // groups along real lanes, leaving gaps even near the black hole.
        let starter = self.lanes[0].iter().map(|&n| (n as usize, usize::MAX));
        for (center, size) in starter.chain(centers.into_iter().map(|i| (i, 3))) {
            if remaining == 0 {
                break;
            }
            if policed[center] && size == 3 {
                continue;
            }
            for i in std::iter::once(center)
                .chain(self.lanes[center].iter().map(|&n| n as usize))
                .take(size)
            {
                if !policed[i] {
                    policed[i] = true;
                    remaining -= 1;
                    if remaining == 0 {
                        break;
                    }
                }
            }
        }
        // Swap only the displaced systems. This permutation is its own inverse.
        let mut ids: Vec<_> = (0..r.systems).collect();
        let gaps = (0..core).filter(|&i| !policed[i]);
        let outposts = (core..self.lanes.len()).filter(|&i| policed[i]);
        for (a, b) in gaps.zip(outposts) {
            ids.swap(a, b);
            self.positions.swap(a, b);
            self.lanes.swap(a, b);
        }
        for j in self.lanes.iter_mut().flatten() {
            *j = ids[*j as usize];
        }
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
                        // Keep direct jumps to New Sol’s starter markets.
                        _ if a == 0 => 1,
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
    fn bridge(&mut self, r: &Rules) {
        let exclusion = i64::from(disk_radius(r) / 8);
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
                    if group[i] != group[j] && clear(p, self.positions[j], exclusion) {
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
        let exclusion = i64::from(disk_radius(r) / 8);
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
                if self.lanes[a].contains(&(b as u32)) || !clear(p, points[b], exclusion) {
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
        let exclusion = i64::from(disk_radius(r) / 8);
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
                if a >= b || !clear(p, points[b], exclusion) {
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
        let mut chart = Network::candidates(&rules);
        chart.thin_lanes(&rules);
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
    fn policing_leaves_wild_gaps_and_extends_along_the_arms() {
        let r = Catalog::bundled().frontier.unwrap();
        let chart = r.network();
        let mut order: Vec<_> = (0..r.systems).collect();
        order.sort_by_key(|&i| distance(chart.positions[i as usize], (0, 0)));
        let displaced = order[..r.core as usize]
            .iter()
            .filter(|&&i| i >= r.core)
            .count();
        assert!(
            (25..=70).contains(&displaced),
            "{displaced} wild systems in the inner hundred"
        );
        assert!(order[200..].iter().any(|&i| i < r.core));
        for &i in &chart.lanes[0] {
            assert!(i < r.core);
            assert!(chart.lanes[i as usize].iter().all(|&j| j < r.core));
        }
        assert_eq!(order[0], 0);
    }

    #[test]
    fn lanes_wrap_around_the_black_hole() {
        for (seed, n) in [2, 3, 4, 5, 11, 26, 40, 55, 83, 101, 200, 700, 2500, 100000]
            .into_iter()
            .enumerate()
        {
            let mut r = Catalog::bundled().frontier.unwrap();
            r.systems = n;
            r.seed += seed as u64;
            let chart = r.network();
            let exclusion = i64::from(disk_radius(&r) / 8);
            for (i, lanes) in chart.lanes.iter().enumerate() {
                let a = chart.positions[i];
                assert!(distance(a, (0, 0)) >= exclusion.pow(2));
                for &j in lanes {
                    let b = chart.positions[j as usize];
                    let len = distance(a, b);
                    if (distance(a, (0, 0)) - distance(b, (0, 0))).abs() < len {
                        assert!(side(a, b, (0, 0)).pow(2) >= exclusion.pow(2) * len);
                    }
                }
            }
        }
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
            let mut names = std::collections::HashSet::new();
            for name in &graph.names {
                assert!(names.insert(name.to_ascii_lowercase()), "{name}");
            }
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
