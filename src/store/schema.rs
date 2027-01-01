//! SQLite initialization and recovery for the current development build.
use super::*;
use anyhow::Context;
use std::cmp::Reverse;

// Small writes to scattered pilot rows should not dirty a full 4 KiB page.
pub(super) const PAGE_SIZE: i64 = 512;
// Larger books remain plain JSON. Bound allocation before decompressing a save.
const MAX_BOOK: usize = 16 * 1024 * 1024;
pub(super) const HISTORY: i64 = 100_000;

pub(super) const UPDATE_PILOT: &str = "UPDATE pilots SET data=?2,due_ms=?3,ordinal=?4 WHERE id=?1";
pub(super) const PILOT_SQL: &str = "INSERT INTO pilots(id,data,due_ms,ordinal) VALUES(?,?,?,?)
 ON CONFLICT(id) DO UPDATE SET data=excluded.data,due_ms=excluded.due_ms,ordinal=excluded.ordinal,span=1";
pub(super) const APPEND_SQL: &str =
    "INSERT INTO queue_batches(pilot,start_pos,end_pos,plan_id,replacement) VALUES(?,?,?,?,?)";

pub(super) fn write_pilot(
    stmt: &mut rusqlite::CachedStatement<'_>,
    id: usize,
    p: &Pilot,
) -> Result<()> {
    write_record(stmt, id, p, &wire::encode_typed(&p.record)?)
}

pub(super) fn write_record(
    stmt: &mut rusqlite::CachedStatement<'_>,
    id: usize,
    p: &Pilot,
    data: &impl rusqlite::ToSql,
) -> Result<()> {
    let (at, seq) = p.deadline.unzip();
    let changed = stmt.execute(params![
        id as i64,
        data,
        at.map(i64::try_from).transpose()?,
        seq.map(i64::try_from).transpose()?
    ])?;
    ensure!(changed == 1, "missing pilot {id}");
    Ok(())
}
// Keep only small aggregate counters in the industry row. Dirty station books
// and deadline buckets share the same SQLite transaction as pilot and event writes.
pub(super) fn checkpoint_industry(
    db: &Connection,
    state: &mut crate::station::Industry,
    seed: bool,
) -> Result<()> {
    let Some(g) = state.frontier.as_mut() else {
        return write_industry(db, state);
    };
    if !g.hives.dirty.is_empty() {
        let mut stmt = db.prepare_cached("INSERT OR REPLACE INTO hives VALUES(?,?)")?;
        for s in std::mem::take(&mut g.hives.dirty) {
            stmt.execute(params![s, serde_json::to_string(&g.hives.sites[&s])?])?;
        }
    }
    let mut depots = db.prepare_cached("INSERT OR REPLACE INTO fuel_depots VALUES(?,?)")?;
    for s in std::mem::take(&mut g.dirty_depots) {
        depots.execute(params![s, serde_json::to_string(&g.depots[&s])?])?;
    }
    // A rowid table holds a typical compressed book in a single leaf page.
    // Update in place so the station name index stays untouched.
    let mut books = db.prepare_cached(
        "INSERT INTO exchanges VALUES(?,?) ON CONFLICT(station) DO UPDATE SET data=excluded.data",
    )?;
    for key in std::mem::take(&mut g.dirty_books) {
        let book = g
            .exchanges
            .get_mut(&key)
            .context("missing dirty exchange")?;
        // Keep small books packed. A large market is split on its first
        // dirty commit, then only the owners changed by settlement are saved.
        let detached = if !seed && (book.separate_accounts || book.accounts.len() > 64) {
            let mut put = db.prepare_cached(
                "INSERT INTO station_accounts VALUES(?,?,?) ON CONFLICT(station,pilot) DO UPDATE SET data=excluded.data",
            )?;
            if !book.separate_accounts {
                book.dirty_accounts.extend(book.accounts.keys().copied());
            }
            for owner in std::mem::take(&mut book.dirty_accounts) {
                put.execute(params![
                    key,
                    i64::try_from(owner)?,
                    wire::encode_typed(&book.accounts[&owner])?
                ])?;
            }
            book.separate_accounts = true;
            Some(std::mem::take(&mut book.accounts))
        } else {
            None
        };
        let encoded = (|| -> Result<_> {
            if !seed {
                let packet = book.storage_packet()?;
                if packet.len() <= MAX_BOOK {
                    return Ok(rusqlite::types::Value::Blob(
                        lz4_flex::compress_prepend_size(&packet),
                    ));
                }
            }
            Ok(rusqlite::types::Value::Text(serde_json::to_string(book)?))
        })();
        if let Some(accounts) = detached {
            book.accounts = accounts;
        }
        books.execute(params![key, encoded?])?;
    }
    // A deadline can gain more jobs before it fires. Keep its row in place
    // and encode the whole FIFO with the same typed codec as pilot records.
    let mut jobs = db.prepare_cached(
        "INSERT INTO production_jobs VALUES(?,?) ON CONFLICT(at_ms) DO UPDATE SET data=excluded.data",
    )?;
    let mut done = db.prepare_cached("DELETE FROM production_jobs WHERE at_ms=?")?;
    for at in std::mem::take(&mut g.dirty_jobs) {
        if let Some(queue) = g.jobs.get(&at) {
            jobs.execute(params![i64::try_from(at)?, wire::encode_typed(queue)?])?;
        } else {
            done.execute([i64::try_from(at)?])?;
        }
    }
    // A refill or extraction only rewrites the affected sites, even after
    // most of the galaxy has been explored.
    if !g.dirty_reserves.is_empty() {
        let mut save = db.prepare_cached("INSERT OR REPLACE INTO reserves VALUES(?,?,?)")?;
        for site in std::mem::take(&mut g.dirty_reserves) {
            let [iron, specialty] = g.reserves[&site];
            save.execute(params![site, iron, specialty])?;
        }
    }
    let reserves = std::mem::take(&mut g.reserves);
    let depots = std::mem::take(&mut g.depots);
    let books = std::mem::take(&mut g.exchanges);
    let pending = std::mem::take(&mut g.jobs);
    let result = write_industry(db, state);
    let g = state.frontier.as_mut().unwrap();
    g.reserves = reserves;
    g.depots = depots;
    g.exchanges = books;
    g.jobs = pending;
    result
}

