//! Single writer. Readers only observe committed state through the server lock.
use crate::wire;
mod burst;
mod checkpoint;
mod controls;
mod extraction;
mod history;
mod pilot_blocks;
mod receipts;
pub use receipts::request_id;
#[cfg(test)]
pub(crate) fn test_key(label: impl std::fmt::Display) -> String {
    static TIME: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    format!("{:012x}:{label}", TIME.get_or_init(receipts::wall_ms))
}
mod schema;
mod workers;
pub use controls::{Change, Edit};
// Admissions and catch-up run synchronously on the same writer thread.
// Only diagnostic builds time SQLite commits, including automatic checkpoints.
#[cfg(feature = "admission-timing")]
thread_local! {
    static COMMITS: std::cell::Cell<(u64, std::time::Duration)> = const {
        std::cell::Cell::new((0, std::time::Duration::ZERO))
    };
}

#[cfg(feature = "admission-timing")]
pub fn take_commit_timing() -> (u64, std::time::Duration) {
    COMMITS.take()
}

fn commit(tx: rusqlite::Transaction<'_>) -> rusqlite::Result<()> {
    #[cfg(feature = "admission-timing")]
    let start = std::time::Instant::now();
    tx.commit()?;
    #[cfg(feature = "admission-timing")]
    {
        let (count, elapsed) = COMMITS.get();
        COMMITS.set((count + 1, elapsed + start.elapsed()));
    }
    Ok(())
}

pub const COMMIT_LIMIT: usize = 10_000;
const SETTLEMENT_LIMIT: usize = 1024;

// A timer is only a wake hint. Avoid cutting a group of identical pilot
// deadlines across commits when an earlier group can settle on its own.
// Other jobs and new arrivals can still change the actual transaction size.
fn grouped_wake(first: u64, pilots: impl Iterator<Item = u64>) -> u64 {
    let end = first.saturating_add(47);
    let mut last = first;
    let mut previous = first;
    for (i, at) in pilots.take(SETTLEMENT_LIMIT + 1).enumerate() {
        if at > end {
            break;
        }
        if i == SETTLEMENT_LIMIT {
            return if at == last { previous } else { last };
        }
        if at > last {
            previous = last;
            last = at;
        }
    }
    last
}

// Small, transaction-local cache for fleets interleaving orders from several
// systems. Collisions evict a candidate. Full record equality decides reuse.
const RECORD_SLOTS: usize = 16;
fn record_slot(pilot: &Pilot) -> usize {
    pilot.record.system() as usize % RECORD_SLOTS
}
use crate::{Action, Pilot, World, catalog::Catalog};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(schemars::JsonSchema, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub pilot: usize,
    pub request_id: String,
    pub actions: Vec<Action>,
}

#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Submission<T = Value> {
    Accepted(T),
    Conflict,
    Invalid(&'static str),
}

pub type EncodedSubmission = Submission<Vec<u8>>;
type OrderWrite<'a> =
    dyn FnMut(&Connection, &mut World, &mut i64) -> Result<Vec<EncodedSubmission>> + 'a;

// Receipt plans are immutable and outlive queue and event pruning.
// Use exact action equality, including any spelling preserved on replay.
#[derive(Default)]
struct RecentPlans(std::collections::VecDeque<(Vec<Action>, i64, Vec<u8>)>);

impl RecentPlans {
    // Only keep large plans for adjacent submissions in the same group.
    fn drop_large_front(&mut self) {
        if self
            .0
            .front()
            .is_some_and(|(_, _, bytes)| bytes.len() > 4096)
        {
            self.0.pop_front();
        }
    }
}

struct Admission<'a, 'b> {
    plans: &'b mut RecentPlans,
    plan: rusqlite::CachedStatement<'a>,
    check_prior: bool,
    prior: rusqlite::CachedStatement<'a>,
    append: rusqlite::CachedStatement<'a>,
    db: &'a Connection,
    history: history::History,
    receipt: rusqlite::CachedStatement<'a>,
}

/// Take a consistent online copy, including committed WAL pages. Only publish
/// the destination after it passes SQLite integrity and world recovery checks.
pub fn backup(source: &Path, destination: &Path) -> Result<i64> {
    ensure!(!destination.exists(), "backup destination already exists");
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    let db = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute(
        "VACUUM INTO ?1",
        [tmp.path()
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("backup path must be UTF-8"))?],
    )?;
    drop(db);
    let copy = Connection::open_with_flags(tmp.path(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String = copy.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(check == "ok", "backup integrity check failed: {check}");
    ensure!(
        !copy.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "backup contains broken references"
    );
    ensure!(
        copy.prepare("SELECT 1 FROM clock WHERE id=1")?.exists([])?,
        "missing backup clock"
    );
    drop(copy);
    // The copy may contain a committed burst waiting to be indexed.
    // Verify the checkpoint before publishing just the database file.
    let restored = Store::open(tmp.path())?;
    let cursor = restored.cursor();
    let busy: i64 = restored
        .db
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    ensure!(busy == 0, "backup checkpoint blocked");
    drop(restored);
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(destination)?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(cursor)
}

#[derive(Serialize)]
struct PilotView<'a> {
    #[serde(flatten)]
    record: &'a crate::PilotRecord,
    pending: usize,
    next_action: Option<&'a Action>,
    ore: u32,
    capacity: u64,
    used_volume: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    fuel_capacity: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skill_status: Option<Value>,
}
#[derive(Serialize)]
struct InventoryUpdate {
    key: String,
    value: Value,
}
pub type CommittedResult = (usize, Vec<u8>, Option<(String, Value)>, usize);
pub type ExchangeUpdate = (Option<usize>, String, Value, Option<Value>);
pub type SensorUpdate = (usize, u32, axum::body::Bytes);
type ExchangeListener = Box<dyn FnMut(Vec<ExchangeUpdate>, Vec<SensorUpdate>) + Send>;
type Listener = Box<dyn FnMut(&mut Vec<CommittedResult>) + Send>;

pub struct Store {
    receipt_floor: u64,
    receipt_clock: fn() -> u64,
    plans: RecentPlans,
    checkpoints: Option<checkpoint::Checkpoints>,
    chart: std::sync::OnceLock<(String, axum::body::Bytes)>,
    sensors: crate::frontier::geography::Sensors,
    listener: Option<Listener>,
    exchange_listener: Option<ExchangeListener>,
    station_listener: Option<Box<dyn FnMut(Value) + Send>>,
    db: Connection,
    world: World,
    cursor: i64,
}

