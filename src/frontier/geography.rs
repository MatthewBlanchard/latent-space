use super::*;
use std::collections::BTreeSet;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Geography {
    roots: Vec<String>,
    suffixes: Vec<String>,
    prefixes: Vec<String>,
    stars: Vec<String>,
    station_name: String,
    belt_name: String,
    layouts: Vec<Vec<Vec<Value>>>,
    named: BTreeMap<u32, String>,
    wormhole_interval: u32,
}
impl Default for Geography {
    fn default() -> Self {
        serde_json::from_str(include_str!("../../data/geography.json")).expect("bundled geography")
    }
}
impl Geography {
    fn system_name(&self, s: u32) -> String {
        if let Some(name) = self.named.get(&s) {
            return name.clone();
        }
        // Use each root alone first. Rotate the suffixes so consecutive
        // systems don't all end in the same word.
        let i = s as usize % self.roots.len();
        let round = s as usize / self.roots.len();
        let root = &self.roots[i];
        if round == 0 {
            return root.clone();
        }
        let suffix = &self.suffixes[(i + round - 1) % self.suffixes.len()];
        match (round - 1) / self.suffixes.len() {
            0 => format!("{root} {suffix}"),
            n => format!("{} {root} {suffix}", self.prefixes[n - 1]),
        }
    }