pub(super) fn write_industry(db: &Connection, state: &crate::station::Industry) -> Result<()> {
    ensure!(
        db.execute(
            "UPDATE industry SET data=? WHERE id=1",
            [serde_json::to_string(state)?]
        )? == 1,
        "missing industry state"
    );
    Ok(())
}

pub(super) fn checkpoint_containers(
    db: &Connection,
    g: &mut crate::frontier::Galaxy,
) -> Result<()> {
    let mut put = db.prepare_cached("INSERT OR REPLACE INTO space_cargo VALUES(?,?)")?;
    let mut delete = db.prepare_cached("DELETE FROM space_cargo WHERE location=?")?;
    for (system, place, source) in std::mem::take(&mut g.dirty_containers) {
        let key = serde_json::to_string(&(system, place, source))?;
        if let Some(items) = g
            .containers
            .get(&system)
            .and_then(|bins| bins.get(&(place, source)))
        {
            put.execute(params![key, serde_json::to_string(items)?])?;
        } else {
            delete.execute([key])?;
        }
    }
    Ok(())
}

pub(super) fn write_storage(
    db: &Connection,
    key: &str,
    stock: Option<&crate::inventory::Stock>,
) -> Result<()> {
    if let Some(stock) = stock {
        db.prepare_cached(
            "INSERT INTO storage VALUES(?,?)
            ON CONFLICT(location) DO UPDATE SET stock=excluded.stock",
        )?
        .execute(params![key, serde_json::to_string(stock)?])?;
    } else {
        db.prepare_cached("DELETE FROM storage WHERE location=?")?
            .execute([key])?;
    }
    Ok(())
}