impl Store {
    #[cfg(feature = "scheduler-bench")]
    pub(crate) fn swap_index(&mut self, index: &mut crate::scheduler::Deadlines) {
        std::mem::swap(&mut self.world.due, index);
    }
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_world(path, false)
    }
    pub fn open_world(path: impl AsRef<Path>, bundled: bool) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.pragma_update(None, "page_size", schema::PAGE_SIZE)?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA cache_size=-16384;",
        )?;
        db.pragma_update(
            None,
            "wal_autocheckpoint",
            16 * 1024 * 1024 / schema::PAGE_SIZE,
        )?;
        schema::initialize(&mut db, &[], bundled, None)?;
        let (world, cursor) = schema::load(&db)?;
        let mut store = Self {
            receipt_floor: u64::try_from(db.query_row(
                "SELECT receipt_floor FROM clock WHERE id=1",
                [],
                |r| r.get::<_, i64>(0),
            )?)?,
            receipt_clock: receipts::wall_ms,
            plans: RecentPlans::default(),
            checkpoints: None,
            chart: Default::default(),
            sensors: Default::default(),
            db,
            world,
            cursor,
            listener: None,
            exchange_listener: None,
            station_listener: None,
        };
        store.recover_burst()?;
        Ok(store)
    }
    pub fn create_shared(path: &Path, accounts: &[(String, [u8; 32])]) -> Result<()> {
        ensure!(
            (1..=100).contains(&accounts.len()),
            "provide 1 to 100 account names"
        );
        let mut db = Connection::open(path)?;
        schema::initialize(&mut db, accounts, false, None)
    }
    pub fn create_steam(path: &Path, appid: u32, slots: usize) -> Result<()> {
        ensure!(
            appid != 0 && (1..=100).contains(&slots),
            "expected a positive AppID and 1–100 player slots"
        );
        schema::initialize(
            &mut Connection::open(path)?,
            &[],
            false,
            Some((appid, slots)),
        )
    }

    pub fn steam_app_id(&self) -> Result<Option<u32>> {
        if self
            .db
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?
            != schema::STEAM
        {
            return Ok(None);
        }
        let appid: u32 = self
            .db
            .query_row("SELECT id FROM steam_app", [], |r| r.get(0))?;
        ensure!(appid > 0);
        Ok(Some(appid))
    }

    // Only call after verifying both the service ticket and the license.
    pub fn bind_steam_player(&mut self, appid: u32, steamid: u64) -> Result<usize> {
        ensure!(
            steamid != 0 && self.steam_app_id()? == Some(appid),
            "wrong Steam world"
        );
        let id = steamid.to_string();
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing = tx
            .query_row(
                "SELECT org FROM steam_players WHERE steamid=?",
                [&id],
                |r| r.get::<_, u32>(0),
            )
            .optional()?;
        let org = match existing {
            Some(org) => org,
            None => tx.query_row(
                "UPDATE steam_players SET steamid=?
                 WHERE org=(SELECT min(org) FROM steam_players WHERE steamid IS NULL)
                 RETURNING org",
                [&id],
                |r| r.get(0),
            )?,
        } as usize;
        ensure!(
            org < 100
                && self
                    .world
                    .pilots
                    .get(org)
                    .is_some_and(|p| p.record.org == org)
        );
        tx.commit()?;
        Ok(org)
    }

    pub fn rotate_key(path: &Path, name: &str, digest: [u8; 32]) -> Result<()> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        ensure!(
            db.execute(
                "UPDATE accounts SET digest=? WHERE name=?",
                params![digest, name]
            )? == 1,
            "unknown account"
        );
        Ok(())
    }
    pub fn account_keys(&self) -> Result<Option<Vec<[u8; 32]>>> {
        ensure!(
            self.steam_app_id()?.is_none(),
            "Steam world requires Steam authentication"
        );
        if self
            .db
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?
            != schema::SHARED
        {
            return Ok(None);
        }
        let mut stmt = self
            .db
            .prepare("SELECT org,digest FROM accounts ORDER BY org")?;
        let mut rows = stmt.query([])?;
        let mut keys = Vec::new();
        while let Some(row) = rows.next()? {
            ensure!(
                row.get::<_, i64>(0)? == keys.len() as i64,
                "missing Org account"
            );
            keys.push(row.get(1)?);
        }
        ensure!(
            (1..=100).contains(&keys.len())
                && self.world.pilots.iter().all(|p| p.record.org < keys.len()),
            "invalid Org ownership"
        );
        Ok(Some(keys))
    }
    pub fn now(&self) -> u64 {
        self.world.now
    }
    pub fn due(&self) -> Option<u64> {
        Self::next_due(&self.world)
    }
    /// Real-time shared worlds may wait up to 47 ms for nearby pilot
    /// deadlines. The simulation always processes the original due times.
    pub fn next_wake(&self) -> Option<u64> {
        let first = self.due()?;
        #[cfg(not(feature = "scheduler-bench"))]
        let tree = &self.world.due;
        #[cfg(feature = "scheduler-bench")]
        let Some(tree) = self.world.due.ordered_tree() else {
            // Benchmark heaps have no ordered iterator.
            return Some(first.checked_next_multiple_of(50).unwrap_or(first));
        };
        Some(grouped_wake(first, tree.iter().rev().map(|key| key.0.0)))
    }
    fn next_due(w: &World) -> Option<u64> {
        w.next_due_ms()
            .into_iter()
            .chain(w.facility_due())
            .chain(w.frontier_due())
            .min()
    }
    pub fn cursor(&self) -> i64 {
        self.cursor
    }
    // The immutable asset is built once from the world's pinned rules.
    pub fn chart(&self, known: &str) -> Option<axum::body::Bytes> {
        let (key, block) = self.encoded_chart();
        (known != key).then(|| block.clone())
    }
    pub fn chart_version(&self) -> &str {
        &self.encoded_chart().0
    }
    fn encoded_chart(&self) -> &(String, axum::body::Bytes) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        self.chart.get_or_init(|| {
            let data = self.world.chart_data();
            let mut h = DefaultHasher::new();
            let mut bytes = vec![wire::PACKET];
            wire::object(&mut bytes, 2);
            wire::key(&mut bytes, "chart");
            wire::write(&mut bytes, &data);
            bytes.hash(&mut h);
            let key = format!("v1-{:016x}", h.finish());
            wire::key(&mut bytes, "version");
            wire::write(&mut bytes, &Value::from(key.as_str()));
            let mut packed = vec![4];
            packed.extend(lz4_flex::compress_prepend_size(&bytes));
            (key, packed.into())
        })
    }
    pub fn star(&self, id: u32) -> Value {
        self.world.star(id).unwrap_or(Value::Null)
    }
    pub fn catalog(&self) -> Value {
        let mut catalog = json!(self.world.catalog);
        for (id, ship) in &self.world.catalog.ships {
            let travel = ship.travel();
            catalog["ships"][id]["flight_ms"] = json!(travel.flight_ms);
            catalog["ships"][id]["jump_fuel"] = json!(travel.jump_fuel);
            catalog["ships"][id]["fuel_cost"] = json!(travel.fuel_cost);
        }
        catalog
    }
    pub fn refueling(&self) -> Value {
        let tanks: BTreeMap<_, _> = self
            .world
            .catalog
            .ships
            .iter()
            .map(|(id, ship)| (id, ship.fuel_capacity))
            .collect();
        json!({"price":self.world.catalog.fuel_price,"tanks":tanks})
    }
    pub fn travel(&self) -> BTreeMap<&str, crate::catalog::Travel> {
        self.world
            .catalog
            .ships
            .iter()
            .map(|(id, s)| (id.as_str(), s.travel()))
            .collect()
    }
    fn pilot_state(world: &World, id: usize) -> PilotView<'_> {
        Self::view(&world.pilots[id], &world.catalog, world.now)
    }
    fn view<'a>(pilot: &'a Pilot, catalog: &Catalog, now: u64) -> PilotView<'a> {
        PilotView {
            record: &pilot.record,
            pending: pilot.pending(),
            next_action: pilot.queue.front(),
            ore: pilot.ore(),
            capacity: catalog.ships[&pilot.record.ship].cargo_volume.into(),
            used_volume: pilot.volume(catalog),
            fuel_capacity: (pilot.record.fitting() == "tanker").then(|| {
                pilot
                    .record
                    .tank_capacity(&catalog.ships[&pilot.record.ship])
            }),
            skill_status: pilot.record.skill_status(now),
        }
    }
    pub fn on_exchanges(
        &mut self,
        mut publish: impl FnMut(Vec<ExchangeUpdate>, Vec<SensorUpdate>) + Send + 'static,
    ) {
        if let Some(g) = self.world.galaxy() {
            let mut initial = crate::frontier::FeedChanges::default();
            initial.restore(g);
            let mut updates = initial.updates(&self.world);
            updates.extend(self.world.initial_updates());
            let intel = self.sensors.refresh(
                &self.world,
                self.world.now,
                0..self.world.pilots.len(),
                Default::default(),
            );
            publish(updates, intel);
        }
        self.exchange_listener = Some(Box::new(publish));
    }
    pub fn restore_fleet(&self, mut put: impl FnMut(usize, String, Value)) -> Result<()> {
        for (id, pilot) in self.world.pilots.iter().enumerate() {
            let org = pilot.record.org;
            ensure!(org < 100, "pilot {id} outside supported Org range");
            put(
                org,
                format!("pilot/{id}"),
                json!({"state":Self::pilot_state(&self.world,id)}),
            );
        }
        for (location, stock) in &self.world.storage {
            let org = self
                .world
                .storage_org(location)
                .ok_or_else(|| anyhow::anyhow!("invalid storage owner"))?;
            ensure!(org < 100, "unrecognized Org");
            put(
                org,
                format!("storage/{location}"),
                serde_json::to_value(stock)?,
            );
        }
        Ok(())
    }
    pub fn facility_definitions(&self) -> Value {
        json!(
            self.world
                .catalog
                .stations
                .facilities
                .iter()
                .map(|f| (&f.id, f))
                .collect::<BTreeMap<_, _>>()
        )
    }
    pub fn stations(&self) -> Value {
        self.world.stations()
    }
    pub fn on_stations(&mut self, publish: impl FnMut(Value) + Send + 'static) {
        self.station_listener = Some(Box::new(publish));
    }
    pub fn state(&self) -> Value {
        let pilots: Vec<_> = (0..self.world.pilots.len())
            .map(|id| {
                let mut data = json!(Self::pilot_state(&self.world, id));
                data["queue"] = json!(self.world.pilots[id].queue);
                data
            })
            .collect();
        let observed = self
            .world
            .pilots
            .iter()
            .filter(|p| !p.record.docked)
            .map(|p| (p.record.system(), p.record.org))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|(s, org)| self.world.observation(s, org))
            .collect::<Vec<_>>();
        json!({"discoveries":self.world.discoveries(),"observations":observed,"frontier":self.world.frontier_state(),"rules":self.world.catalog.frontier,"facility_definitions":self.facility_definitions(),"stations":self.stations(),"refueling":self.refueling(),"travel":self.travel(),"storage":self.world.storage,"cursor":self.cursor,"at_ms":self.now(),"next_due_ms":self.due(),"pilots":pilots,"delivered":self.world.delivered(),"ore_balance":self.world.ore_balance(),"field_ore":self.world.field["ore"],"field":self.world.field,"depot":self.world.depot})
    }
    pub fn can_resume(&self, after: i64) -> bool {
        (0.max(self.cursor - schema::HISTORY)..=self.cursor).contains(&after)
    }

    // The server holds exclusive access through commit. On any failed write,
    // reload the authoritative rows before the next reader can see memory.
    fn persist<T>(
        &mut self,
        write: impl FnOnce(&Connection, &mut World, &mut i64) -> Result<T>,
    ) -> Result<T> {
        let mut cursor = self.cursor;
        let result = (|| {
            let tx = self.db.transaction()?;
            let value = write(&tx, &mut self.world, &mut cursor)?;
            if cursor == self.cursor {
                return Ok(value);
            }
            let changed = tx.prepare_cached(
                "UPDATE clock SET now_ms=?,sequence=?,cursor=? WHERE id=1 AND cursor=? AND NOT EXISTS(SELECT 1 FROM admission_log)",
            )?.execute(
                params![
                    i64::try_from(self.world.now)?,
                    i64::try_from(self.world.sequence)?,
                    cursor,
                    self.cursor
                ],
            )?;
            ensure!(changed == 1, "stale world cursor");
            if cursor > schema::HISTORY {
                tx.prepare_cached("DELETE FROM events WHERE id<=?")?
                    .execute([cursor - schema::HISTORY])?;
            }
            commit(tx)?;
            Ok(value)
        })();
        if result.is_err() {
            (self.world, self.cursor) =
                schema::load(&self.db).expect("cannot restore committed state after write failure");
        } else {
            self.cursor = cursor;
            if let Some(checkpoints) = &mut self.checkpoints {
                checkpoints.committed(cursor);
            }
        }
        result
    }

    // Both scheduler and admission catch-up publish from this commit boundary.
    pub fn on_results(&mut self, listener: impl FnMut(&mut Vec<CommittedResult>) + Send + 'static) {
        self.listener = Some(Box::new(listener));
    }

    pub fn advance(&mut self, now: u64) -> Result<()> {
        self.advance_ordered(now, true)
    }
    fn advance_ordered(&mut self, now: u64, waves: bool) -> Result<()> {
        self.advance_with(now, waves, None, &mut |_| unreachable!())
    }

    // Keep catch-up bounded. Only the final group can share its FULL commit
    // with incoming orders, after all already-due actions have settled.
    fn advance_with(
        &mut self,
        now: u64,
        waves: bool,
        mut orders: Option<&mut OrderWrite<'_>>,
        acknowledge: &mut dyn FnMut(Vec<EncodedSubmission>),
    ) -> Result<()> {
        let streaming = self.listener.is_some();
        let mut committed = Vec::new();
        while self.due().is_some_and(|at| at <= now) {
            let mut settled_at = 0;
            let mut station_dirty = false;
            let mut last_sale = None;
            let mut frontier_dirty = false;
            let mut moved = std::collections::BTreeSet::new();
            let mut changed_sites = std::collections::BTreeSet::new();
            let mut surveys = std::collections::BTreeSet::new();
            let mut factories = std::collections::BTreeSet::new();
            let mut feed_changes = self
                .exchange_listener
                .as_ref()
                .map(|_| crate::frontier::FeedChanges::default());
            let accepted = self.persist(|db, w, cursor| {
                let mut pilots = std::collections::BTreeSet::new();
                let mut items = std::collections::BTreeSet::new();
                let mut bins = std::collections::BTreeSet::new();
                let mut history = history::History::default();
                let mut field = extraction::Cycle::default();
                let mut remaining = SETTLEMENT_LIMIT;
                while remaining > 0 {
                    remaining -= 1;
                    // NPC completions, player jobs, then pilot actions at a shared deadline.
                    if let Some(at) = w.frontier_due()
                        && at <= now
                        && w.next_due_ms().is_none_or(|t| at <= t)
                        && w.facility_due().is_none_or(|t| at < t)
                    {
                        let job = w.complete_job();
                        if let crate::frontier::Job::Produce {station,..}|crate::frontier::Job::Supply{station,..}=&job && w.slot_released(station,at){
                            factories.insert(station.clone());
                        }
                        frontier_dirty = true;
                        if matches!(job,crate::frontier::Job::Renew) {
                            let systems=w.catalog.frontier.as_ref().unwrap().systems;
                            changed_sites.insert(0);
                            changed_sites.extend(w.galaxy().unwrap().changed_sites.iter().map(|s|s%systems));
                            items.extend(w.catalog.items.keys().cloned());
                        }
                        if let crate::frontier::Job::Review{station}=&job {changed_sites.insert(station.split_once('/').unwrap().0.parse().unwrap());}
                        *cursor += 1;
                        let patch = w.frontier_patch();
                        if let Some(feed) = &mut feed_changes {
                            feed.observe(&patch);
                            if let Some(books)=patch["exchanges"].as_object(){
                                for (k,b) in books { if b.get("lines").is_some() || b.get("supplies").is_some(){factories.insert(k.clone());} }
                            }
                            if let crate::frontier::Job::Supply{station,..}=&job { factories.insert(station.clone()); }
                        }
                        let mut event = json!({
                            "type": "frontier_completed", "cursor": *cursor, "at_ms": at,
                            "job": job, "frontier_patch": patch, "field": w.field, "ore_balance": w.ore_balance()
                        });
                        if matches!(job,crate::frontier::Job::Hive(_)) {
                            let sites=std::mem::take(&mut w.industry.frontier.as_mut().unwrap().hives.notify);
                            event["observations"]=json!(sites.iter().map(|&s|w.observation(s,0)).collect::<Vec<_>>());
                            changed_sites.extend(sites);
                        }
                        history.push(db, *cursor, &wire::encode(&event))?;
                        continue;
                    }
                    // A completed job opens space before any sales at the same deadline.
                    if w.facility_first() {
                        if w.facility_due().unwrap() > now {
                            break;
                        }
                        last_sale = None;
                        let index = w.finish_facility();
                        let patch=w.galaxy().is_some_and(|g|g.recovery.dirty).then(||w.frontier_patch());
                        let f = &w.catalog.stations.facilities[index];
                        station_dirty = true;
                        items.extend(f.inputs.keys().chain(f.outputs.keys())
                            .filter(|id| w.catalog.items.contains_key(*id)).cloned());
                        *cursor += 1;
                        let event = json!({
                            "type": if f.id == "repair_yard" { "repair_completed" } else { "facility_completed" },
                            "facility": f.id, "station": f.station, "inputs": f.inputs, "outputs": f.outputs, "frontier_patch":patch,
                            "cursor": *cursor, "at_ms": w.now,
                            "stations": w.stations(), "ore_balance": w.ore_balance(),
                            "delivered": w.delivered(), "depot": w.depot
                        });
                        history.push(db, *cursor, &wire::encode(&event))?;
                        continue;
                    }
                    if w.next_due_ms().is_none_or(|at| at > now) {
                        break;
                    }
                    if waves && remaining + 1 >= workers::MIN_BATCH && workers::ready(w) {
                        let batch = workers::run(w, remaining + 1, *cursor, streaming)?;
                        remaining -= batch.len() - 1;
                        for result in batch {
                            *cursor += 1;
                            pilots.insert(result.id);
                            if feed_changes.is_some() && result.moved {
                                moved.insert(result.id);
                            }
                            history.push(db, *cursor, &result.event)?;
                            if let Some(private) = result.private {
                                committed.push((result.id, private, None, w.pilots[result.id].record.org));
                            }
                            w.schedule(result.id);
                        }
                        continue;
                    }
                    let count = w.pilots.len();
                    let receipt = w.step().expect("due pilot");
                    pilots.insert(receipt.pilot);
                    let mut inventory = None;
                    let mut changed_frontier = false;
                    let victim = receipt.weapon.as_ref().and_then(|shot| match shot.target {
                        crate::frontier::Aim::Pilot(target) if shot.damage > 0 => Some(target),
                        _ => None,
                    });
                    let mut other = victim;
                    if feed_changes.is_some() && receipt.outcome.is_ok() {
                        use crate::frontier::Command;
                        let id = receipt.pilot;
                        let system = w.pilots[id].record.system();
                        if receipt.motion || receipt.weapon.is_some() {
                            // Only destruction removes a contact. The old system
                            // is invalidated by the presence index on departure.
                            if w.pilots[id].record.docked {
                                moved.insert(id);
                            } else {
                                changed_sites.insert(system);
                            }
                            if let Some(target) = victim && w.pilots[target].record.docked {
                                moved.insert(target);
                            }
                        } else if let Some(action) = &receipt.action {
                            match action {
                                Action::Dock | Action::Undock | Action::Fly(_) | Action::Swap(_) => { moved.insert(id); }
                                Action::Frontier(cmd) => match **cmd {
                                    Command::Jump(_) | Command::Traverse => { moved.insert(id); }
                                    Command::Recruit(_) => { moved.insert(count); }
                                    Command::Survey | Command::Salvage | Command::Maneuver(_) => { changed_sites.insert(system); }
                                    _ => {}
                                },
                                Action::Gather | Action::GatherTarget(_) | Action::Cycle(_) | Action::Mine => { changed_sites.insert(system); }
                                _ => {}
                            }
                        }
                    }
                    if receipt.weapon.is_some() {
                        changed_frontier = receipt.outcome.is_ok();
                    } else if receipt.outcome.is_ok() && let Some(action) = &receipt.action {
                        match action {
                            Action::Jettison | Action::Scoop { .. } => {},
                            Action::Frontier(cmd) => {
                                changed_frontier = !matches!(**cmd, crate::frontier::Command::Target(_) | crate::frontier::Command::Maneuver(_));
                                if matches!(**cmd, crate::frontier::Command::Recruit(_)) {
                                    schema::write_pilot(
                                        &mut db.prepare_cached(schema::PILOT_SQL)?,
                                        count, &w.pilots[count],
                                    )?;
                                    other = Some(count);
                                }
                            }
                            Action::Gather | Action::GatherTarget(_) => {
                                changed_frontier = w.catalog.frontier.as_ref().is_some_and(|r|w.pilots[receipt.pilot].record.site(r)!=0);
                                items.extend(receipt.moved.keys().cloned());
                            }
                            Action::Cycle(c) => {
                                items.insert(c.item.to_string());
                            }
                            Action::Trade(id) | Action::Buy{item:id,..} | Action::SellAt{item:id,..} => {
                                items.insert(id.clone());
                            }
                            Action::Mine | Action::Sell => {
                                items.insert("ore".to_owned());
                            }
                            Action::Deposit(m) | Action::Withdraw(m) => {
                                let key = w.storage_key(receipt.pilot, m.storage);
                                let value =
                                    serde_json::to_value(w.storage.get(&key).unwrap_or(&BTreeMap::new()))?;
                                inventory = Some(InventoryUpdate {
                                    key: format!("storage/{key}"),
                                    value,
                                });
                                bins.insert(key);
                            }
                            Action::Transfer(m) => {
                                pilots.insert(m.to);
                                let value =
                                    json!({"state":Self::pilot_state(w,m.to)});
                                inventory = Some(InventoryUpdate {
                                    key: format!("pilot/{}", m.to),
                                    value,
                                });
                            }
                            Action::Refuel=>{changed_frontier=w.catalog.frontier.is_some();}
                            Action::Fly(_)
                            | Action::Dock
                            | Action::Undock
                            | Action::Swap(_) => {}
                        }
                    }
                    if let Some(target) = other {
                        pilots.insert(target);
                        inventory = Some(InventoryUpdate {
                            key: format!("pilot/{target}"),
                            value: json!({"state": Self::pilot_state(w,target)}),
                        });
                    }
                    *cursor += 1;
                    let alerts=w.industry.frontier.as_mut().and_then(|g|(!g.hives.notify.is_empty()).then(||std::mem::take(&mut g.hives.notify)));
                    changed_frontier |= alerts.is_some();
                    let frontier_patch = changed_frontier.then(|| w.frontier_patch());
                    if let (Some(feed), Some(patch)) = (&mut feed_changes, &frontier_patch) {
                        feed.observe(patch);
                        if let Some(books)=patch["exchanges"].as_object(){
                            for (k,b) in books {if b.get("usage").is_some() || b.get("lines").is_some() || (b.get("district").is_some() && b.get("orders").is_none()){factories.insert(k.clone());}}
                        }
                    }
                    let state = Self::pilot_state(w, receipt.pilot);
                    if receipt.outcome.is_ok() && let Some(Action::Frontier(cmd))=&receipt.action && matches!(**cmd,crate::frontier::Command::Build(_) | crate::frontier::Command::BuildAt{..}){
                        factories.insert(format!("{}/{:?}",state.record.system(),state.record.place));
                    }
                    if receipt.outcome.is_ok() && let Some(Action::Frontier(cmd))=&receipt.action && matches!(**cmd,crate::frontier::Command::Survey){
                        surveys.insert((state.record.org,state.record.system()));
                    }
                    let mut stations = None;
                    let mut station_changes = None;
                    if let Some(fill) = &receipt.fill {
                        station_dirty = true;
                        if let Some(old) = last_sale.as_mut() {
                            station_changes = Some(w.update_station(old, fill.station));
                        } else {
                            let current = w.stations();
                            stations = Some(current.clone());
                            last_sale = Some(current);
                        }
                    }
                    frontier_dirty |= changed_frontier;
                    let mut event = wire::Record::with_capacity(1024);
                    event.typed("type", "result")?;
                    event.typed("cursor", cursor)?;
                    event.typed("delivered", &w.delivered())?;
                    event.typed("ore_balance", &w.ore_balance())?;
                    event.typed("field_ore", &w.field["ore"])?;
                    event.typed("field", &w.field)?;
                    event.typed("depot", &w.depot)?;
                    let gathering = waves && alerts.is_none() && state.record.system() == 0
                        && matches!(receipt.action, Some(Action::Gather | Action::GatherTarget(_)));
                    let reuse = gathering && field.begin(w, *cursor, receipt.pilot);
                    if let Some(sites)=alerts {
                        let mut obs=sites.clone();
                        if !state.record.docked {obs.insert(state.record.system());}
                        event.field("observations",&json!(obs.iter().map(|&s|w.observation(s,state.record.org)).collect::<Vec<_>>()));
                        changed_sites.extend(sites);
                    } else if gathering && !state.record.docked && w.catalog.frontier.is_some() {
                        field.observation(w, &receipt, &mut event);
                    } else if let Some(shot) = &receipt.weapon && state.record.docked {
                        event.field("observation", &w.observation(shot.system, state.record.org));
                    } else if !state.record.docked && w.catalog.frontier.is_some() {
                        event.field("observation", &w.observation(state.record.system(), state.record.org));
                    }
                    for (name, v) in [
                        ("frontier_patch", frontier_patch),
                        ("stations", stations),
                        ("station_changes", station_changes),
                    ] {
                        if let Some(value) = v {
                            event.field(name, &value);
                        }
                    }
                    // Only these fields can enter the private projection.
                    let mut projection = streaming.then(|| wire::Record::with_capacity(640));
                    let mut shared = |name, bytes: &[u8]| {
                        if let Some(org) = &mut projection {
                            org.encoded(name, bytes);
                        }
                    };
                    shared("receipt", event.typed("receipt", &receipt)?);
                    if gathering {
                        shared("state", field.state(reuse, &mut event, &state)?);
                    } else {
                        shared("state", event.typed("pilot_state", &state)?);
                    }
                    if let Some(update) = &inventory {
                        let bytes = event.typed("inventory", update)?;
                        // Victim state belongs exclusively to the target feed.
                        if victim.is_none() {
                            shared("inventory", bytes);
                        }
                    }
                    history.push(db, *cursor, &event.finish())?;
                    if let Some(private)=projection {
                        // A hit must not expose another Org's pilot view to the attacker.
                        let org = w.pilots[receipt.pilot].record.org;
                        if let Some(target) = victim && let Some(change) = inventory.take() {
                            committed.push((target, wire::encode(&change.value), None, w.pilots[target].record.org));
                        }
                        committed.push((
                            receipt.pilot,
                            private.finish(),
                            inventory.map(|v| (v.key, v.value)),
                            org,
                        ));
                    }
                }
                history.flush(db, *cursor)?;
                let pilots: Vec<_> = pilots.into_iter().collect();
                pilot_blocks::save(db, w, &pilots)?;
                let mut prune =
                    db.prepare_cached("DELETE FROM queue_batches WHERE pilot=? AND end_pos<=?")?;
                for id in pilots {
                    let p = &w.pilots[id];
                    prune.execute(params![id as i64, i64::try_from(p.record.queue_cursor)?])?;
                }
                for key in bins {
                    schema::write_storage(db, &key, w.storage.get(&key))?;
                }
                if let Some(g) = w.industry.frontier.as_mut() && !g.dirty_containers.is_empty() {
                    if feed_changes.is_some() {
                        changed_sites.extend(g.dirty_containers.iter().map(|entry| entry.0));
                    }
                    schema::checkpoint_containers(db, g)?;
                }
                if station_dirty || frontier_dirty {
                    schema::checkpoint_industry(db, &mut w.industry, false)?;
                }
                for id in items {
                    let changed = db.execute(
                        "UPDATE materials SET field=?,depot=? WHERE item=?",
                        params![w.field[&id], w.depot[&id], id],
                    )?;
                    ensure!(changed == 1, "missing material {id}");
                }
                // Admission only changes queues and the clock. Public views
                // below must still describe the last settlement time.
                settled_at = w.now;
                if let Some(write) = orders.as_mut() && Self::next_due(w).is_none_or(|at| at > now) {
                    return write(db, w, cursor).map(Some);
                }
                Ok(None)
            })?;
            // The socket worker can send the receipt while this writer builds
            // the feed. Never release it from inside the transaction.
            let admitted = accepted.is_some();
            if let Some(replies) = accepted {
                acknowledge(replies);
            }
            if let (Some(feed), Some(publish)) = (feed_changes, &mut self.exchange_listener) {
                let mut updates = feed.updates(&self.world);
                let intel = self
                    .sensors
                    .refresh(&self.world, settled_at, moved, changed_sites);
                for (org, s) in surveys {
                    updates.push((
                        Some(org),
                        format!("discovery/{s}"),
                        self.world.discovery(s),
                        None,
                    ));
                }
                for key in factories {
                    updates.push((
                        None,
                        format!("industry/{key}"),
                        self.world.public_industry(&key, settled_at),
                        None,
                    ));
                }
                publish(updates, intel);
            }
            if station_dirty && let Some(publish) = &mut self.station_listener {
                publish(self.world.stations());
            }
            if let Some(publish) = &mut self.listener {
                publish(&mut committed);
                committed.clear();
            }
            if admitted {
                // Newly submitted work belongs to the next scheduler turn.
                return Ok(());
            }
        }
        if let Some(write) = orders {
            acknowledge(self.persist(write)?);
        }
        Ok(())
    }
    pub fn submit(&mut self, now: u64, b: Batch) -> Result<Submission> {
        Ok(self.submit_group(now, &[b])?.remove(0))
    }

    /// Each valid batch gets its own cursor. A disk failure rejects the group.
    pub fn submit_group(&mut self, now: u64, batches: &[Batch]) -> Result<Vec<Submission>> {
        self.submit_encoded(now, batches)?
            .into_iter()
            .map(|r| {
                Ok(match r {
                    Submission::Accepted(raw) => Submission::Accepted(wire::decode(&raw)?),
                    Submission::Invalid(msg) => Submission::Invalid(msg),
                    Submission::Conflict => Submission::Conflict,
                })
            })
            .collect()
    }

    // Reuse the durable event bytes for network replies.
    pub fn submit_encoded(
        &mut self,
        now: u64,
        batches: &[Batch],
    ) -> Result<Vec<EncodedSubmission>> {
        let mut result = Vec::new();
        self.apply_orders(now, batches, None, &mut |r| result = r)?;
        Ok(result)
    }
    fn apply_orders(
        &mut self,
        now: u64,
        batches: &[Batch],
        expected: Option<&[u8]>,
        acknowledge: &mut dyn FnMut(Vec<EncodedSubmission>),
    ) -> Result<()> {
        ensure!(
            (1..=COMMIT_LIMIT).contains(&batches.len()),
            "invalid commit group size"
        );
        ensure!(now >= self.now(), "clock moved backwards");
        let streaming = self.listener.is_some();
        let mut updates: Vec<CommittedResult> =
            Vec::with_capacity(if streaming { batches.len() } else { 0 });
        // Restore the cache only after commit. A failed write can roll
        // back new IDs and allow a different plan to take the same cursor.
        let mut plans = std::mem::take(&mut self.plans);
        // An already committed burst must finish indexing even after a long outage.
        let window = expected.is_none().then(|| self.window());
        let mut write = |db: &Connection, w: &mut World, cursor: &mut i64| {
            let mut replies = Vec::with_capacity(batches.len());
            let mut statements = Admission {
                plans: &mut plans,
                plan: db.prepare_cached("INSERT INTO receipt_plans(id,actions) VALUES(?,?)")?,
                // A staged burst already excluded repeated pilots. General
                // admissions can retry a key inserted earlier in this group.
                check_prior: (expected.is_none() && !batches.windows(2).all(|p| p[0].pilot < p[1].pilot))
                    || receipts::may_exist(db, batches)?,
                prior: db.prepare_cached(
                    "SELECT r.plan_id,p.actions,r.revision,r.first_id,r.cursor,r.at_ms
                     FROM receipts r LEFT JOIN receipt_plans p ON p.id=r.plan_id
                     WHERE pilot=? AND request_id=?",
                )?,
                append: db.prepare_cached(schema::APPEND_SQL)?,
                db,
                history: history::History::default(),
                receipt: db.prepare_cached("INSERT INTO receipts(pilot,request_id,plan_id,revision,first_id,cursor,at_ms) VALUES(?,?,?,?,?,?,?)")?,
            };
            // Admission changes only the addressed pilot's queue. A cached
            // pilot stays valid until another submission for that pilot, which
            // always selects the same slot and explicitly bypasses reuse.
            let mut records: [(Option<usize>, usize); RECORD_SLOTS] = Default::default();
            let mut dirty = Vec::with_capacity(batches.len());
            for b in batches {
                let before = *cursor;
                replies.push(Self::accept(&mut statements, w, cursor, now, b, window)?);
                if *cursor == before {
                    continue; // Retry or rejection. No new state to persist or publish.
                }
                let pilot = &w.pilots[b.pilot];
                dirty.push(b.pilot);
                if !streaming {
                    continue;
                }
                let (previous, packet_index) = &mut records[record_slot(pilot)];
                let same = previous
                    .filter(|&id| id != b.pilot)
                    .map(|id| &w.pilots[id])
                    .filter(|prior| prior.record == pilot.record);
                // The view also includes the queue head and pending count.
                // Catalog and simulation time are fixed for the group.
                let packet = if same.is_some_and(|p| {
                    p.pending() == pilot.pending() && p.queue.front() == pilot.queue.front()
                }) {
                    updates[*packet_index].1.clone()
                } else {
                    let mut packet = wire::Record::new();
                    packet.typed("state", &Self::pilot_state(w, b.pilot))?;
                    packet.typed("at_ms", &now)?;
                    packet.finish()
                };
                *packet_index = updates.len();
                updates.push((b.pilot, packet, None, pilot.record.org));
                *previous = Some(b.pilot);
            }
            statements.history.flush(db, *cursor)?;
            dirty.sort_unstable();
            dirty.dedup();
            pilot_blocks::save(db, w, &dirty)?;
            if let Some(expected) = expected {
                ensure!(
                    burst::matches(expected, &replies),
                    "admission replay mismatch"
                );
                let base = *cursor - batches.len() as i64;
                let cleared = db.execute("DELETE FROM admission_log WHERE base=?", [base])?;
                ensure!(cleared == 1, "missing admission log");
            }
            Ok(replies)
        };
        self.advance_with(now, true, Some(&mut write), acknowledge)?;
        plans.drop_large_front();
        self.plans = plans;
        if !updates.is_empty()
            && let Some(publish) = &mut self.listener
        {
            publish(&mut updates);
        }
        Ok(())
    }

    fn accept(
        sql: &mut Admission<'_, '_>,
        w: &mut World,
        cursor: &mut i64,
        now: u64,
        b: &Batch,
        window: Option<receipts::Window>,
    ) -> Result<EncodedSubmission> {
        if b.pilot >= w.pilots.len() {
            return Ok(Submission::Invalid("unknown pilot"));
        }
        if let Some(reason) = b.invalid_request() {
            return Ok(Submission::Invalid(reason));
        }
        // Every durable request advances queue_end or edits an existing
        // queue. This high-water mark never drops, even after clearing.
        if let Some(window) = window {
            if let Err(msg) = window.check(&b.request_id) {
                return Ok(Submission::Invalid(msg));
            }
        }
        let key = receipts::key(&b.request_id);
        if sql.check_prior && w.pilots[b.pilot].record.queue_end != 0 {
            let mut rows = sql.prior.query(params![b.pilot as i64, key])?;
            if let Some(row) = rows.next()? {
                if row.get::<_, Option<i64>>(0)?.is_none() {
                    return Ok(Submission::Conflict); // An edit owns this key.
                }
                // A missing or corrupt plan must fail closed, never re-enqueue.
                let bytes: Vec<u8> = row.get(1)?;
                let prior: Vec<Action> = serde_json::from_value(wire::decode(&bytes)?)?;
                let same = prior.len() == b.actions.len()
                    && prior.iter().zip(&b.actions).all(|(a, b)| match (a, b) {
                        (Action::Mine, Action::Cycle(c)) | (Action::Cycle(c), Action::Mine) => {
                            c.item == "ore"
                        }
                        _ => a == b,
                    });
                if !same {
                    return Ok(Submission::Conflict);
                }
                return Ok(Submission::Accepted(b.acceptance(
                    &bytes,
                    u64::try_from(row.get::<_, i64>(2)?)?,
                    u64::try_from(row.get::<_, i64>(3)?)?,
                    row.get(4)?,
                    u64::try_from(row.get::<_, i64>(5)?)?,
                )?));
            }
        }
        let before = w.now;
        w.now = now;
        if let Err(msg) = w.submit(b.pilot, &b.actions) {
            w.now = before;
            return Ok(Submission::Invalid(msg));
        }
        let p = &w.pilots[b.pilot];
        *cursor += 1;
        // Use the first acceptance cursor as the stable plan key. The plan lives
        // as long as its receipts, independently of event and queue pruning.
        if !sql
            .plans
            .0
            .front()
            .is_some_and(|(plan, _, _)| *plan == b.actions)
        {
            sql.plans.drop_large_front();
            let recent = &mut sql.plans.0;
            if let Some(i) = recent.iter().position(|(plan, _, _)| *plan == b.actions) {
                let hit = recent.remove(i).unwrap();
                recent.push_front(hit);
            } else {
                let actions = wire::encode(&json!(b.actions));
                sql.plan.execute(params![*cursor, actions])?;
                recent.truncate(15);
                recent.push_front((b.actions.clone(), *cursor, actions));
            }
        }
        let (_, plan_id, actions) = sql.plans.0.front().unwrap();
        schema::append(
            &mut sql.append,
            b.pilot,
            p.record.queue_end,
            b.actions.len(),
            Some(*plan_id),
            None,
        )?;
        let first_id = p.record.queue_end - b.actions.len() as u64;
        let event = b.acceptance(actions, p.record.revision, first_id, *cursor, now)?;
        // Only fresh orders consume a cursor. Reuse the exact receipt bytes
        // for replay, including when recovering a staged burst.
        sql.history.push(sql.db, *cursor, &event)?;
        sql.receipt.execute(params![
            b.pilot as i64,
            key,
            plan_id,
            i64::try_from(p.record.revision)?,
            i64::try_from(first_id)?,
            *cursor,
            i64::try_from(now)?
        ])?;
        Ok(Submission::Accepted(event))
    }
}