    pub(super) fn validate(&self, systems: u32) -> anyhow::Result<()> {
        ensure!(
            self.wormhole_interval > 0
                && !self.roots.is_empty()
                && !self.suffixes.is_empty()
                && !self.stars.is_empty()
                && self.layouts.len() >= 2,
            "invalid geography"
        );
        ensure!(
            self.named.values().all(|s| !s.trim().is_empty())
                && self.named.values().collect::<BTreeSet<_>>().len() == self.named.len(),
            "duplicate or empty system name"
        );
        let rounds = (systems as usize).div_ceil(self.roots.len());
        ensure!(
            rounds <= 1 + self.suffixes.len() * (1 + self.prefixes.len())
                && self
                    .roots
                    .iter()
                    .chain(&self.suffixes)
                    .chain(&self.prefixes)
                    .all(|word| !word.trim().is_empty()),
            "insufficient or empty system name components"
        );
        for layout in &self.layouts {
            ensure!((1..=256).contains(&layout.len()), "invalid orbit count");
            for (i, body) in layout.iter().enumerate() {
                ensure!(
                    body.get(1)
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                        && ((body[0] == "planet" && body.len() == 2)
                            || (body[0] == "moon"
                                && body.len() == 3
                                && body[2].as_u64().is_some_and(
                                    |n| n < i as u64 && layout[n as usize][0] == "planet"
                                ))),
                    "invalid orbital body"
                );
            }
        }
        Ok(())
    }
}
impl Place {
    pub(crate) fn structure(self) -> bool {
        matches!(
            self,
            Self::Port | Self::Outpost | Self::FuelDepot | Self::Shipyard
        )
    }
}
impl Rules {
    pub fn has_belt(&self, s: u32) -> bool {
        s == 0 || s == self.core || !(self.hash(s) >> 40).is_multiple_of(4)
    }
    pub(crate) fn exists(&self, s: u32, p: Place) -> bool {
        match p {
            Place::Port => true, // The lane arrival point exists even without a station.
            Place::Field => self.has_belt(s),
            Place::Outpost => s < self.core && self.has_belt(s),
            Place::FuelDepot | Place::Shipyard => s < self.core,
            Place::Orbit(n) => self.has_orbit(s, n),
        }
    }
    pub(crate) fn present(&self, s: u32, p: Place, g: &Galaxy) -> bool {
        self.exists(s, p) || (p == Place::FuelDepot && g.depots.contains_key(&s))
    }
    pub(crate) fn can_dock(&self, s: u32, p: Place, g: &Galaxy) -> bool {
        p.structure()
            && self.present(s, p, g)
            && (p != Place::Port || s < self.core || g.exchanges.contains_key(&format!("{s}/Port")))
    }
    // Coordinates are thousandths of the system map radius. Send one template
    // per layout so fleet subscriptions never repeat coordinates per pilot.
    fn point(&self, layout: usize, p: Place) -> (Option<Place>, i32, i32) {
        let bodies = &self.geography.layouts[layout];
        let home = Place::Orbit(if layout == 0 && bodies.len() > 2 {
            2
        } else {
            0
        });
        let (parent, dx, dy) = match p {
            Place::Field => return (None, 17, 550),
            Place::Outpost => (Place::Field, 115, 20),
            Place::Port => (home, -90, 45),
            Place::FuelDepot => (home, -106, -65),
            Place::Shipyard => (home, 38, 90),
            Place::Orbit(n) => {
                let i = n as usize;
                if let Some(parent) = bodies[i].get(2).and_then(Value::as_u64) {
                    let angle = -2.5 + 1.67 * (i - parent as usize - 1) as f64;
                    let radius = 38. + 17. * (i - parent as usize - 1) as f64;
                    (
                        Place::Orbit(parent as u16),
                        (radius * angle.cos()).round() as i32,
                        (radius * angle.sin()).round() as i32,
                    )
                } else {
                    let planets =
                        |list: &[Vec<Value>]| list.iter().filter(|b| b.len() == 2).count();
                    let index = planets(&bodies[..i]);
                    let slot = (7. * index as f64 / planets(bodies).saturating_sub(1).max(1) as f64)
                        .round() as usize;
                    let radius = [167., 258., 363., 472., 654., 777., 897., 1015.][slot];
                    let angle = [3.5, 0.77, 5.44, 2.19, 3.89, -0.31, 1.24, 2.94]
                        .get(index)
                        .copied()
                        .unwrap_or(index as f64 * 2.4);
                    return (
                        None,
                        (radius * angle.cos()).round() as i32,
                        (radius * angle.sin()).round() as i32,
                    );
                }
            }
        };
        let (_, x, y) = self.point(layout, parent);
        (Some(parent), x + dx, y + dy)
    }
    pub(crate) fn near(&self, s: u32, from: Place, to: Place) -> bool {
        if !self.exists(s, to) && to != Place::FuelDepot {
            return false;
        }
        let l = self.layout(s);
        let (_, x, y) = self.point(l, from);
        let (_, a, b) = self.point(l, to);
        (x - a).pow(2) + (y - b).pow(2) <= 160 * 160
    }
    pub(super) fn points(&self, l: usize) -> BTreeMap<String, (Option<Place>, i32, i32)> {
        (0..self.geography.layouts[l].len())
            .map(|i| Place::Orbit(i as u16))
            .chain([
                Place::Port,
                Place::Outpost,
                Place::FuelDepot,
                Place::Shipyard,
                Place::Field,
            ])
            .map(|p| {
                (
                    match p {
                        Place::Orbit(n) => n.to_string(),
                        _ => format!("{p:?}"),
                    },
                    self.point(l, p),
                )
            })
            .collect()
    }