pub(super) fn append(
    stmt: &mut rusqlite::CachedStatement<'_>,
    id: usize,
    end: u64,
    len: usize,
    plan: Option<i64>,
    replacement: Option<&[u8]>,
) -> Result<()> {
    let start = end.checked_sub(len as u64).context("invalid batch range")?;
    stmt.execute(params![
        id as i64,
        i64::try_from(start)?,
        i64::try_from(end)?,
        plan,
        replacement
    ])?;
    Ok(())
}

const VERSION: i64 = 67;

// Older sandbox binaries must reject account-protected saves.
pub(super) const SHARED: i64 = 68;
pub(super) const STEAM: i64 = 69;

pub(super) fn initialize(
    db: &mut Connection,
    accounts: &[(String, [u8; 32])],
    bundled: bool,
    steam: Option<(u32, usize)>,
) -> Result<()> {
    db.pragma_update(None, "page_size", PAGE_SIZE)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if accounts.is_empty() && steam.is_none() && matches!(version, VERSION | SHARED | STEAM) {
        return Ok(());
    }
    let populated: bool =
        tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |row| {
            row.get(0)
        })?;
    ensure!(
        version == 0 && !populated,
        "incompatible development database, start with an empty database"
    );
    let pilots = if let Some((appid, slots)) = steam {
        tx.execute_batch(
            "CREATE TABLE steam_app(id INTEGER PRIMARY KEY);
            CREATE TABLE steam_players(org INTEGER PRIMARY KEY, steamid TEXT UNIQUE)",
        )?;
        tx.execute("INSERT INTO steam_app VALUES(?)", [appid])?;
        let mut pilots = Vec::new();
        for org in 0..slots {
            tx.execute("INSERT INTO steam_players(org) VALUES(?)", [org as i64])?;
            let mut pilot = Pilot::new(0);
            pilot.record.org = org;
            pilots.push(pilot);
        }
        pilots
    } else if accounts.is_empty() {
        vec![Pilot::new(0), Pilot::new(0)]
    } else {
        tx.execute_batch("CREATE TABLE accounts(org INTEGER PRIMARY KEY, name TEXT UNIQUE NOT NULL, digest BLOB UNIQUE NOT NULL)")?;
        let mut pilots = Vec::new();
        for (org, (name, digest)) in accounts.iter().enumerate() {
            tx.execute(
                "INSERT INTO accounts VALUES(?,?,?)",
                params![org as i64, name, digest],
            )?;
            let mut pilot = Pilot::new(0);
            pilot.record.org = org;
            pilots.push(pilot);
        }
        pilots
    };
    let mut w = World::with_catalog(
        pilots,
        if bundled {
            Catalog::bundled()
        } else {
            Catalog::configured()?
        },
    );
    tx.execute_batch("
        CREATE TABLE clock(id INTEGER PRIMARY KEY CHECK(id=1), now_ms INTEGER NOT NULL, sequence INTEGER NOT NULL,cursor INTEGER NOT NULL,receipt_floor INTEGER NOT NULL);
        CREATE TABLE definitions(id INTEGER PRIMARY KEY CHECK(id=1),catalog TEXT NOT NULL);
        CREATE TABLE pilots(id INTEGER PRIMARY KEY,data TEXT NOT NULL,due_ms INTEGER,ordinal INTEGER,span INTEGER NOT NULL DEFAULT 1 CHECK(span>=1), CHECK((due_ms IS NULL)=(ordinal IS NULL)));
        CREATE TABLE materials(item TEXT PRIMARY KEY,field INTEGER NOT NULL,depot INTEGER NOT NULL);
        CREATE TABLE admission_log(id INTEGER PRIMARY KEY CHECK(id=1),base INTEGER NOT NULL,at_ms INTEGER NOT NULL,orders BLOB NOT NULL);
        CREATE TABLE events(id INTEGER PRIMARY KEY,data BLOB NOT NULL,span INTEGER NOT NULL DEFAULT 1 CHECK(span BETWEEN 1 AND 64));
        CREATE TABLE receipt_plans(id INTEGER PRIMARY KEY,actions BLOB NOT NULL);
        CREATE TABLE receipts(pilot INTEGER NOT NULL,request_id BLOB NOT NULL,
            plan_id INTEGER REFERENCES receipt_plans(id),revision INTEGER,first_id INTEGER,cursor INTEGER,at_ms INTEGER,edit BLOB,
            PRIMARY KEY(request_id,pilot),
            CHECK((plan_id IS NULL AND edit IS NOT NULL) OR
                  (plan_id IS NOT NULL AND edit IS NULL AND revision IS NOT NULL AND
                   first_id IS NOT NULL AND cursor IS NOT NULL AND at_ms IS NOT NULL))) WITHOUT ROWID;
        CREATE TABLE queue_batches(pilot INTEGER NOT NULL, start_pos INTEGER NOT NULL, end_pos INTEGER NOT NULL,
            plan_id INTEGER REFERENCES receipt_plans(id), replacement BLOB, PRIMARY KEY(pilot,end_pos),
            CHECK((plan_id IS NULL) != (replacement IS NULL)),
            CHECK(start_pos>=0 AND end_pos>start_pos AND end_pos-start_pos<=256)) WITHOUT ROWID;
        CREATE INDEX receipt_plan_users ON receipts(plan_id);
        CREATE INDEX queued_plan_users ON queue_batches(plan_id);
        CREATE TRIGGER retire_receipt_plan AFTER DELETE ON receipts WHEN old.plan_id IS NOT NULL BEGIN
            DELETE FROM receipt_plans WHERE id=old.plan_id AND NOT EXISTS(SELECT 1 FROM receipts WHERE plan_id=old.plan_id)
                AND NOT EXISTS(SELECT 1 FROM queue_batches WHERE plan_id=old.plan_id);
        END;
        CREATE TRIGGER retire_queued_plan AFTER DELETE ON queue_batches WHEN old.plan_id IS NOT NULL BEGIN
            DELETE FROM receipt_plans WHERE id=old.plan_id AND NOT EXISTS(SELECT 1 FROM receipts WHERE plan_id=old.plan_id)
                AND NOT EXISTS(SELECT 1 FROM queue_batches WHERE plan_id=old.plan_id);
        END;
        CREATE TABLE queue_cancellations(pilot INTEGER NOT NULL,start_pos INTEGER NOT NULL,end_pos INTEGER NOT NULL);
        CREATE INDEX cancelled_by_pilot ON queue_cancellations(pilot,start_pos);
        CREATE TABLE storage(location TEXT PRIMARY KEY, stock TEXT NOT NULL) WITHOUT ROWID;
        CREATE TABLE industry(id INTEGER PRIMARY KEY CHECK(id=1),data TEXT NOT NULL);
        CREATE TABLE hives(system INTEGER PRIMARY KEY,data TEXT NOT NULL);
        CREATE TABLE space_cargo(location TEXT PRIMARY KEY, items TEXT NOT NULL) WITHOUT ROWID;
        CREATE TABLE reserves(site INTEGER PRIMARY KEY, iron INTEGER NOT NULL, specialty INTEGER NOT NULL);
        CREATE TABLE fuel_depots(system INTEGER PRIMARY KEY,data TEXT NOT NULL);
        CREATE TABLE exchanges(station TEXT NOT NULL PRIMARY KEY, data BLOB NOT NULL);
        CREATE TABLE station_accounts(station TEXT NOT NULL, pilot INTEGER NOT NULL, data BLOB NOT NULL,
            PRIMARY KEY(station,pilot)) WITHOUT ROWID;
        CREATE TABLE production_jobs(at_ms INTEGER PRIMARY KEY, data BLOB NOT NULL);
        INSERT INTO clock VALUES(1,0,0,0,0);
    ")?;
    tx.execute(
        "INSERT INTO definitions VALUES(1,?)",
        [serde_json::to_string(&w.catalog)?],
    )?;
    tx.execute("INSERT INTO industry VALUES(1,'{}')", [])?;
    if let Some(g) = &mut w.industry.frontier {
        g.dirty_books.extend(g.exchanges.keys().cloned());
    }
    checkpoint_industry(&tx, &mut w.industry, true)?;
    for (id, pilot) in w.pilots.iter().enumerate() {
        // Seed records are editable by the SQL world builder. Once active,
        // pilot state uses compact typed packets, independent of the FIFO.
        write_record(
            &mut tx.prepare_cached(PILOT_SQL)?,
            id,
            pilot,
            &serde_json::to_string(&pilot.record)?,
        )?;
    }
    for (item, stock) in &w.field {
        tx.execute(
            "INSERT INTO materials VALUES(?,?,?)",
            params![item, stock, w.depot.get(item)],
        )?;
    }
    tx.pragma_update(
        None,
        "user_version",
        if steam.is_some() {
            STEAM
        } else if accounts.is_empty() {
            VERSION
        } else {
            SHARED
        },
    )?;
    load(&tx)?;
    tx.commit()?;
    Ok(())
}