impl Batch {
    fn invalid_request(&self) -> Option<&'static str> {
        if self.request_id.trim().is_empty() || self.request_id.len() > 128 {
            Some("request_id must be 1–128 bytes")
        } else if self.actions.is_empty() || self.actions.len() > 256 {
            Some("send 1–256 actions")
        } else {
            None
        }
    }

    // Both paths use the original action bytes, including the original spelling
    // when a retry uses an equivalent action.
    fn acceptance(
        &self,
        actions: &[u8],
        revision: u64,
        first_id: u64,
        cursor: i64,
        now: u64,
    ) -> Result<Vec<u8>> {
        let mut record = wire::Record::with_capacity(48 + actions.len() + self.request_id.len());
        record.typed("revision", &revision)?;
        record.typed("first_id", &first_id)?;
        record.typed("type", "accepted")?;
        record.typed("cursor", &cursor)?;
        record.typed("at_ms", &now)?;
        record.typed("request_id", &self.request_id)?;
        record.typed("pilot", &self.pilot)?;
        record.encoded("actions", &actions[1..]);
        Ok(record.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TRIP;
    #[test]
    fn timer_respects_the_oldest_deadline_and_capacity() {
        assert_eq!(grouped_wake(3, std::iter::empty()), 3);
        assert_eq!(grouped_wake(3, [4, 50, 51].into_iter()), 50);
        assert_eq!(grouped_wake(u64::MAX - 1, [u64::MAX].into_iter()), u64::MAX);
        let full = std::iter::repeat_n(12, SETTLEMENT_LIMIT);
        assert_eq!(grouped_wake(12, full.clone().chain([13])), 12);
        assert_eq!(
            grouped_wake(12, [12, 13].into_iter().chain(std::iter::repeat(14))),
            13
        );
        assert_eq!(grouped_wake(12, full.chain(std::iter::repeat(12))), 12);
    }
    #[test]
    fn failed_settlement_tail_restarts_after_the_last_full_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("settlement.sqlite");
        let seed = Store::open(&path)?;
        seed.db.execute_batch(&format!(
            "WITH RECURSIVE ids(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM ids WHERE i<{SETTLEMENT_LIMIT})
             INSERT INTO pilots(id,data) SELECT i,data FROM ids,pilots WHERE id=0;"
        ))?;
        drop(seed);
        let mut s = Store::open(&path)?;
        let orders: Vec<_> = (0..=SETTLEMENT_LIMIT)
            .map(|pilot| Batch {
                pilot,
                request_id: test_key("shared"),
                actions: vec![Action::Undock],
            })
            .collect();
        let replies = s.submit_encoded(0, &orders)?;
        assert!(replies.iter().all(|r| matches!(r, Submission::Accepted(_))));
        let at = s.due().unwrap();
        assert_eq!(s.next_wake(), Some(at));
        let committed = s.cursor() + SETTLEMENT_LIMIT as i64;
        s.db.execute_batch(&format!(
            "CREATE TEMP TRIGGER fail_tail BEFORE UPDATE ON clock WHEN NEW.cursor>{committed}
             BEGIN SELECT RAISE(ABORT,'tail'); END;"
        ))?;
        assert!(s.advance(at).is_err());
        assert_eq!(s.cursor(), committed);
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.cursor(), committed);
        assert_eq!(s.due(), Some(at));
        assert!(s.event(committed + 1)?.is_none());
        s.advance(at)?;
        assert_eq!(s.submit_encoded(at, &orders)?, replies);
        assert_eq!(s.cursor(), committed + 1);
        assert!(
            s.world
                .pilots
                .iter()
                .all(|p| p.pending() == 0 && !p.record.docked)
        );
        Ok(())
    }

    #[test]
    fn devourer_meals_are_atomic_and_resume_after_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("brood.sqlite");
        let s = Store::open(&path)?;
        s.db.execute_batch("UPDATE pilots SET data=json_set(data,'$.profile.system',110,'$.docked',json('false')) WHERE id=0")?;
        drop(s);
        let mut s = Store::open(&path)?;
        let initial = s.world.mineral_stock(110, "ore");
        s.submit(
            0,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("wake"),
                actions: vec![Action::Fly(crate::Place::Field)],
            },
        )?;
        s.advance(5000)?;
        assert_eq!(s.world.observation(110, 0)["hive"]["phase"], "germinating");
        let meal = s.due().unwrap();
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.due(), Some(meal));
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE INSERT ON hives BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.advance(meal).is_err());
        assert_eq!(s.world.mineral_stock(110, "ore"), initial);
        assert_eq!(s.due(), Some(meal));
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.advance(meal)?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(meal)?;
        assert_eq!(s.world.mineral_stock(110, "ore"), initial - 10);
        assert_eq!(s.world.observation(110, 0)["hive"]["biomass"], 10);
        assert_eq!(s.due(), Some(meal + 60_000));
        Ok(())
    }

    #[test]
    fn steering_and_held_fire_roll_back_and_resume_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("flight.sqlite");
        let s = Store::open(&path)?;
        s.db.execute_batch(
            "UPDATE pilots SET data=json_set(data,'$.profile.system',100,'$.docked',json('false'))",
        )?;
        drop(s);
        let mut s = Store::open(&path)?;
        let orders = || {
            serde_json::from_value::<Batch>(
                json!({"pilot":0,"request_id":test_key("orbit"),"actions":[
                    {"Frontier":{"Maneuver":{"mode":"Orbit","target":1,"distance":2500}}},
                    {"Frontier":{"Target":1}}
                ]}),
            )
            .unwrap()
        };
        let ack = s.submit(0, orders())?;
        s.advance(1250)?;
        let first = s.state()["pilots"][0].clone();
        assert_eq!(first["profile"]["flight"]["tick"], 2250);
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit(1250, orders())?, ack);
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON pilots BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.advance(2250).is_err());
        assert_eq!(s.state()["pilots"][0], first);
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.advance(2250)?;
        let second = s.state()["pilots"][0].clone();
        assert_eq!(second["queue_cursor"], 2);
        assert_eq!(second["profile"]["flight"]["tick"], 3250);
        assert_ne!(
            second["profile"]["flight"]["body"]["x"],
            first["profile"]["flight"]["body"]["x"]
        );
        drop(s);
        let s = Store::open(path)?;
        assert_eq!(s.state()["pilots"][0], second);
        assert_eq!(s.world.weapons.len(), 1);
        Ok(())
    }

    #[test]
    fn weapon_deadline_survives_restart_and_failed_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("combat.sqlite");
        let s = Store::open(&path)?;
        s.db.execute_batch(
            "UPDATE pilots SET data=json_set(data,'$.profile.system',100,'$.docked',json('false'))",
        )?;
        drop(s);
        let mut s = Store::open(&path)?;
        let batch: Batch = serde_json::from_value(
            json!({"pilot":0,"request_id":test_key("lock"),"actions":[{"Frontier":{"Target":1}}]}),
        )?;
        s.submit(0, batch)?;
        s.advance(250)?;
        assert_eq!(s.state()["pilots"][1]["profile"]["damage"], 25);
        assert_eq!(s.state()["pilots"][0]["pending"], 0);
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(3249)?;
        assert_eq!(s.state()["pilots"][1]["profile"]["damage"], 25);
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON pilots BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.advance(3250).is_err());
        assert_eq!(s.state()["pilots"][1]["profile"]["damage"], 25);
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.advance(3250)?;
        assert_eq!(s.state()["pilots"][1]["profile"]["damage"], 50);
        s.advance(9250)?;
        let state = s.state();
        assert_eq!(state["pilots"][1]["profile"]["clones"], 1);
        assert_eq!(state["pilots"][0]["queue_cursor"], 1);
        assert!(s.world.weapons.is_empty());
        Ok(())
    }

    #[test]
    fn equipment_stacks_across_failed_commit_retry_and_restart() -> Result<()> {
        use crate::frontier::Command::*;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("equipment");
        let s = Store::open(&path)?;
        s.db.execute_batch(r#"UPDATE pilots SET data=json_set(data,'$.credits',2000,'$.profile.skills.industry',99,'$.profile.skills.assembly',99,'$.profile.freight',json('{"plate":1,"circuit":1,"laser":1}')) WHERE id=0;"#)?;
        drop(s);
        let mut s = Store::open(&path)?;
        let f = |c| Action::Frontier(Box::new(c));
        let batch = || Batch {
            pilot: 0,
            request_id: crate::store::test_key("assemble"),
            actions: vec![
                f(Unload {
                    item: "plate".into(),
                    units: 1,
                }),
                f(Unload {
                    item: "circuit".into(),
                    units: 1,
                }),
                f(Build("laser".into())),
            ],
        };
        let ack = s.submit(0, batch())?;
        s.advance(500)?;
        let before = s.state();
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON production_jobs BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        assert!(s.advance(750).is_err());
        assert_eq!(s.state(), before);
        s.db.execute_batch("DROP TRIGGER fail;")?;
        s.advance(750)?;
        let pending = s.state();
        let at = s.due().unwrap();
        assert_eq!(
            pending["frontier"]["jobs"][at.to_string()][0]["Produce"],
            json!({"station":"0/Port","pilot":0,"recipe":"laser"})
        );
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.state(), pending);
        assert_eq!(s.submit(750, batch())?, ack);
        s.advance(at)?;
        let item = String::from("laser");
        assert_eq!(
            s.state()["frontier"]["exchanges"]["0/Port"]["accounts"]["0"]["goods"][&item],
            1
        );
        s.submit(
            at,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("fit"),
                actions: vec![
                    f(Unload {
                        item: item.clone(),
                        units: 1,
                    }),
                    f(Load {
                        item: item.clone(),
                        units: 2,
                    }),
                    f(Unload {
                        item: item.clone(),
                        units: 2,
                    }),
                    f(Fit(item.clone())),
                ],
            },
        )?;
        s.advance(at + 1000)?;
        drop(s);
        let state = Store::open(&path)?.state();
        assert_eq!(state["pilots"][0]["profile"]["fitted"], item);
        assert_eq!(state["pilots"][0]["credits"], 1700);
        assert_eq!(
            state["frontier"]["exchanges"]["0/Port"]["accounts"]["0"]["goods"],
            json!({"laser":1})
        );
        Ok(())
    }

    #[test]
    fn failed_automated_completion_restores_line_stock_and_next_batch() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("line");
        let s = Store::open(&path)?;
        s.db.execute_batch(r#"UPDATE pilots SET data=json_set(data,'$.ship','atlas','$.credits',6000,'$.profile.freight',json('{"plate":10,"circuit":2}'),'$.cargo',json('{"ore":10}')) WHERE id=0;
            UPDATE materials SET field=field-10 WHERE item='ore';"#)?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.submit(
            0,
            serde_json::from_value(json!({
                "pilot":0,"request_id":test_key("line"),"actions":[
                    {"Frontier":{"Unload":{"item":"plate","units":10}}},
                    {"Frontier":{"Unload":{"item":"circuit","units":2}}},
                    {"Frontier":{"Unload":{"item":"ore","units":10}}},
                    {"Frontier":{"OpenLine":{"facility":"refinery"}}},
                    {"Frontier":{"FundLine":1000}},
                    {"Frontier":{"Automate":{"recipe":"refine","target":4,"batches":2}}}
                ]
            }))?,
        )?;
        s.advance(1500)?;
        let before = s.state();
        let line = &before["frontier"]["exchanges"]["0/Port"]["lines"]["0"];
        assert_eq!(line["policy"]["batches"], 1);
        let at = line["ready"].as_u64().unwrap();
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON exchanges BEGIN SELECT RAISE(ABORT,'disk'); END;")?;
        assert!(s.advance(at).is_err());
        assert_eq!(s.state(), before);
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(at + 5000)?;
        let after = s.state();
        let account = &after["frontier"]["exchanges"]["0/Port"]["accounts"]["0"];
        assert_eq!(account["goods"], json!({"plate":4}));
        assert_eq!(account["credits"], 800);
        drop(s);
        assert_eq!(Store::open(&path)?.state(), after);
        Ok(())
    }

    fn trip() -> Batch {
        Batch {
            pilot: 0,
            request_id: crate::store::test_key("a"),
            actions: TRIP.to_vec(),
        }
    }
    #[test]
    fn rounded_wakes_preserve_queued_trip_deadlines() -> Result<()> {
        let run = |cadence: u64| -> Result<Vec<Value>> {
            let mut store = Store::open(":memory:")?;
            // Start off the timer boundary so each wake has time to carry forward.
            store.submit(1, trip())?;
            while let Some(at) = store.world.next_due_ms() {
                store.advance(at.next_multiple_of(cadence))?;
            }
            assert_eq!(store.world.pilots()[0].credits(), 2000);
            (2..=store.cursor())
                .map(|cursor| Ok(wire::decode(&store.event(cursor)?.unwrap())?))
                .collect()
        };
        let exact = run(1)?;
        assert_eq!(exact.len(), 7);
        for cadence in [16, 50, 100] {
            assert_eq!(run(cadence)?, exact);
        }
        Ok(())
    }

    #[test]
    fn civilian_purchase_recovers_once_after_failed_commit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("station");
        let s = Store::open(&path)?;
        s.db.execute_batch(r#"UPDATE pilots SET data=json_set(data,'$.profile.freight',json('{"parts":9}')) WHERE id=0;
            UPDATE exchanges SET data=json_set(data,'$.supplies.parts',0,'$.supplies.plate',4) WHERE station='0/Port';"#)?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.submit(
            0,
            serde_json::from_value(json!({
                "pilot":0,"request_id":test_key("parts"),"actions":[
                    {"Frontier":{"Unload":{"item":"parts","units":9}}},
                    {"Frontier":{"Limit":{"item":"parts","units":9,"buy":false,"price":80}}}
                ]
            }))?,
        )?;
        s.advance(5000)?;
        let before = s.state();
        let at = before["frontier"]["exchanges"]["0/Port"]["district"]["review"]
            .as_u64()
            .unwrap();
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON exchanges BEGIN SELECT RAISE(ABORT,'disk'); END;")?;
        assert!(s.advance(at).is_err());
        assert_eq!(s.state(), before);
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(at)?;
        let first = s.state();
        let x = &first["frontier"]["exchanges"]["0/Port"];
        assert_eq!(x["accounts"]["0"]["credits"], 480);
        assert_eq!(x["district"]["savings"], 60);
        assert_eq!(x["district"]["spent"], 480);
        assert_eq!(
            x["district"]["reserved"],
            x["district"]["procurement"].as_u64().unwrap() - 540
        );
        assert_eq!(x["supplies"]["parts"], 6);
        assert_eq!(x["district"]["review"], at + 60_000);
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.state(), first);
        s.advance(at + 60_000)?;
        let after = s.state();
        let x = &after["frontier"]["exchanges"]["0/Port"];
        assert_eq!(x["accounts"]["0"]["credits"], 720);
        assert_eq!(x["district"]["consumed"]["parts"], 6);
        assert_eq!(x["district"]["savings"], 90);
        assert_eq!(x["district"]["spent"], 720);
        assert_eq!(
            x["district"]["reserved"],
            x["district"]["procurement"].as_u64().unwrap() - 810
        );
        drop(s);
        assert_eq!(Store::open(&path)?.state(), after);
        Ok(())
    }

    #[test]
    fn exchange_commit_failure_restores_escrow_and_order_ids() -> Result<()> {
        use crate::frontier::Command;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("exchange");
        let mut s = Store::open(&path)?;
        s.submit(0, trip())?;
        s.advance(32250)?;
        let action = Action::Frontier(Box::new(Command::Limit {
            item: "ore".into(),
            buy: true,
            price: 100,
            units: 5,
        }));
        s.submit(
            32250,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("buy"),
                actions: vec![action],
            },
        )?;
        let before = s.state();
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE INSERT ON exchanges BEGIN SELECT RAISE(ABORT,'disk'); END;")?;
        assert!(s.advance(32500).is_err());
        assert_eq!(s.state(), before);
        s.db.execute_batch("DROP TRIGGER fail;")?;
        s.advance(32500)?;
        let after = s.state();
        assert_eq!(after["pilots"][0]["credits"], 1500);
        assert_eq!(after["frontier"]["serial"], 1);
        drop(s);
        assert_eq!(Store::open(&path)?.state(), after);
        Ok(())
    }
    #[test]
    fn market_rollback_preserves_wallet_reservations_and_cargo() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("market.sqlite");
        let mut s = Store::open(&path)?;
        s.submit(0, trip())?;
        s.submit(0,serde_json::from_value(json!({
            "pilot":1,"request_id":test_key("ice"),"actions":[{"Swap":"longhaul"},"Undock",{"Fly":"Field"},
                {"Gather":"ice"},{"Gather":"ice"},{"Fly":"Port"},"Dock",{"Trade":"ice"}]
        }))?)?;
        while s.stations()["NewSol"]["market"]["maintenance_kit"]["supply"] == 0 {
            s.advance(s.due().expect("missing kit job"))?;
        }
        let purchase = || Batch {
            pilot: 0,
            request_id: crate::store::test_key("kit"),
            actions: vec![Action::Buy {
                item: "maintenance_kit".into(),
                max_lot_credits: 1600,
            }],
        };
        let ack = s.submit(s.now(), purchase())?;
        let before = s.state();
        let at = s.due().unwrap();
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON materials BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.advance(at).is_err());
        assert_eq!(s.state(), before);
        s.db.execute_batch("DROP TRIGGER fail")?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(at)?;
        assert_eq!(s.submit(at, purchase())?, ack);
        assert_eq!(s.state()["pilots"][0]["credits"], 400);
        assert_eq!(s.stations()["NewSol"]["credits_remaining"], 318400);
        assert_eq!(
            s.stations()["NewSol"]["market"]["maintenance_kit"]["supply"],
            0
        );
        let mut corrupt = s.world.pilots[0].record.clone();
        corrupt.cargo.remove("maintenance_kit");
        s.db.execute(
            "UPDATE pilots SET data=? WHERE id=0",
            [wire::encode_typed(&corrupt)?],
        )?;
        drop(s);
        assert!(Store::open(&path).is_err());
        Ok(())
    }

    #[test]
    fn ice_chain_resumes_from_saved_production_and_buffer() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("chain.sqlite");
        let saved = Store::open(&path)?;
        saved.db.execute(
            "UPDATE definitions SET catalog=json_set(catalog,'$.stations',json(?))",
            [include_str!("../tests/fixtures/pre-market.json")],
        )?;
        drop(saved);
        let mut s = Store::open(&path)?;
        s.submit(
            0,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("ice"),
                actions: vec![
                    Action::Swap("longhaul".into()),
                    Action::Undock,
                    Action::Fly(crate::Place::Field),
                    Action::GatherTarget("ice".into()),
                    Action::Fly(crate::Place::Port),
                    Action::Dock,
                    Action::Trade("ice".into()),
                    Action::Trade("ice".into()),
                    Action::Trade("ice".into()),
                ],
            },
        )?;
        while !s.inspect_queue(0)["entries"].as_array().unwrap().is_empty() {
            s.advance(s.due().unwrap())?;
        }
        assert_eq!(s.state()["depot"]["ice"], 12);
        let first = s.due().unwrap();
        s.advance(first)?;
        let station = s.stations();
        assert_eq!(station["NewSol"]["products"]["coolant"], 2);
        assert_eq!(
            station["NewSol"]["facilities"]["station_maintenance"]["due_ms"],
            first + 40000
        );
        assert_eq!(s.due(), Some(first + 24000));
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.stations(), station);
        s.advance(first + 120000)?;
        let view = s.stations();
        assert_eq!(
            view["NewSol"]["facilities"]["ice_processor"]["completed"],
            3
        );
        assert_eq!(
            view["NewSol"]["facilities"]["station_maintenance"]["completed"],
            3
        );
        assert_eq!(view["NewSol"]["products"]["coolant"], 0);
        assert_eq!(view["NewSol"]["market"]["ice"]["stock"], 0);
        s.advance(first + 240000)?;
        assert_eq!(s.state()["frontier"]["recovery"]["paid"]["ice"], 12);
        assert_eq!(s.due(), None);
        Ok(())
    }

    #[test]
    fn weighted_field_overflow_survives_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("weighted.sqlite");
        let mut s = Store::open(&path)?;
        let initial = s.world.field["ore"];
        // Model consumption of regional ore without mining the home field.
        let w = &mut s.world;
        let r = w.catalog.frontier.as_ref().unwrap();
        let g = w.industry.frontier.as_mut().unwrap();
        for tick in 0..500 {
            g.regional_ore += 1000;
            g.schedule_return(tick * r.recovery_ms, r, "ore", 1000);
        }
        s.advance(502 * 60000)?;
        let stock = s.world.field["ore"];
        assert!(stock > initial && stock < initial + 2000);
        assert_eq!(s.world.ore_balance().gathered, 500000);
        drop(s);
        let reopened = Store::open(path)?;
        assert_eq!(reopened.world.field["ore"], stock);
        assert_eq!(reopened.world.ore_balance().gathered, 500000);
        Ok(())
    }

    #[test]
    fn yard_replays_once_after_rollback_and_downtime() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("depot.sqlite");
        let mut s = Store::open(&path)?;
        let ack = s.submit(0, trip())?;
        s.advance(32250)?;
        assert_eq!(s.due(), Some(64750));
        let before = s.state();
        assert_eq!(before["stations"]["NewSol"]["ore"]["demand"], 0);
        assert_eq!(
            before["stations"]["NewSol"]["repair_yard"]["credits_remaining"],
            198000
        );
        drop(s);
        let mut s = Store::open(&path)?;
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON industry BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.advance(64750).is_err());
        assert_eq!(s.state(), before);
        s.db.execute_batch("DROP TRIGGER fail")?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(64750)?;
        let pending = s.state();
        assert_eq!(
            pending["frontier"]["recovery"]["pending"]["180000"]["ore"],
            10
        );
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(179999)?;
        assert_eq!(s.state(), pending);
        s.db.execute_batch("CREATE TEMP TRIGGER fail BEFORE UPDATE ON materials BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        assert!(s.advance(180000).is_err());
        assert_eq!(s.state(), pending);
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(900000)?;
        assert_eq!(s.submit(900000, trip())?, ack);
        let paid = s.state();
        assert_eq!(paid["field_ore"], 990);
        assert_eq!(paid["frontier"]["recovery"]["paid"]["ore"], 10);
        assert_eq!(paid["frontier"]["reserves"].as_object().unwrap().len(), 1);
        assert_eq!(s.due(), None);
        let event: Value = wire::decode(&s.event(9)?.unwrap())?;
        assert_eq!(event["type"], "repair_completed");
        assert_eq!(event["at_ms"], 64750);
        assert_eq!(event["stations"]["NewSol"]["ore"]["demand"], 10);
        assert_eq!(event["ore_balance"]["consumed"], 10);
        assert_eq!(event["delivered"], 10);
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(999999)?;
        assert_eq!(s.cursor(), 10);
        assert_eq!(s.state(), paid);
        assert_eq!(s.state()["pilots"][0]["credits"], 2000);
        Ok(())
    }

    #[test]
    fn funded_jobs_limit_purchases_even_with_free_storage() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("budget.sqlite");
        let s = Store::open(&path)?;
        s.db.execute_batch("UPDATE definitions SET catalog=json_set(catalog,'$.stations.facilities[0].funded_cycles',2)")?;
        drop(s);
        let mut s = Store::open(&path)?;
        let mut b = trip();
        b.actions.extend([
            Action::Undock,
            Action::Fly(crate::Place::FuelDepot),
            Action::Dock,
            Action::Refuel,
        ]);
        b.actions = b.actions.iter().cycle().take(33).cloned().collect();
        s.submit(0, b)?;
        s.advance(200000)?;
        let state = s.state();
        assert_eq!(state["ore_balance"]["consumed"], 20);
        assert_eq!(state["depot"]["ore"], 0);
        assert_eq!(state["stations"]["NewSol"]["ore"]["demand"], 0);
        assert_eq!(state["pilots"][0]["ore"], 10);
        // The second sale sees one finished plate, so pays 15 instead of 20.
        assert_eq!(state["pilots"][0]["credits"], 3400);
        assert_eq!(state["pilots"][0]["paused"], true);
        assert_eq!(s.due(), None);
        Ok(())
    }

    #[test]
    fn public_cargo_commits_with_the_hold_and_retries_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("space.sqlite");
        let mut s = Store::open(&path)?;
        let plan = || Batch {
            pilot: 0,
            request_id: crate::store::test_key("drop"),
            actions: vec![
                Action::Undock,
                Action::Fly(crate::Place::Field),
                Action::Mine,
                Action::Jettison,
            ],
        };
        let ack = s.submit(0, plan())?;
        s.advance(16000)?;
        assert_eq!(s.world.pilots[0].ore(), 5);
        s.db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON space_cargo BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        assert!(s.advance(16250).is_err());
        assert_eq!(s.world.pilots[0].ore(), 5);
        assert!(s.world.galaxy().unwrap().containers.is_empty());
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.advance(16250)?;
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit(16250, plan())?, ack);
        assert_eq!(s.world.pilots[0].ore(), 0);
        assert_eq!(
            s.world.observation(0, 0)["containers"][0]["items"]["ore"],
            5
        );
        let pickup = || Batch {
            pilot: 0,
            request_id: crate::store::test_key("scoop"),
            actions: vec![Action::Scoop {
                source: crate::frontier::Source::Jettison,
                item: "ore".into(),
                units: 5,
            }],
        };
        let ack = s.submit(16250, pickup())?;
        s.db.execute_batch("CREATE TRIGGER fail BEFORE DELETE ON space_cargo BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        assert!(s.advance(16500).is_err());
        assert_eq!(s.world.pilots[0].ore(), 0);
        assert_eq!(
            s.world.observation(0, 0)["containers"][0]["items"]["ore"],
            5
        );
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.advance(16500)?;
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit(16500, pickup())?, ack);
        assert_eq!(s.world.pilots[0].ore(), 5);
        assert!(s.world.galaxy().unwrap().containers.is_empty());
        Ok(())
    }

    #[test]
    fn sealed_tanks_survive_restart_and_replay() -> Result<()> {
        use crate::frontier::Command::*;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("tanks");
        let s = Store::open(&path)?;
        s.db.execute_batch("UPDATE pilots SET data=json_set(data,'$.credits',1000,'$.profile.freight.plate',1) WHERE id=0;")?;
        drop(s);
        let mut s = Store::open(&path)?;
        let f = |c| Action::Frontier(Box::new(c));
        let batch = || Batch {
            pilot: 0,
            request_id: crate::store::test_key("fill"),
            actions: vec![
                f(Unload {
                    item: "plate".into(),
                    units: 1,
                }),
                f(Build("empty_tank".into())),
                f(WaitForIndustry),
                f(Load {
                    item: "empty_tank".into(),
                    units: 2,
                }),
                f(FillTanks(1)),
            ],
        };
        let ack = s.submit(0, batch())?;
        s.advance(5000)?;
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit(5000, batch())?, ack);
        assert_eq!(s.state()["pilots"][0]["cargo"]["fuel_tank"], 1);
        assert_eq!(s.state()["pilots"][0]["fuel"], 1000);
        s.submit(
            5000,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("empty"),
                actions: vec![f(EmptyTanks(1))],
            },
        )?;
        s.advance(6000)?;
        drop(s);
        let s = Store::open(&path)?;
        assert_eq!(s.state()["pilots"][0]["cargo"]["empty_tank"], 2);
        assert_eq!(s.state()["pilots"][0]["fuel"], 1200);
        Ok(())
    }

    #[test]
    fn refuel_survives_failed_commit_and_retry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("refuel.sqlite");
        let mut s = Store::open(&path)?;
        let batch = || {
            let mut b = trip();
            b.actions.extend([
                Action::Undock,
                Action::Fly(crate::Place::FuelDepot),
                Action::Dock,
                Action::Refuel,
            ]);
            b
        };
        let accepted = s.submit(0, batch())?;
        s.advance(35500)?;
        let before = s.state();
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE UPDATE ON clock BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.advance(35750).is_err());
        assert_eq!(s.state(), before);
        s.db.execute_batch("DROP TRIGGER fail")?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(35750)?;
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit(36000, batch())?, accepted);
        assert_eq!(s.cursor(), 12);
        assert_eq!(s.state()["pilots"][0]["credits"], 1950);
        assert_eq!(s.state()["pilots"][0]["fuel"], 1200);
        assert_eq!(s.state()["frontier"]["depots"]["0"]["stock"], 2999950);
        Ok(())
    }

    #[test]
    fn recover_at_every_boundary() -> Result<()> {
        for stop in [0, 1000, 6000, 16000, 26000, 31000, 32000, 32250] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("test.sqlite");
            let mut s = Store::open(&path)?;
            let accepted = s.submit(0, trip())?;
            s.advance(stop)?;
            drop(s);
            let mut s = Store::open(&path)?;
            assert_eq!(s.submit(stop, trip())?, accepted);
            s.advance(40000)?;
            drop(s);
            let mut s = Store::open(&path)?;
            assert_eq!(s.submit(41000, trip())?, accepted);
            assert_eq!(s.cursor(), 8);
            assert_eq!(s.world.delivered(), 10);
            assert_eq!(s.world.pilots()[0].credits(), 2000);
            assert_eq!(s.world.pilots()[0].pending(), 0);
            let mut changed = trip();
            changed.actions.pop();
            assert_eq!(s.submit(42000, changed)?, Submission::Conflict);
        }
        Ok(())
    }
    #[test]
    fn failed_commit_preserves_queue_and_money() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        s.submit(0, trip())?;
        s.advance(32000)?;
        s.db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON events BEGIN SELECT RAISE(ABORT,'test failure'); END;")?;
        assert!(s.advance(32250).is_err());
        assert_eq!(s.cursor(), 7);
        assert_eq!(s.world.delivered(), 0);
        assert_eq!(s.world.pilots()[0].ore(), 10);
        s.db.execute_batch("DROP TRIGGER fail")?;
        s.advance(32250)?;
        assert_eq!(s.world.delivered(), 10);
        Ok(())
    }

    #[test]
    fn backup_while_running_preserves_order_and_receipts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.sqlite");
        let copy = dir.path().join("backup.sqlite");
        let mut s = Store::open(&source)?;
        let mut b = trip();
        b.pilot = 1;
        let receipt = s.submit(0, b)?;
        s.submit(0, trip())?;
        s.advance(16000)?;
        assert_eq!(backup(&source, &copy)?, s.cursor());
        assert!(backup(&source, &copy).is_err());
        let mut restored = Store::open(copy)?;
        let mut b = trip();
        b.pilot = 1;
        assert_eq!(restored.submit(16000, b)?, receipt);
        for save in [&mut s, &mut restored] {
            save.advance(40000)?;
        }
        assert_eq!(restored.state(), s.state());
        assert_eq!(restored.world.pilots()[1].credits(), 2000);
        assert!(restored.world.pilots()[0].paused());
        Ok(())
    }

    #[test]
    fn pruning_history_keeps_retry_receipts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("history.sqlite");
        let mut s = Store::open(&path)?;
        let original = s.submit(0, trip())?;
        let original_bytes = s.event(1)?.unwrap();
        // Fill the replay window without simulating hours of gameplay.
        s.db.execute_batch(
            "WITH RECURSIVE ids(n) AS (VALUES (2) UNION ALL SELECT n+1 FROM ids WHERE n<100000)
            INSERT INTO events(id,data) SELECT n,json_object('cursor',n) FROM ids;
            UPDATE clock SET cursor=100000;",
        )?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(40000)?;
        assert!(!s.can_resume(0));
        assert!(s.can_resume(7));
        assert!(s.event(1)?.is_none());
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.submit(41000, trip())?, original);
        assert_eq!(
            s.submit_encoded(41000, &[trip()])?,
            [Submission::Accepted(original_bytes)]
        );
        assert_eq!(s.cursor(), 100007);
        assert_eq!(s.world.pilots()[0].credits(), 2000);
        Ok(())
    }

    #[test]
    fn admission_views_distinguish_head_owner_and_repeated_pilot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("admit.sqlite");
        let store = Store::open(&path)?;
        store.db.execute_batch(
            "INSERT INTO pilots(id,data) SELECT 2,data FROM pilots WHERE id=0;
             INSERT INTO pilots(id,data) SELECT 3,json_set(data,'$.org',1,'$.credits',99) FROM pilots WHERE id=0;"
        )?;
        drop(store);
        let mut store = Store::open(&path)?;
        let (tx, rx) = std::sync::mpsc::channel();
        store.on_results(move |updates| {
            for (pilot, bytes, _, org) in updates.drain(..) {
                tx.send((pilot, wire::decode(&bytes).unwrap(), org))
                    .unwrap();
            }
        });
        let order = |pilot, id: &str, action| Batch {
            pilot,
            request_id: crate::store::test_key(id),
            actions: vec![action],
        };
        // 0 and 1 share a complete view. Pilot 2 shares their durable record
        // but has a different queue head. Pilot 3 belongs to another Org.
        let batches = [
            order(0, "a", Action::Undock),
            order(0, "a", Action::Undock),
            order(1, "a", Action::Undock),
            order(2, "a", Action::Sell),
            order(3, "a", Action::Sell),
            order(3, "b", Action::Dock),
        ];
        let replies = store.submit_encoded(0, &batches)?;
        assert_eq!(replies[0], replies[1]);
        let views = rx.try_iter().collect::<Vec<_>>();
        assert_eq!(views.len(), 5);
        assert_eq!(views[0].1, views[1].1);
        assert_ne!(
            store.world.pilots[0].deadline,
            store.world.pilots[1].deadline
        );
        for (n, (pilot, packet, org)) in views.iter().enumerate() {
            assert_eq!(*pilot, n.min(3));
            assert_eq!(*org, usize::from(*pilot == 3));
            let state = &packet["state"];
            assert_eq!(state["org"], *org);
            assert_eq!(state["credits"], if *pilot == 3 { 99 } else { 0 });
            assert_eq!(
                state["next_action"],
                if *pilot < 2 { "Undock" } else { "Sell" }
            );
            assert_eq!(state["pending"], if n == 4 { 2 } else { 1 });
            if n != 3 {
                assert_eq!(state, &json!(Store::pilot_state(&store.world, *pilot)));
            }
        }
        let deadlines = store
            .world
            .pilots
            .iter()
            .map(|p| p.deadline)
            .collect::<Vec<_>>();
        let snapshot = store.state();
        drop(store);
        let mut recovered = Store::open(&path)?;
        assert_eq!(recovered.state(), snapshot);
        assert_eq!(
            recovered
                .world
                .pilots
                .iter()
                .map(|p| p.deadline)
                .collect::<Vec<_>>(),
            deadlines
        );
        assert_eq!(recovered.submit_encoded(0, &batches)?, replies);
        Ok(())
    }

    #[test]
    fn cleared_queue_retains_both_kinds_of_request_id_after_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("clear.sqlite");
        let mut store = Store::open(&path)?;
        let receipt = store.submit(0, trip())?;
        let edit = Edit {
            pilot: 0,
            request_id: crate::store::test_key("clear"),
            revision: 1,
            change: Change::Clear,
        };
        let cleared = store.edit_queue(0, edit)?;
        assert_eq!(cleared["revision"], 2);
        drop(store);
        let mut recovered = Store::open(&path)?;
        assert_eq!(recovered.submit(0, trip())?, receipt);
        assert_eq!(
            recovered.submit(
                0,
                Batch {
                    request_id: crate::store::test_key("clear"),
                    ..trip()
                }
            )?,
            Submission::Conflict
        );
        assert_eq!(recovered.cursor(), 2);
        assert_eq!(recovered.world.pilots[0].pending(), 0);
        Ok(())
    }

    #[test]
    fn admission_and_last_due_group_commit_and_recover_together() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("combined.sqlite");
        let mut store = Store::open(&path)?;
        store.submit(0, trip())?;
        let before = store.state();
        let now = store.due().unwrap() + 7;
        let next = || Batch { pilot: 1, ..trip() };
        let (tx, events) = std::sync::mpsc::channel();
        store.on_results(move |rows| tx.send(std::mem::take(rows)).unwrap());
        let (tx, feed) = std::sync::mpsc::channel();
        store.on_exchanges(move |updates, intel| tx.send((updates, intel)).unwrap());
        let _ = feed.try_iter().count();
        store.db.execute_batch("
            CREATE TEMP TABLE commits(cursor INTEGER);
            CREATE TEMP TRIGGER count_commits AFTER UPDATE ON clock BEGIN INSERT INTO commits VALUES(new.cursor); END;
            CREATE TEMP TRIGGER fail BEFORE INSERT ON receipts BEGIN SELECT RAISE(ABORT,'receipt failure'); END;
        ")?;
        assert!(store.submit(now, next()).is_err());
        assert_eq!(store.state(), before);
        assert!(events.try_recv().is_err() && feed.try_recv().is_err());
        assert!(store.event(2)?.is_none());
        store.db.execute_batch("DROP TRIGGER fail")?;
        let reply = store.submit(now, next())?;
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM commits", [], |r| r.get::<_, i64>(0))?,
            1
        );
        let mut separate = Store::open(":memory:")?;
        separate.submit(0, trip())?;
        let (tx, expected) = std::sync::mpsc::channel();
        separate.on_results(move |rows| tx.send(std::mem::take(rows)).unwrap());
        let (tx, updates) = std::sync::mpsc::channel();
        separate.on_exchanges(move |rows, intel| tx.send((rows, intel)).unwrap());
        let _ = updates.try_iter().count();
        separate.advance(now)?;
        assert_eq!(separate.submit(now, next())?, reply);
        let published: Vec<_> = events.try_iter().collect();
        assert_eq!(published.len(), 2);
        assert_eq!(published, expected.try_iter().collect::<Vec<_>>());
        let observed: Vec<_> = feed.try_iter().collect();
        assert!(!observed.is_empty());
        assert_eq!(observed, updates.try_iter().collect::<Vec<_>>());
        assert_eq!(store.state(), separate.state());
        drop(store);
        let mut reopened = Store::open(&path)?;
        assert_eq!(reopened.submit(now, next())?, reply);
        assert_eq!(reopened.state(), separate.state());
        for id in 1..=separate.cursor() {
            assert_eq!(reopened.event(id)?, separate.event(id)?);
        }
        Ok(())
    }

    #[test]
    fn shared_admission_publishes_only_new_committed_orders() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_results(move |updates| {
            for update in updates.drain(..) {
                tx.send(update).unwrap();
            }
        });
        s.db.execute_batch("CREATE TRIGGER reject_commit BEFORE UPDATE ON clock BEGIN SELECT RAISE(ABORT,'test failure'); END;")?;
        assert!(s.submit(0, trip()).is_err());
        assert!(rx.try_recv().is_err());
        assert_eq!(s.inspect_queue(0)["entries"], json!([]));
        s.db.execute_batch("DROP TRIGGER reject_commit")?;
        let receipt = s.submit(0, trip())?;
        let (pilot, packet, _, org) = rx.try_recv()?;
        assert_eq!((pilot, org), (0, 0));
        let update = wire::decode(&packet)?;
        assert_eq!(update["state"], json!(Store::pilot_state(&s.world, 0)));
        assert_eq!(s.submit(0, trip())?, receipt);
        assert!(rx.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn late_failure_rolls_back_whole_group() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        s.submit(0, trip())?;
        let before = s.state();
        s.db.execute_batch("CREATE TRIGGER fail BEFORE UPDATE ON materials BEGIN SELECT RAISE(ABORT,'test failure'); END;")?;
        let (tx, rx) = std::sync::mpsc::channel();
        s.on_results(move |events| {
            for event in events.drain(..) {
                tx.send(event).unwrap();
            }
        });
        assert!(s.advance(40000).is_err());
        assert!(rx.try_recv().is_err());
        assert_eq!(s.state(), before);
        assert!(s.event(2)?.is_none());
        s.db.execute_batch("DROP TRIGGER fail")?;
        // An idempotent retry can advance the simulation before the timer does.
        s.submit(40000, trip())?;
        let published: Vec<_> = rx.try_iter().collect();
        assert_eq!(published.len(), 7);
        for (i, (pilot, event, _, _)) in published.iter().enumerate() {
            assert_eq!(*pilot, 0);
            let value = wire::decode(event)?;
            let stored: Value = wire::decode(&s.event(i as i64 + 2)?.unwrap())?;
            assert_eq!(value["receipt"], stored["receipt"]);
            assert_eq!(value["state"], stored["pilot_state"]);
        }
        assert_eq!(s.world.pilots()[0].credits(), 2000);
        Ok(())
    }

    #[test]
    fn refuse_to_initialize_a_nonempty_unrecognized_database() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("broken.sqlite");
        let db = Connection::open(&path)?;
        db.execute_batch(
            "CREATE TABLE snapshot(id INTEGER PRIMARY KEY,data TEXT);
        INSERT INTO snapshot VALUES(1,'broken');",
        )?;
        assert!(Store::open(&path).is_err());
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            0
        );
        assert_eq!(
            db.query_row("SELECT data FROM snapshot", [], |r| r.get::<_, String>(0))?,
            "broken"
        );
        Ok(())
    }

    #[test]
    fn failed_inventory_write_after_restart_does_not_lose_cargo() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("cargo.sqlite");
        let mut s = Store::open(&path)?;
        let mut gather = trip();
        gather.actions.pop();
        s.submit(0, gather)?;
        s.advance(32000)?;
        drop(s);
        let mut s = Store::open(&path)?;
        assert_eq!(s.state()["pilots"][0]["ore"], 10);
        let action: Action = serde_json::from_value(
            json!({"Deposit":{"storage":"org","items":[{"item":"ore","quantity":"all"}]}}),
        )?;
        s.submit(
            32000,
            Batch {
                pilot: 0,
                request_id: crate::store::test_key("store"),
                actions: vec![action],
            },
        )?;
        let pending = s.state();
        s.db.execute_batch(
            "CREATE TRIGGER fail BEFORE INSERT ON storage BEGIN SELECT RAISE(ABORT,'test'); END;",
        )?;
        assert!(s.advance(33000).is_err());
        assert_eq!(s.state(), pending);
        s.db.execute_batch("DROP TRIGGER fail")?;
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(33000)?;
        drop(s);
        let s = Store::open(path)?;
        assert_eq!(s.state()["pilots"][0]["ore"], 0);
        assert_eq!(s.state()["storage"]["Port/org/0"]["ore"], 10);
        Ok(())
    }

    #[test]
    fn retry_keys_keep_exact_spelling_across_clock_changes_and_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("keys.sqlite");
        let mut store = Store::open(&path)?;
        let suffix = "a".repeat(32);
        let t = receipts::wall_ms();
        let ids = [
            format!("{t:012x}{suffix}"),
            format!("{:012x}{suffix}", t - 1),
            test_key(suffix.to_uppercase()),
            format!("{t:012x}{}b", &suffix[1..]),
            test_key(suffix),
        ];
        let batches = ids.map(|request_id| Batch {
            request_id,
            ..trip()
        });
        let replies = store.submit_encoded(0, &batches)?;
        assert!(replies.iter().all(|r| matches!(r, Submission::Accepted(_))));
        assert_eq!(store.cursor(), 5);
        drop(store);
        let mut store = Store::open(&path)?;
        assert_eq!(store.submit_encoded(1, &batches)?, replies);
        let changed = Batch {
            request_id: batches[0].request_id.clone(),
            actions: vec![Action::Dock],
            ..trip()
        };
        assert_eq!(
            store.submit_encoded(1, &[changed])?,
            vec![Submission::Conflict]
        );
        Ok(())
    }

    #[test]
    fn shared_plan_encoding_reuses_exact_matches_across_commits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("plans.sqlite");
        let mut store = Store::open(&path)?;
        let batches = [
            trip(),
            Batch { pilot: 1, ..trip() },
            Batch {
                request_id: crate::store::test_key("b"),
                actions: vec![Action::Dock],
                ..trip()
            },
            Batch {
                request_id: crate::store::test_key("c"),
                ..trip()
            },
        ];
        let mut receipts = store.submit_encoded(0, &batches[..3])?;
        receipts.extend(store.submit_encoded(0, &batches[3..])?);
        assert_eq!(
            store
                .db
                .query_row("SELECT COUNT(*) FROM receipt_plans", [], |row| row
                    .get::<_, i64>(0))?,
            2
        );
        for table in ["receipts", "queue_batches"] {
            assert_eq!(
                store.db.query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE plan_id=1"),
                    [],
                    |row| row.get::<_, i64>(0)
                )?,
                3
            );
        }
        drop(store);
        let mut reopened = Store::open(&path)?;
        let retries = reopened.submit_encoded(0, &batches)?;
        for (i, (reply, retry)) in receipts.iter().zip(retries).enumerate() {
            let (Submission::Accepted(raw), Submission::Accepted(again)) = (reply, retry) else {
                panic!("missing acceptance")
            };
            assert_eq!(raw, &again);
            assert_eq!(raw, &reopened.event(i as i64 + 1)?.unwrap());
            let event = wire::decode(raw)?;
            assert_eq!(event["actions"], json!(batches[i].actions));
        }
        let state = reopened.state();
        assert_eq!(
            state["pilots"][0]["queue"],
            json!([TRIP.as_slice(), &[Action::Dock], TRIP.as_slice()].concat())
        );
        assert_eq!(state["pilots"][1]["queue"], json!(TRIP));
        Ok(())
    }

    #[test]
    fn shared_receipts_survive_replacement_and_completion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("shared.sqlite");
        let mut s = Store::open(&path)?;
        let batches = [
            trip(),
            Batch {
                pilot: 1,
                request_id: crate::store::test_key("航行"),
                ..trip()
            },
        ];
        let receipts = s.submit_encoded(20, &batches)?;
        let edit = |key: &str| Edit {
            pilot: 0,
            request_id: crate::store::test_key(key),
            revision: 1,
            change: Change::Replace(vec![Action::Undock]),
        };
        assert_eq!(s.edit_queue(30, edit("a"))?["error"], "request_conflict");
        let changed = s.edit_queue(30, edit("replace"))?;
        assert!(changed.get("error").is_none());
        drop(s);
        let mut s = Store::open(&path)?;
        s.advance(50000)?;
        assert!(!s.db.prepare("SELECT 1 FROM queue_batches")?.exists([])?);
        assert_eq!(s.world.pilots()[1].credits(), 2000);
        let cursor = s.cursor();
        assert_eq!(s.submit_encoded(50000, &batches)?, receipts);
        assert_eq!(s.edit_queue(50000, edit("replace"))?, changed);
        assert_eq!(
            s.submit_encoded(
                50000,
                &[Batch {
                    request_id: crate::store::test_key("replace"),
                    ..trip()
                }]
            )?,
            [Submission::Conflict]
        );
        assert_eq!(s.cursor(), cursor);
        Ok(())
    }

    #[test]
    fn missing_receipt_plan_blocks_retries_and_backup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("broken.sqlite");
        let mut s = Store::open(&path)?;
        s.submit(0, trip())?;
        s.advance(40000)?;
        let cursor = s.cursor();
        assert!(s.db.execute("DELETE FROM receipt_plans", []).is_err());
        s.db.execute_batch(
            "PRAGMA foreign_keys=OFF; DELETE FROM receipt_plans; PRAGMA foreign_keys=ON;",
        )?;
        assert!(s.submit_encoded(40000, &[trip()]).is_err());
        assert_eq!(s.cursor(), cursor);
        assert!(backup(&path, &dir.path().join("copy.sqlite")).is_err());
        Ok(())
    }

    #[test]
    fn grouped_requests_are_idempotent_and_atomic_on_storage_failure() -> Result<()> {
        let mut s = Store::open(":memory:")?;
        s.db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON receipts WHEN new.pilot=1 BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        let other = || Batch { pilot: 1, ..trip() };
        assert!(s.submit_group(0, &[trip(), other()]).is_err());
        assert!(!s.db.prepare("SELECT 1 FROM receipt_plans")?.exists([])?);
        assert_eq!(s.cursor(), 0);
        assert_eq!(s.world.pilots()[0].pending(), 0);
        s.db.execute_batch("DROP TRIGGER fail")?;
        let results =
            s.submit_group(0, &[trip(), trip(), Batch { pilot: 2, ..trip() }, other()])?;
        assert_eq!(results[0], results[1]);
        assert_eq!(results[2], Submission::Invalid("unknown pilot"));
        assert_eq!(s.cursor(), 2);
        s.advance(40000)?;
        assert_eq!(s.world.pilots()[0].credits(), 2000);
        assert_eq!(s.world.pilots()[1].ore(), 10);
        Ok(())
    }

    #[test]
    fn cursor_survives_append_drain_failure_and_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("batches.sqlite");
        let mut store = Store::open(&path)?;
        store.db.execute_batch("CREATE TRIGGER immutable BEFORE UPDATE ON queue_batches BEGIN SELECT RAISE(ABORT,'batch mutated'); END;")?;
        let batch = |key: &str, actions: Vec<Action>| Batch {
            pilot: 0,
            request_id: crate::store::test_key(key),
            actions,
        };
        let first = store.submit(0, batch("a", vec![Action::Undock, Action::Dock]))?;
        store.advance(1000)?;
        let event: Value = wire::decode(&store.event(2)?.unwrap())?;
        assert!(event["pilot_state"].get("queue").is_none());
        assert_eq!(event["pilot_state"]["queue_cursor"], 1);
        assert_eq!(event["pilot_state"]["pending"], 1);
        assert_eq!(event["pilot_state"]["next_action"], "Dock");
        store.submit(1000, batch("b", vec![Action::Dock, Action::Undock]))?;
        drop(store);
        let mut store = Store::open(&path)?;
        assert_eq!(
            store.state()["pilots"][0]["queue"],
            json!(["Dock", "Dock", "Undock"])
        );
        store.advance(3000)?;
        drop(store);
        let mut store = Store::open(&path)?;
        let state = store.state();
        let p = &state["pilots"][0];
        assert_eq!(p["paused"], true);
        assert_eq!(p["queue_cursor"], 2);
        assert_eq!(p["queue_end"], 4);
        assert_eq!(p["queue"], json!(["Dock", "Undock"]));
        assert_eq!(
            store
                .db
                .query_row("SELECT count(*) FROM queue_batches", [], |r| r
                    .get::<_, i64>(0))?,
            1
        );
        assert_eq!(
            first,
            store.submit(3000, batch("a", vec![Action::Undock, Action::Dock]))?
        );
        assert_eq!(store.state(), state);
        Ok(())
    }

    #[test]
    fn restart_preserves_deadline_and_checks_batch_gaps() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("queue.sqlite");
        let mut store = Store::open(&path)?;
        let actions: Vec<_> = [Action::Undock, Action::Dock]
            .into_iter()
            .cycle()
            .take(600)
            .collect();
        for (i, b) in actions.chunks(200).enumerate() {
            store.submit(
                0,
                Batch {
                    pilot: 0,
                    request_id: crate::store::test_key(i.to_string()),
                    actions: b.to_vec(),
                },
            )?;
        }
        store.advance(1000)?;
        drop(store);
        let mut s = Store::open(&path)?;
        assert_eq!(s.due(), Some(2000));
        assert_eq!(s.state()["pilots"][0]["queue"], json!(&actions[1..]));
        s.advance(258000)?;
        drop(s);
        let s = Store::open(&path)?;
        assert_eq!(s.state()["pilots"][0]["queue"], json!(&actions[258..]));
        s.db.execute("DELETE FROM queue_batches WHERE start_pos=400", [])?;
        drop(s);
        assert!(Store::open(path).is_err());
        Ok(())
    }
}