    pub(super) fn layout(&self, s: u32) -> usize {
        if s == 0 {
            0
        } else {
            1 + (self.hash(s) >> 8) as usize % (self.geography.layouts.len() - 1)
        }
    }
    pub fn has_orbit(&self, s: u32, n: u16) -> bool {
        s < self.systems && (n as usize) < self.geography.layouts[self.layout(s)].len()
    }
    pub(super) fn name(&self, s: u32) -> String {
        self.geography.system_name(s)
    }
    pub(super) fn wormhole(&self, s: u32) -> Option<u32> {
        let other = self.systems - 1 - s;
        (s >= self.core
            && other >= self.core
            && s != other
            && self
                .hash(s.min(other))
                .is_multiple_of(self.geography.wormhole_interval.into()))
        .then_some(other)
    }
}
impl World {
    pub(crate) fn surveyed(&self, org: usize, s: u32) -> bool {
        self.galaxy()
            .and_then(|g| g.surveys.get(&org))
            .is_some_and(|set| set.contains(&s))
    }
    pub(crate) fn chart_data(&self) -> Value {
        let Some(r) = self.catalog.frontier.as_ref() else {
            return Value::Null;
        };
        let g = &r.geography;
        let rows = (0..r.systems)
            .map(|s| {
                let h = r.hash(s);
                let (x, y) = r.network().positions[s as usize];
                // Chart-only height. A triangular distribution keeps most stars
                // near the disk without feeding elevation into lane generation.
                let z = if s == 0 {
                    0
                } else {
                    let roll = r.hash(s ^ 0x8000_0000);
                    (roll % 97) as i32 - ((roll >> 32) % 97) as i32
                };
                json!([
                    r.name(s),
                    x,
                    y,
                    r.lanes(s),
                    r.resource(s),
                    r.layout(s),
                    g.stars[if s == 0 {
                        0
                    } else {
                        (h >> 24) as usize % g.stars.len()
                    }],
                    if s == 0 || !r.has_belt(s) {
                        None
                    } else {
                        Some(r.capacity(s))
                    },
                    z,
                    if s != 0 && r.has_belt(s) {
                        Some([r.density(s)])
                    } else {
                        None
                    }
                ])
            })
            .collect::<Vec<_>>();
        // All unopened books of a specialty share the same NPC seed.
        let mut quotes = BTreeMap::new();
        for s in 0..r.core {
            let key = if s == 0 {
                "home".to_owned()
            } else if r.has_belt(s) {
                r.resource(s).to_owned()
            } else {
                format!("{}/import", r.resource(s))
            };
            quotes.entry(key).or_insert_with(|| {
                let orders=Exchange::seed(r,s).orders.iter().map(|o|
                    json!({"id":o.id,"item":o.item,"buy":o.buy,"price":o.price,"units":o.units,"npc":true})
                ).collect::<Vec<_>>();
                json!({"orders":orders,"history":[]})
            });
        }
        let fees = r
            .recipes
            .iter()
            .map(|(k, v)| (k, (&v.facility, v.fee)))
            .collect::<BTreeMap<_, _>>();
        let home = self
            .catalog
            .stations
            .facilities
            .iter()
            .map(|f| (&f.id, f.station))
            .collect::<Vec<_>>();
        let positions = (0..g.layouts.len())
            .map(|l| r.points(l))
            .collect::<Vec<_>>();
        json!({"homeDepot":fuel::Depot::npc(0,self.catalog.fuel_price).public(),"openingDepot":fuel::Depot::npc(1,self.catalog.fuel_price).public(),"positions":positions,"homeSupplies":Exchange::home_supplies(),"openingSupplies":Exchange::initial_supplies(),"quotes":quotes,"rows":rows,"core":r.core,"layouts":g.layouts,"stationName":g.station_name,"belt":g.belt_name,"fees":fees,"slots":r.slots,"home":home})
    }
    pub(crate) fn observation(&self, s: u32, org: usize) -> Value {
        self.sensor_view(s, self.surveyed(org, s), self.now)
    }
    fn sensor_view(&self, s: u32, surveyed: bool, at: u64) -> Value {
        let Some(r) = self.catalog.frontier.as_ref() else {
            return Value::Null;
        };
        let g = self.galaxy();
        let mut data = json!({"system":s,"at":at,"remaining":if s==0 {json!(self.field)}else if r.has_belt(s){json!(self.deposit_remaining(s))}else{Value::Null},
            "wrecks":g.and_then(|v|v.wrecks.get(&s)).copied().unwrap_or(0)});
        self.threats(s, surveyed, &mut data);
        if let Some(bins) = g.and_then(|v| v.containers.get(&s)) {
            data["containers"] = Value::Array(bins.iter().map(|((place,source),items)|
                json!({"place":place,"source":source,"items":items})).collect());
        }
        if s != 0 && r.has_belt(s) {
            data["deposit"] = r.deposit(s);
            data["stock"] = json!({"ore":self.mineral_stock(s,"ore"), (r.resource(s)):self.mineral_stock(s,r.resource(s))});
        }
        if let Some(at) = g.and_then(|v| v.combat.get(&s)) {
            data["lastCombat"] = json!(at);
        }
        if surveyed {
            data["discovery"] = self.discovery(s);
            if !r.has_belt(s) {
                return data;
            }

            data["stocks"] = json!([s + r.systems, s + 2 * r.systems].map(|id| self.reserve(id)));
            data["reserves"] = json!([
                self.deposit_remaining(s + r.systems),
                self.deposit_remaining(s + 2 * r.systems)
            ]);
        }
        data
    }
    pub(crate) fn discovery(&self, s: u32) -> Value {
        let r = self.catalog.frontier.as_ref().unwrap();
        let veins = if r.has_belt(s) {
            vec![r.deposit(s + r.systems), r.deposit(s + 2 * r.systems)]
        } else {
            vec![]
        };
        json!({"deposits":veins,"wormhole":r.wormhole(s),"anomaly":(["ion cloud","gravitational lens","dust plume"][(r.hash(s)>>19) as usize%3]),"orbit":(r.hash(s)>>27) as usize%r.geography.layouts[r.layout(s)].len()})
    }
    pub(crate) fn slot_released(&self, key: &str, at: u64) -> bool {
        self.galaxy().unwrap().exchanges[key]
            .slots
            .values()
            .any(|v| v.contains(&at))
    }
    pub(crate) fn public_industry(&self, key: &str, at: u64) -> Value {
        let x = &self.galaxy().unwrap().exchanges[key];
        json!({"slots":x.slots,"supplies":x.supplies,"rentals":x.listings(),"district":x.district,"at":at})
    }
    pub(crate) fn discoveries(&self) -> BTreeMap<u32, Value> {
        self.galaxy()
            .into_iter()
            .flat_map(|g| g.surveys.values().flatten())
            .map(|s| (*s, self.discovery(*s)))
            .collect()
    }
    pub(crate) fn initial_updates(&self) -> Vec<crate::store::ExchangeUpdate> {
        let mut out = vec![];
        if let Some(g) = self.galaxy() {
            for (org, set) in &g.surveys {
                for s in set {
                    out.push((
                        Some(*org),
                        format!("discovery/{s}"),
                        self.discovery(*s),
                        None,
                    ));
                }
            }
            for (k, x) in &g.exchanges {
                if x.district.is_some()
                    || !x.slots.is_empty()
                    || !x.supplies.is_empty()
                    || !x.lines.is_empty()
                {
                    out.push((
                        None,
                        format!("industry/{k}"),
                        self.public_industry(k, self.now),
                        None,
                    ));
                }
            }
        }
        out
    }
}