fn load_jobs(
    db: &Connection,
) -> Result<BTreeMap<u64, std::collections::VecDeque<crate::frontier::Job>>> {
    let mut queues = BTreeMap::new();
    let mut jobs = db.prepare("SELECT at_ms,data FROM production_jobs")?;
    let mut rows = jobs.query([])?;
    while let Some(row) = rows.next()? {
        queues.insert(
            u64::try_from(row.get::<_, i64>(0)?)?,
            serde_json::from_value(wire::decode(row.get_ref(1)?.as_blob()?)?)?,
        );
    }
    Ok(queues)
}

pub(super) fn load(db: &Connection) -> Result<(World, i64)> {
    let (now, sequence, cursor): (i64, i64, i64) = db.query_row(
        "SELECT now_ms,sequence,cursor FROM clock WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let (now, sequence) = (u64::try_from(now)?, u64::try_from(sequence)?);
    history::validate(db, cursor)?;
    let catalog: String = db.query_row("SELECT catalog FROM definitions WHERE id=1", [], |r| {
        r.get(0)
    })?;
    let industry: String =
        db.query_row("SELECT data FROM industry WHERE id=1", [], |r| r.get(0))?;
    let mut w = World {
        industry: serde_json::from_str(&industry)?,
        now,
        sequence,
        due: Default::default(),
        weapons: Default::default(),
        pilots: vec![],
        catalog: serde_json::from_str(&catalog)?,
        field: Default::default(),
        depot: Default::default(),
        storage: Default::default(),
    };
    for ship in w.catalog.ships.values() {
        ship.validate_drive()?;
    }
    let mut stmt = db.prepare("SELECT item,field,depot FROM materials")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let item: String = row.get(0)?;
        let def = w
            .catalog
            .items
            .get(&item)
            .ok_or_else(|| anyhow::anyhow!("unknown material {item}"))?;
        let stock: u32 = row.get(1)?;
        let delivered: u32 = row.get(2)?;
        ensure!(
            u64::from(stock) <= u64::from(def.field_stock) + w.field_returns(&item)
                && delivered <= def.depot_demand,
            "invalid stock for {item}"
        );
        w.field.insert(item.clone(), stock);
        w.depot.insert(item, delivered);
    }
    ensure!(
        w.field.len() == w.catalog.items.len(),
        "missing material balances"
    );
    w.check_industry()?;
    let mut batches = db.prepare(
        "SELECT pilot,start_pos,end_pos,coalesce(p.actions,b.replacement)
         FROM queue_batches b LEFT JOIN receipt_plans p ON p.id=b.plan_id ORDER BY pilot,end_pos",
    )?;
    let mut pending = batches.query([])?;
    let mut batch = pending.next()?;
    let mut stmt = db.prepare("SELECT id,data,due_ms,ordinal,span FROM pilots ORDER BY id")?;
    let mut rows = stmt.query([])?;
    let mut block = std::collections::VecDeque::new();
    loop {
        let id = w.pilots.len();
        if block.is_empty() {
            let Some(row) = rows.next()? else { break };
            block = super::pilot_blocks::read(row, id)?;
        }
        let mut p = block.pop_front().context("empty pilot block")?;
        ensure!(
            p.record
                .cancelled
                .iter()
                .all(|r| r.start > p.record.queue_cursor
                    && r.start < r.end
                    && r.end <= p.record.queue_end),
            "invalid cancelled range"
        );
        p.record
            .cancelled
            .sort_unstable_by_key(|r| Reverse(r.start));
        ensure!(
            p.record
                .cancelled
                .windows(2)
                .all(|rs| rs[0].start >= rs[1].end),
            "overlapping cancellations"
        );
        let mut position = p.record.queue_cursor;
        ensure!(p.queue.is_empty(), "inline queue for pilot {id}");
        while let Some(part) = batch {
            if part.get::<_, i64>(0)? != id as i64 {
                break;
            }
            let start = u64::try_from(part.get::<_, i64>(1)?)?;
            let end = u64::try_from(part.get::<_, i64>(2)?)?;
            let actions: Vec<Action> =
                serde_json::from_value(wire::decode(&part.get::<_, Vec<u8>>(3)?)?)?;
            ensure!(
                start <= position
                    && position < end
                    && end - start == actions.len() as u64
                    && (p.queue.is_empty() || start == position),
                "invalid batch for pilot {id} at {position}"
            );
            w.validate(&actions).map_err(anyhow::Error::msg)?;
            p.queue.extend(
                actions
                    .into_iter()
                    .enumerate()
                    .skip((position - start) as usize)
                    .filter(|(i, _)| {
                        let pos = start + *i as u64;
                        let holes = &p.record.cancelled;
                        let index = holes.partition_point(|r| r.start > pos);
                        holes.get(index).is_none_or(|r| pos >= r.end)
                    })
                    .map(|(_, a)| a),
            );
            position = end;
            batch = pending.next()?;
        }
        ensure!(
            position == p.record.queue_end,
            "incomplete queue for pilot {id}"
        );
        ensure!(
            w.catalog.ships.contains_key(&p.record.ship)
                && p.record
                    .cargo
                    .keys()
                    .all(|k| w.catalog.items.contains_key(k)),
            "unknown ship or cargo for pilot {id}"
        );
        ensure!(
            p.deadline.is_some() == (!p.record.paused && !p.queue.is_empty()),
            "inconsistent queue for pilot {id}"
        );
        if let Some((at, seq)) = p.deadline {
            ensure!(
                at >= now && seq < sequence,
                "invalid deadline for pilot {id}"
            );
            w.due.insert(Reverse((at, seq, id)));
        }
        if let Some(profile) = &p.record.profile
            && let Some(due) = profile.combat_due()
        {
            ensure!(!p.record.docked && due >= now, "invalid weapon deadline");
            w.weapons
                .insert(crate::frontier::combat::weapon_key(due, id));
        }
        w.pilots.push(p);
    }
    let mut bins = db.prepare("SELECT location,stock FROM storage")?;
    let mut bins = bins.query([])?;
    while let Some(row) = bins.next()? {
        let location: String = row.get(0)?;
        let stock: crate::inventory::Stock = serde_json::from_str(&row.get::<_, String>(1)?)?;
        ensure!(
            !stock.is_empty()
                && stock.iter().all(|(item, n)| *n > 0
                    && if location.split('/').any(|v| v == "FuelDepot") {
                        item == "fuel"
                    } else {
                        w.catalog.items.contains_key(item)
                    }),
            "invalid stored items at {location}"
        );
        ensure!(
            w.storage_org(&location).is_some(),
            "invalid storage location {location}"
        );
        w.storage.insert(location, stock);
    }
    ensure!(batch.is_none(), "orphaned queue batches");
    ensure!(!w.pilots.is_empty(), "missing pilots");
    if let Some(g) = w.industry.frontier.as_mut() {
        let mut reserves = db.prepare("SELECT site,iron,specialty FROM reserves")?;
        let mut rows = reserves.query([])?;
        while let Some(row) = rows.next()? {
            g.reserves.insert(row.get(0)?, [row.get(1)?, row.get(2)?]);
        }
        let mut hive_rows = db.prepare("SELECT system,data FROM hives")?;
        let mut rows = hive_rows.query([])?;
        while let Some(row) = rows.next()? {
            g.hives.sites.insert(
                row.get(0)?,
                serde_json::from_str(&row.get::<_, String>(1)?)?,
            );
        }
        let mut depots = db.prepare("SELECT system,data FROM fuel_depots")?;
        let mut rows = depots.query([])?;
        while let Some(row) = rows.next()? {
            g.depots.insert(
                row.get(0)?,
                serde_json::from_str(&row.get::<_, String>(1)?)?,
            );
        }
        let mut books = db.prepare("SELECT station,data FROM exchanges")?;
        let mut rows = books.query([])?;
        while let Some(row) = rows.next()? {
            let book = match row.get_ref(1)? {
                rusqlite::types::ValueRef::Blob(bytes) => {
                    let header = bytes.get(..4).context("truncated exchange header")?;
                    let len = u32::from_le_bytes(header.try_into()?) as usize;
                    ensure!((1..=MAX_BOOK).contains(&len), "invalid exchange size");
                    let packet = lz4_flex::decompress_size_prepended(bytes)?;
                    ensure!(packet.len() == len, "incomplete exchange");
                    crate::frontier::Exchange::from_storage_packet(&packet)?
                }
                value => serde_json::from_str(value.as_str()?)?,
            };
            g.exchanges.insert(row.get(0)?, book);
        }
        let mut accounts = db.prepare("SELECT station,pilot,data FROM station_accounts")?;
        let mut rows = accounts.query([])?;
        while let Some(row) = rows.next()? {
            let book = g
                .exchanges
                .get_mut(row.get_ref(0)?.as_str()?)
                .context("missing account station")?;
            let account = serde_json::from_value(wire::decode(row.get_ref(2)?.as_blob()?)?)?;
            ensure!(
                book.accounts
                    .insert(usize::try_from(row.get::<_, i64>(1)?)?, account)
                    .is_none(),
                "duplicate station account"
            );
            book.separate_accounts = true;
        }
        g.jobs = load_jobs(db)?;
    }
    w.initialize_frontier();
    w.validate_frontier()?;
    let mut cargo = db.prepare("SELECT location,items FROM space_cargo")?;
    let mut rows = cargo.query([])?;
    while let Some(row) = rows.next()? {
        let (system, place, source): (u32, crate::Place, crate::frontier::Source) =
            serde_json::from_str(&row.get::<_, String>(0)?)?;
        let items: BTreeMap<String, u64> = serde_json::from_str(&row.get::<_, String>(1)?)?;
        let rules = w
            .catalog
            .frontier
            .as_ref()
            .context("cargo without frontier")?;
        let g = w.industry.frontier.as_mut().unwrap();
        ensure!(
            system < rules.systems
                && rules.present(system, place, g)
                && !items.is_empty()
                && items.iter().all(|(k, n)| *n > 0
                    && k != "fuel"
                    && (w.catalog.items.contains_key(k) || rules.goods.contains_key(k))),
            "invalid space cargo"
        );
        ensure!(
            g.containers
                .entry(system)
                .or_default()
                .insert((place, source), items)
                .is_none(),
            "duplicate space cargo"
        );
    }
    w.audit_goods()?;
    Ok((w, cursor))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_station_books_reopen_and_reject_invalid_lengths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("books.db");
        let s = Store::open(&path)?;
        let expected = s.state();
        let book: String = s.db.query_row(
            "SELECT data FROM exchanges WHERE station='0/Port'",
            [],
            |row| row.get(0),
        )?;
        let mut book: crate::frontier::Exchange = serde_json::from_str(&book)?;
        s.db.execute(
            "UPDATE exchanges SET data=? WHERE station='0/Port'",
            [lz4_flex::compress_prepend_size(&book.storage_packet()?)],
        )?;
        drop(s);
        let s = Store::open(&path)?;
        assert_eq!(s.state(), expected);
        s.db.execute(
            "UPDATE exchanges SET data=x'ffffffff' WHERE station='0/Port'",
            [],
        )?;
        drop(s);
        assert!(Store::open(&path).is_err());
        Ok(())
    }

    #[test]
    fn deadline_fifo_preserves_mixed_jobs_and_rejects_truncation() -> Result<()> {
        use crate::frontier::Job;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("deadline.db");
        let mut s = Store::open(&path)?;
        let at = 1_234_567_u64;
        let station = || "0/Port".to_owned();
        let industry = &mut s.world.industry;
        for job in [
            Job::Produce {
                station: station(),
                pilot: 0,
                recipe: "refine".into(),
            },
            Job::Review { station: station() },
            Job::Freight {
                station: station(),
                item: "plate".into(),
                units: 30,
            },
            Job::Supply {
                station: station(),
                recipe: "refine".into(),
            },
            Job::Renew,
            Job::Hive(999),
        ] {
            let g = industry.frontier.as_mut().unwrap();
            g.jobs.entry(at).or_default().push_back(job);
            g.dirty_jobs.insert(at);
            let tx = s.db.transaction()?;
            checkpoint_industry(&tx, industry, false)?;
            tx.commit()?;
        }
        let expected = serde_json::to_value(&industry.frontier.as_ref().unwrap().jobs[&at])?;
        drop(s);
        let db = Connection::open(&path)?;
        assert_eq!(serde_json::to_value(&load_jobs(&db)?[&at])?, expected);
        db.execute(
            "UPDATE production_jobs SET data=substr(data,1,length(data)-1) WHERE at_ms=?",
            [i64::try_from(at)?],
        )?;
        assert!(load_jobs(&db).is_err());
        Ok(())
    }

    // Run on an idle filesystem with --release --ignored --nocapture.
    // Keep the comparison independent of transport timing and checkpoint resets.
    #[test]
    #[ignore]
    fn production_deadline_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("jobs.db");
        let mut store = Store::open(&path)?;
        let db = &mut store.db;
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA wal_autocheckpoint=0;")?;
        let industry = &mut store.world.industry;
        let start = std::time::Instant::now();
        // Two arrivals per deadline, eight deadlines per group. The second
        // arrival appends to a saved bucket. Keep up to 512 deadlines live.
        for tick in 0..=689_u64 {
            let g = industry.frontier.as_mut().unwrap();
            for slot in 0..8 {
                for age in [0, 1, 64] {
                    let Some(group) = tick.checked_sub(age).filter(|n| *n < 625) else {
                        continue;
                    };
                    let at = 1_000_000 + group * 8 + slot;
                    if age == 64 {
                        assert_eq!(g.jobs.remove(&at).unwrap().len(), 2);
                    } else {
                        g.jobs
                            .entry(at)
                            .or_default()
                            .push_back(crate::frontier::Job::Produce {
                                station: format!("{}/Port", slot % 2),
                                pilot: ((group * 8 + slot) * 2 + age) as usize,
                                recipe: "refine".into(),
                            });
                    }
                    g.dirty_jobs.insert(at);
                }
            }
            let tx = db.transaction()?;
            checkpoint_industry(&tx, industry, false)?;
            tx.commit()?;
        }
        let elapsed = start.elapsed();
        let wal = std::fs::metadata(path.with_extension("db-wal"))?.len();
        let frames = (wal - 32) / (PAGE_SIZE as u64 + 24);
        println!(
            "10000 jobs, 5000 deadlines, 690 commits, {frames} WAL frames, {wal} bytes, {elapsed:?}"
        );
        let state = store.state();
        drop(store);
        assert_eq!(Store::open(&path)?.state(), state);
        Ok(())
    }
}