// Only undocked ships contribute to a system's sensor picture. Rebuild on
// recovery from committed pilot records. Never scan the whole fleet per action.
#[derive(Default)]
struct Presence {
    pilots: BTreeSet<usize>,
    orgs: BTreeMap<usize, usize>,
    // Encoded array only. Resource changes can reuse it without walking pilots.
    contacts: Option<(&'static str, Vec<u8>)>,
}

#[derive(Default)]
pub(crate) struct Sensors {
    positions: BTreeMap<usize, u32>,
    here: BTreeMap<u32, Presence>,
}
impl Sensors {
    pub fn refresh(
        &mut self,
        w: &World,
        at: u64,
        moved: impl IntoIterator<Item = usize>,
        mut dirty: BTreeSet<u32>,
    ) -> Vec<crate::store::SensorUpdate> {
        let mut updates = Vec::new();
        if w.catalog.frontier.is_none() {
            return updates;
        }
        let mut departed = BTreeSet::new();
        for id in moved {
            let p = &w.pilots[id].record;
            // A local flight changes contacts, never presence or audience.
            if !p.docked && self.positions.get(&id) == Some(&p.system()) {
                let cell = self.here.get_mut(&p.system()).unwrap();
                cell.contacts = None;
                dirty.insert(p.system());
                continue;
            }
            if let Some(old) = self.positions.remove(&id) {
                let cell = self.here.get_mut(&old).unwrap();
                cell.pilots.remove(&id);
                let count = cell.orgs.get_mut(&p.org).unwrap();
                *count -= 1;
                if *count == 0 {
                    cell.orgs.remove(&p.org);
                    departed.insert((old, p.org));
                }
                cell.contacts = None;
                dirty.insert(old);
            }
            if !p.docked {
                let s = p.system();
                self.positions.insert(id, s);
                let cell = self.here.entry(s).or_default();
                cell.pilots.insert(id);
                *cell.orgs.entry(p.org).or_default() += 1;
                departed.remove(&(s, p.org));
                cell.contacts = None;
                dirty.insert(s);
            }
        }
        for s in dirty {
            let Some(cell) = self.here.get_mut(&s) else {
                continue;
            };
            if cell.pilots.is_empty() {
                self.here.remove(&s);
                continue;
            }
            // Physical tracks belong to visible contacts. Keep commands, locks,
            // cargo and fitting details private to each pilot's Org.
            let tracks: BTreeMap<_, _> = cell
                .pilots
                .iter()
                .filter_map(|&id| {
                    let p = &w.pilots[id].record;
                    let profile = p.profile.as_ref()?;
                    (profile.flight.is_some() || profile.damage > 0)
                        .then(|| (id, (p.body(id, at), profile.damage)))
                })
                .collect();
            let contacts = cell.contacts.get_or_insert_with(|| {
                // Fleets often travel together. Encode consecutive equal hulls
                // at one place once, keeping every ID and the public row order.
                let mut runs: Vec<(usize, usize, Place, &str)> = Vec::new();
                for &id in &cell.pilots {
                    let p = &w.pilots[id].record;
                    if let Some((_, last, place, ship)) = runs.last_mut()
                        && *last + 1 == id
                        && *place == p.place
                        && *ship == p.ship
                    {
                        *last = id;
                    } else {
                        runs.push((id, id, p.place, &p.ship));
                    }
                }
                let mut out = Vec::new();
                if runs.len() * 2 <= cell.pilots.len() {
                    crate::wire::write(&mut out, &json!(runs));
                    ("contactRuns", out)
                } else {
                    let rows = cell
                        .pilots
                        .iter()
                        .map(|&id| {
                            let p = &w.pilots[id].record;
                            (id, p.place, &p.ship)
                        })
                        .collect::<Vec<_>>();
                    crate::wire::write(&mut out, &json!(rows));
                    ("contacts", out)
                }
            });
            // Survey access is the sole private dimension of observation().
            // Never retain audience-specific data between commits.
            let mut views: [Option<axum::body::Bytes>; 2] = [None, None];
            for &org in cell.orgs.keys() {
                let surveyed = w.surveyed(org, s);
                let body = views[usize::from(surveyed)].get_or_insert_with(|| {
                    let v = w.sensor_view(s, surveyed, at);
                    let mut record = crate::wire::Record::new();
                    for (k, v) in v.as_object().unwrap() {
                        record.field(k, v);
                    }
                    record.encoded(contacts.0, &contacts.1);
                    if !tracks.is_empty() {
                        record.field("tracks", &json!(tracks));
                    }
                    record.field("count", &json!(cell.pilots.len()));
                    axum::body::Bytes::from(record.finish()).slice(1..)
                });
                updates.push((org, s, body.clone()));
            }
        }
        for (s, org) in departed {
            let mut body = Vec::new();
            crate::wire::write(&mut body, &json!({"lost":true}));
            updates.push((org, s, body.into()));
        }
        updates
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sensor_groups_share_only_matching_surveys_and_reuse_contacts() {
        let mut w = World::new(vec![Pilot::new(0); 4]);
        for (id, p) in w.pilots.iter_mut().enumerate() {
            p.record.docked = false;
            p.record.org = id;
        }
        w.industry
            .frontier
            .as_mut()
            .unwrap()
            .surveys
            .entry(2)
            .or_default()
            .insert(0);
        let mut sensors = Sensors::default();
        let first = sensors.refresh(&w, w.now, 0..4, BTreeSet::new());
        let unpack = |v: &axum::body::Bytes| {
            crate::wire::decode(&[&[crate::wire::PACKET], v.as_ref()].concat()).unwrap()
        };
        assert_eq!(first.len(), 4);
        assert_eq!(first[0].2.as_ptr(), first[3].2.as_ptr());
        assert!(unpack(&first[0].2).get("discovery").is_none());
        assert!(unpack(&first[2].2).get("discovery").is_some());
        let before = sensors.here[&0].contacts.as_ref().unwrap().1.as_ptr();
        *w.field.get_mut("ore").unwrap() -= 1;
        let next = sensors.refresh(&w, w.now, [], BTreeSet::from([0]));
        assert_eq!(
            before,
            sensors.here[&0].contacts.as_ref().unwrap().1.as_ptr()
        );
        assert_ne!(
            unpack(&first[0].2)["remaining"],
            unpack(&next[0].2)["remaining"]
        );
        assert!(sensors.refresh(&w, w.now, [], BTreeSet::new()).is_empty());
        w.pilots[0].record.docked = true;
        w.pilots[1].record.place = Place::Field;
        let next = sensors.refresh(&w, w.now, [0, 1], BTreeSet::new());
        assert_eq!(
            unpack(&next.iter().find(|u| u.0 == 0).unwrap().2),
            json!({"lost":true})
        );
        let view = unpack(&next[0].2);
        assert_eq!(view["count"], 3);
        assert_eq!(view["contacts"][0][1], "Field");
        for p in &mut w.pilots {
            p.record.docked = true;
        }
        assert_eq!(sensors.refresh(&w, w.now, 1..4, BTreeSet::new()).len(), 3);
        assert!(sensors.here.is_empty());
    }

    #[test]
    fn crowded_system_includes_late_arrivals_and_tracks_until_they_dock() {
        let mut w = World::new(vec![Pilot::new(0); 101]);
        for p in &mut w.pilots {
            p.record.docked = false;
        }
        let visitor = &mut w.pilots[100].record;
        visitor.org = 1;
        visitor.place = Place::Field;
        visitor.profile_mut().damage = 7;
        let mut sensors = Sensors::default();
        sensors.refresh(&w, w.now, 0..100, BTreeSet::new());
        let read = |rows: &[crate::store::SensorUpdate]| {
            let body = &rows.iter().find(|u| u.0 == 0).unwrap().2;
            crate::wire::decode(&[&[crate::wire::PACKET], body.as_ref()].concat()).unwrap()
        };
        let view = read(&sensors.refresh(&w, w.now, [100], BTreeSet::new()));
        assert_eq!(view["count"], 101);
        assert_eq!(view["contactRuns"][0][1], 99);
        assert_eq!(view["contactRuns"][1][0], 100);
        assert_eq!(view["contactRuns"][1][2], "Field");
        assert_eq!(view["tracks"]["100"][1], 7);
        w.pilots[100].record.docked = true;
        let view = read(&sensors.refresh(&w, w.now, [100], BTreeSet::new()));
        assert_eq!(view["contactRuns"].as_array().unwrap().len(), 1);
        assert_eq!(view["count"], 100);
        assert!(view["tracks"].get("100").is_none());
    }

    #[test]
    #[ignore = "release sensor benchmark"]
    fn sensor_fanout() {
        use std::{hint::black_box, time::Instant};
        let mut w = World::new(vec![Pilot::new(0); 10_000]);
        for (id, p) in w.pilots.iter_mut().enumerate() {
            p.record.docked = false;
            p.record.org = id / 100;
        }
        for count in [0, 1, 5, 10, 100] {
            let mut sensors = Sensors::default();
            sensors.refresh(&w, w.now, 0..count * 100, BTreeSet::new());
            let start = Instant::now();
            for tick in 0..1000 {
                w.now = tick;
                let rows = sensors.refresh(&w, w.now, [], BTreeSet::from([0]));
                assert_eq!(rows.len(), count);
                black_box(rows);
            }
            let bytes = sensors
                .here
                .get(&0)
                .map_or(0, |p| p.contacts.as_ref().unwrap().1.capacity());
            println!(
                "orgs={count} refreshes=1000 contact_capacity={bytes} elapsed_us={}",
                start.elapsed().as_micros()
            );
        }
    }

    #[test]
    fn invalid_orbits_and_unsurveyed_passages_are_atomic() {
        let mut w = World::new(vec![Pilot::new(0)]);
        let rules = w.catalog.frontier.as_ref().unwrap();
        let s = (rules.core..rules.systems)
            .find(|&s| rules.wormhole(s).is_some())
            .unwrap();
        let other = rules.wormhole(s).unwrap();
        assert_eq!(rules.wormhole(other), Some(s));
        w.pilots[0].record.profile_mut().system = s;
        w.pilots[0].record.docked = false;
        let before = w.pilots[0].record.fuel;
        assert!(w.apply(0, &Action::Fly(Place::Orbit(65535))).is_err());
        assert!(w.frontier_action(0, &Command::Traverse).is_err());
        assert!(w.frontier_action(0, &Command::Survey).is_err());
        assert_eq!(w.pilots[0].record.fuel, before);
        w.apply(0, &Action::Fly(Place::Orbit(0))).unwrap();
        assert!(w.apply(0, &Action::Dock).is_err());
        assert!(w.apply(0, &Action::Mine).is_err());
        w.pilots[0].record.profile_mut().fitted = Some("scanner".into());
        w.frontier_action(0, &Command::Survey).unwrap();
        assert!(w.frontier_action(0, &Command::Traverse).is_err());
        w.apply(0, &Action::Fly(Place::Port)).unwrap();
        w.frontier_action(0, &Command::Traverse).unwrap();
        assert_eq!(w.pilots[0].record.system(), other);
        assert!(!w.surveyed(0, other));
    }

    #[test]
    fn a_scout_opens_a_passage_for_its_org_only() {
        let mut outsider = Pilot::new(0);
        outsider.record.org = 1;
        let mut w = World::new(vec![Pilot::new(0), Pilot::new(0), outsider]);
        let rules = w.catalog.frontier.as_ref().unwrap();
        let source = (rules.core..rules.systems)
            .find(|&s| rules.wormhole(s).is_some())
            .unwrap();
        let destination = rules.wormhole(source).unwrap();
        for pilot in &mut w.pilots {
            pilot.record.profile_mut().system = source;
            pilot.record.docked = false;
        }
        w.pilots[0].record.profile_mut().fitted = Some("scanner".into());
        w.frontier_action(0, &Command::Survey).unwrap();
        w.frontier_action(0, &Command::Traverse).unwrap();
        assert!(!w.pilots[1].record.scanner());
        w.frontier_action(1, &Command::Traverse).unwrap();
        assert_eq!(w.pilots[1].record.system(), destination);
        assert!(w.frontier_action(2, &Command::Traverse).is_err());
    }

    #[test]
    fn storage_does_not_grant_station_services() {
        use Command::*;
        let mut w = World::new(vec![Pilot::new(0)]);
        let p = &mut w.pilots[0].record;
        p.docked = false;
        p.credits = 10000;
        p.cargo.insert("ore".into(), 10);
        for place in [Place::Outpost, Place::FuelDepot, Place::Shipyard] {
            w.apply(0, &Action::Fly(place)).unwrap();
            w.apply(0, &Action::Dock).unwrap();
            let before = w.frontier_state();
            assert!(w.trade(0, &Action::Sell).is_err());
            for command in [
                Collect,
                Recruit("kestrel".into()),
                Unload {
                    item: "ore".into(),
                    units: 10,
                },
                Build("refine".into()),
            ] {
                assert!(w.frontier_action(0, &command).is_err());
            }
            if place != Place::FuelDepot {
                assert!(w.refuel(0).is_err());
            }
            if place != Place::Shipyard {
                assert!(w.frontier_action(0, &Repair).is_err());
            }
            assert_eq!(w.frontier_state(), before);
            assert_eq!(w.pilots[0].record.cargo["ore"], 10);
            assert_eq!(w.pilots[0].record.credits, 10000);
            w.apply(0, &Action::Undock).unwrap();
        }
    }

    #[test]
    fn a_wild_gate_accepts_one_station_and_a_barren_system_has_no_reserves() {
        let mut w = World::new(vec![Pilot::new(0); 2]);
        let r = w.catalog.frontier.as_ref().unwrap();
        let s = (r.core..r.systems).find(|&s| !r.has_belt(s)).unwrap();
        assert_eq!(w.star(s).unwrap()["markets"], json!({}));
        assert_eq!(w.discovery(s)["deposits"], json!([]));
        for pilot in &mut w.pilots {
            pilot.record.docked = false;
            pilot.record.profile_mut().system = s;
            pilot.record.ship = "burrower".into();
            pilot.record.profile_mut().freight.insert("plate".into(), 8);
        }
        for place in [
            Place::Field,
            Place::Outpost,
            Place::FuelDepot,
            Place::Shipyard,
        ] {
            assert!(w.apply(0, &Action::Fly(place)).is_err());
        }
        assert!(w.apply(0, &Action::Dock).is_err());
        assert!(w.frontier_action(0, &Command::EstablishStation).is_err());
        assert_eq!(w.pilots[0].record.profile_mut().freight["plate"], 8);
        for pilot in &mut w.pilots {
            pilot
                .record
                .profile_mut()
                .freight
                .insert("circuit".into(), 4);
        }
        let shipment = w.pilots[0].record.profile_mut().freight.clone();
        assert!(w.frontier_action(0, &Command::EstablishStation).is_err());
        assert_eq!(w.pilots[0].record.profile_mut().freight, shipment);
        for pilot in &mut w.pilots {
            pilot.record.credits = 2000;
        }
        w.frontier_action(0, &Command::EstablishStation).unwrap();
        assert!(w.pilots[0].record.profile_mut().freight.is_empty());
        assert_eq!(w.pilots[0].credits(), 0);
        assert!(w.frontier_action(1, &Command::EstablishStation).is_err());
        assert_eq!(w.pilots[1].record.profile_mut().freight, shipment);
        assert_eq!(w.pilots[1].credits(), 2000);
        assert_eq!(w.star(s).unwrap()["markets"], json!({"Port":[]}));
        w.apply(1, &Action::Dock).unwrap();
        w.frontier_action(1, &Command::Collect).unwrap();
        w.validate_frontier().unwrap();
    }

    #[test]
    fn invalid_layouts_are_rejected() {
        let mut g = Geography::default();
        g.layouts[0][0] = vec![json!("moon"), json!("Bad"), json!(0)];
        assert!(g.validate(2500).is_err());
        let mut g = Geography::default();
        g.named.insert(2, "New Sol".into());
        assert!(g.validate(2500).is_err());
    }

    #[test]
    fn chart_names_are_distinct_and_readable() {
        let g = Geography::default();
        g.validate(100_000).unwrap();
        let mut names = BTreeSet::new();
        for s in 0..100_000 {
            let name = g.system_name(s);
            assert!(!name.contains(|c: char| c.is_ascii_digit()));
            if s < 2500 {
                assert!(name.len() <= 18, "{name}");
            }
            assert!(names.insert(name.to_ascii_lowercase()), "{name}");
        }
    }
}
