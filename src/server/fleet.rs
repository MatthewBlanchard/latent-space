//! Authenticated Org sessions. Only the benchmark fixture has a control key.
use super::*;
use agentic_space::store::CommittedResult;
use futures_util::SinkExt;
use sha2::{Digest, Sha256};

use std::collections::{BTreeMap, VecDeque};

mod market;

// Opt-in desktop link only. Ordinary fleet sockets keep their existing wire format.
pub(super) const REPLY: u8 = 7;
pub(super) const REFRESH: u8 = 8;
pub(super) const CHART_CURRENT: u8 = 9;

// Ordinary blocks are self-contained. An opted-in socket can also refer to
// one of the preceding 1024 public or 256 private records in the same feed on this connection.
// Tags 0 and 1 already identify uncompressed market records.
fn pack(tag: u8, data: &[u8]) -> Option<Vec<u8>> {
    compress(tag, data, &[])
}
fn compress(tag: u8, data: &[u8], dictionary: &[u8]) -> Option<Vec<u8>> {
    if !(128..=1_048_576).contains(&data.len()) {
        return None;
    }
    let mut out = Vec::with_capacity(5 + lz4_flex::block::get_maximum_output_size(data.len()));
    out.push(tag);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.resize(out.capacity(), 0);
    let n = if dictionary.is_empty() {
        lz4_flex::block::compress_into(data, &mut out[5..])
    } else {
        lz4_flex::block::compress_into_with_dict(data, &mut out[5..], dictionary)
    }
    .ok()?;
    if n + 5 >= data.len() {
        return None;
    }
    out.truncate(n + 5);
    Some(out)
}

// Same-width updates often change only the version, timestamp and stock.
// One little-endian word holds a 13-bit offset and a run of 1..=8 bytes.
// Stop early on denser edits and let LZ4 handle shifts and repeated bytes.
fn sparse(tag: u8, data: &[u8], basis: &[u8]) -> Option<Vec<u8>> {
    if data.len() != basis.len() || data.len() > 8192 {
        return None;
    }
    let mut out = Vec::with_capacity(32);
    out.push(tag + 2);
    let mut pos = 0;
    while pos < data.len() {
        if data[pos] == basis[pos] {
            pos += 1;
            continue;
        }
        let start = pos;
        pos += 1;
        while pos < data.len() && pos - start < 8 && data[pos] != basis[pos] {
            pos += 1;
        }
        if out.len() + 2 + pos - start > 32 {
            return None;
        }
        let header = start | ((pos - start - 1) << 13);
        out.extend_from_slice(&(header as u16).to_le_bytes());
        out.extend_from_slice(&data[start..pos]);
    }
    Some(out)
}

fn finish(data: Vec<u8>) -> Vec<u8> {
    let tag = if data[0] == wire::PACKET { 2 } else { 3 };
    pack(tag, &data).unwrap_or(data)
}

fn batch(frames: &[Bytes], size: usize) -> Bytes {
    let mut bytes = Vec::with_capacity(size + 1 + 3 * frames.len());
    bytes.push(wire::BATCH);
    for frame in frames {
        wire::number(&mut bytes, frame.len() as u64);
        bytes.extend_from_slice(frame);
    }
    bytes.into()
}

async fn send(socket: &mut WebSocket, frames: &[Bytes], private: bool) -> Result<()> {
    let mut start = 0;
    while start < frames.len() {
        let mut end = start + 1;
        let mut size = frames[start].len();
        while end < frames.len() && size + frames[end].len() < 65536 {
            size += frames[end].len();
            end += 1;
        }
        let bytes: Bytes = if end == start + 1 {
            frames[start].clone()
        } else {
            batch(&frames[start..end], size)
        };
        // A private replay can begin at any record. Compress the selected
        // records together once, keeping different Orgs in separate blocks.
        let bytes = if private && matches!(bytes[0], wire::BATCH | wire::PACKET) {
            pack(2, &bytes).map(Bytes::from).unwrap_or(bytes)
        } else {
            bytes
        };
        socket.feed(Message::Binary(bytes)).await?;
        start = end;
    }
    socket.flush().await?;
    Ok(())
}

struct Delivery {
    full: Bytes,
    relative: Option<(usize, Bytes)>,
}
impl Delivery {
    fn select(&self, baseline: usize) -> Bytes {
        match &self.relative {
            Some((base, bytes)) if *base > baseline => bytes.clone(),
            _ => self.full.clone(),
        }
    }
}

#[derive(Default)]
struct Log {
    public_snapshot: Option<Bytes>,
    // Last public range, shared across subscribers with the same replay cursor.
    public_batch: Option<(usize, usize, Bytes)>,
    version: usize,
    latest: BTreeMap<String, Bytes>,
    accounts: BTreeMap<String, BTreeMap<usize, Bytes>>,
    stations: Option<Value>,
    history: VecDeque<Delivery>,
    // Only hot keys have a basis. Evict with the version ring, independent
    // of how many systems an Org has explored.
    bases: BTreeMap<String, (usize, Bytes)>,
    slots: BTreeMap<usize, String>,
}

fn header(feed: &str, version: usize, snapshot: bool, capacity: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(capacity);
    out.push(wire::PACKET);
    wire::object(&mut out, if snapshot { 3 } else { 4 });
    wire::key(&mut out, "feed");
    out.push(6);
    wire::string(&mut out, feed);
    wire::key(&mut out, "version");
    wire::write(&mut out, &Value::from(version));
    out
}
fn delta(feed: &str, version: usize, key: &str, value: &[u8]) -> Vec<u8> {
    let mut out = header(feed, version, false, 24 + key.len() + value.len());
    wire::key(&mut out, "key");
    out.push(6);
    wire::string(&mut out, key);
    wire::key(&mut out, "value");
    out.extend_from_slice(value);
    out
}
fn body(v: &Value) -> Bytes {
    let mut out = Vec::new();
    wire::write(&mut out, v);
    out.into()
}
impl Log {
    fn remember(&mut self, key: String, value: Bytes) {
        if let Some((station, id)) = key
            .strip_prefix("account/")
            .and_then(|k| k.rsplit_once('/'))
            && let Ok(pilot) = id.parse::<usize>()
            && pilot.to_string() == id
        {
            self.accounts
                .entry(station.to_owned())
                .or_default()
                .insert(pilot, value);
        } else {
            self.latest.insert(key, value);
        }
    }

    fn append(&mut self, key: String, latest: Bytes, frame: Vec<u8>, public: bool) {
        let window = if public { 1024 } else { 256 };
        let slot = self.version % window;
        let mut relative = None;
        let frame: Bytes = frame.into();
        let full = if public {
            pack(if frame[0] == wire::PACKET { 2 } else { 3 }, &frame)
                .map(Bytes::from)
                .unwrap_or_else(|| frame.clone())
        } else {
            frame.clone()
        };
        let eligible = if public {
            key.starts_with("industry/")
        } else {
            key.starts_with("intel/")
        };
        if eligible && frame.len() <= 8192 {
            let tag = if public { 10 } else { 11 };
            if let Some((version, basis)) = self.bases.get(&key)
                && self.version - version <= window
                && let Some(mut bytes) =
                    sparse(tag, &frame, basis).or_else(|| compress(tag, &frame, basis))
                && bytes.len() + 1 + usize::from(public) < full.len()
            {
                bytes.push(*version as u8);
                if public {
                    bytes.push(((version % window) >> 8) as u8);
                }
                // Do not retain the compressor's worst-case allocation for each replay entry.
                relative = Some((*version, bytes.into_boxed_slice().into()));
            }
            if let Some(old) = self.slots.insert(slot, key.clone()) {
                self.bases.remove(&old);
            }
            if let Some((previous, _)) = self.bases.insert(key.clone(), (self.version, frame)) {
                self.slots.remove(&(previous % window));
            }
        }
        self.remember(key, latest);
        self.public_batch = None;
        self.history.push_back(Delivery { full, relative });
        if self.history.len() > 1024 {
            self.history.pop_front();
        }
    }
    fn replay(&mut self, after: usize, baseline: usize, public: bool) -> Vec<Bytes> {
        if let Some((cursor, oldest, packet)) = &self.public_batch
            && *cursor == after
            && baseline < *oldest
        {
            return vec![packet.clone()];
        }
        let count = self.version - after;
        let entries = self.history.iter().skip(self.history.len() - count);
        let frames: Vec<_> = entries.clone().map(|e| e.select(baseline)).collect();
        if public && count > 1 && baseline != usize::MAX {
            // Cache only a single bounded batch with every available delta.
            // A late reader without a required basis gets independent records.
            let oldest = entries
                .filter_map(|e| e.relative.as_ref().map(|r| r.0))
                .min()
                .unwrap_or(usize::MAX);
            let size = frames.iter().map(Bytes::len).sum::<usize>();
            if baseline < oldest && size < 65536 {
                let raw = batch(&frames, size);
                let packet = pack(2, &raw).map(Bytes::from).unwrap_or(raw);
                self.public_batch = Some((after, oldest, packet.clone()));
                return vec![packet];
            }
        }
        frames
    }
    fn snapshot(&mut self, feed: &str, grouped: bool) -> Bytes {
        if let Some(frame) = &self.public_snapshot {
            return frame.clone();
        }
        let mut out = header(feed, self.version, true, 64);
        wire::key(&mut out, "snapshot");
        let grouped = grouped && feed == "org" && !self.accounts.is_empty();
        let extra = if grouped {
            1
        } else {
            self.accounts.values().map(BTreeMap::len).sum()
        };
        wire::object(&mut out, self.latest.len() + extra);
        if grouped {
            wire::key(&mut out, "account_groups");
            wire::object(&mut out, self.accounts.len());
        }
        for (station, accounts) in &self.accounts {
            if grouped {
                wire::key(&mut out, station);
                out.push(8); // Array of alternating pilot ID gaps and full account values.
                wire::number(&mut out, (2 * accounts.len()) as u64);
            }
            let mut previous = 0;
            for (&id, value) in accounts {
                if grouped {
                    wire::write(&mut out, &json!(id - previous));
                    previous = id;
                } else {
                    wire::key(&mut out, &format!("account/{station}/{id}"));
                }
                out.extend_from_slice(value);
            }
        }
        for (k, v) in &self.latest {
            wire::key(&mut out, k);
            out.extend_from_slice(v);
        }
        let frame: Bytes = finish(out).into_boxed_slice().into();
        if feed == "public" {
            self.public_snapshot = Some(frame.clone());
        }
        frame
    }
}

type Change = (String, Value);
struct Feed {
    name: &'static str,
    replay_limit: usize,
    log: Mutex<Log>,
    changed: watch::Sender<bool>,
}

impl Feed {
    fn new(name: &'static str, replay_limit: usize) -> Self {
        Self {
            name,
            replay_limit,
            log: Mutex::default(),
            changed: watch::channel(false).0,
        }
    }
    fn publish(&self, changes: impl Iterator<Item = Change>) {
        self.publish_updates(changes.map(|change| (change, None)));
    }
    fn publish_updates(&self, changes: impl Iterator<Item = (Change, Option<Value>)>) {
        let mut log = self.log.lock().unwrap();
        let mut market_only = self.name == "public";
        for ((key, value), patch) in changes {
            let latest = body(&value);
            let overlay = if self.name == "public" && key == "stations" {
                let changes = log
                    .stations
                    .as_ref()
                    .map(|old| agentic_space::station::changes(old, &value));
                log.stations = Some(value.clone());
                changes
            } else {
                patch
            };
            log.public_snapshot = None;
            log.version += 1;
            let market =
                self.name == "public" && key.starts_with("book/") && key.matches('/').count() == 2;
            market_only &= market;
            let frame = if market {
                market::encode(log.version, &key, overlay.as_ref().unwrap_or(&value))
            } else {
                None
            }
            .unwrap_or_else(|| {
                let patch = overlay.as_ref().map(body);
                delta(
                    self.name,
                    log.version,
                    &key,
                    patch.as_deref().unwrap_or(&latest),
                )
            });
            log.append(key, latest, frame, self.name == "public");
        }
        drop(log);
        self.changed.send_replace(market_only);
    }
    async fn sync(
        &self,
        socket: &mut WebSocket,
        after: &mut Option<usize>,
        reconnect: bool,
        baseline: &mut usize,
        grouped: bool,
    ) -> Result<()> {
        let frames: Vec<Bytes> = {
            let mut log = self.log.lock().unwrap();
            let available = if reconnect {
                log.history.len().min(self.replay_limit)
            } else {
                log.history.len()
            };
            let frames = match *after {
                Some(v) if (log.version - available..=log.version).contains(&v) => {
                    log.replay(v, *baseline, self.name == "public")
                }
                _ => {
                    *baseline = (*baseline).max(log.version);
                    vec![log.snapshot(self.name, grouped)]
                }
            };
            *after = Some(log.version);
            frames
        };
        send(socket, &frames, self.name == "org").await
    }
}

pub(super) struct Hub {
    // Only restored and committed pilot records can grant control. The fixture's
    // synthetic feed cannot affect this index. Ownership is immutable.
    owners: std::sync::RwLock<Vec<usize>>,
    generation: String,
    keys: Vec<[u8; 32]>,
    #[cfg(feature = "steam-server")]
    steam: Option<steam::Verifier>,
    public: Feed,
    orgs: Vec<Feed>,
}
impl Hub {
    #[cfg(feature = "fleet-bench")]
    pub(super) fn fixture(raw: &str) -> Result<Arc<Self>> {
        let keys: Vec<String> = serde_json::from_str(raw)?;
        ensure!(keys.len() == 101 && keys.iter().all(|k| !k.is_empty()));
        Self::new(
            keys.iter()
                .map(|k| Sha256::digest(k.as_bytes()).into())
                .collect(),
        )
    }
    #[cfg(feature = "steam-server")]
    pub(super) fn steam(verifier: steam::Verifier) -> Result<Arc<Self>> {
        let mut hub = Self::new(Vec::new())?;
        Arc::get_mut(&mut hub).unwrap().steam = Some(verifier);
        Ok(hub)
    }
    pub(super) fn new(keys: Vec<[u8; 32]>) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            keys,
            #[cfg(feature = "steam-server")]
            steam: None,
            generation: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
                .to_string(),
            owners: Default::default(),
            public: Feed::new("public", 16),
            orgs: (0..100).map(|_| Feed::new("org", 1024)).collect(),
        }))
    }
    pub(super) fn restore_travel(&self, store: &Store) -> Result<()> {
        let mut log = self.public.log.lock().unwrap();
        log.public_snapshot = None;
        log.latest.insert(
            "facility_definitions".into(),
            body(&store.facility_definitions()),
        );
        let stations = store.stations();
        log.latest.insert("stations".into(), body(&stations));
        log.stations = Some(stations);
        log.latest
            .insert("travel".into(), body(&json!(store.travel())));
        log.latest
            .insert("refueling".into(), body(&store.refueling()));
        Ok(())
    }
    fn owns(&self, org: usize, mut pilots: impl Iterator<Item = usize>) -> bool {
        let owners = self.owners.read().unwrap();
        pilots.all(|id| owners.get(id) == Some(&org))
    }
    fn register(&self, org: usize, key: &str) {
        if let Some(id) = key.strip_prefix("pilot/") {
            let id: usize = id.parse().unwrap();
            let mut owners = self.owners.write().unwrap();
            if id == owners.len() {
                owners.push(org);
            } else {
                assert_eq!(owners[id], org);
            }
        }
    }
    pub(super) fn restore_fleet(&self, store: &Store) -> Result<()> {
        store.restore_fleet(|org, key, value| self.restore(org, key, value))?;
        store.restore_accounts(|org, station, id, body| {
            self.orgs[org]
                .log
                .lock()
                .unwrap()
                .accounts
                .entry(station.to_owned())
                .or_default()
                .insert(id, body);
        })
    }
    pub(super) fn restore(&self, org: usize, key: String, value: Value) {
        self.register(org, &key);
        self.orgs[org]
            .log
            .lock()
            .unwrap()
            .remember(key, body(&value));
    }
    pub(super) fn exchange(
        &self,
        mut updates: Vec<agentic_space::store::ExchangeUpdate>,
        mut intel: Vec<agentic_space::store::SensorUpdate>,
    ) {
        // An Org can observe many systems. Preserve every frame and its order
        // within the feed, but wake the socket only once per committed group.
        intel.sort_by_key(|event| event.0);
        let mut sensors = intel.into_iter().peekable();
        while let Some(&(org, _, _)) = sensors.peek() {
            let feed = &self.orgs[org];
            let mut log = feed.log.lock().unwrap();
            while let Some((_, system, body)) = sensors.next_if(|e| e.0 == org) {
                let key = format!("intel/{system}");
                log.version += 1;
                let frame = delta("org", log.version, &key, &body);
                log.append(key, body, frame, false);
            }
            drop(log);
            feed.changed.send_replace(false);
        }
        // One lock and one wake per affected feed, preserving commit order.
        updates.sort_by_key(|event| event.0);
        let mut iter = updates.into_iter().peekable();
        while let Some(event) = iter.peek() {
            let org = event.0;
            let feed = org.map_or(&self.public, |i| &self.orgs[i]);
            feed.publish_updates(
                std::iter::from_fn(|| iter.next_if(|e| e.0 == org))
                    .map(|(_, key, value, delta)| ((key, value), delta)),
            );
        }
    }
    pub(super) fn stations(&self, state: Value) {
        self.public
            .publish(std::iter::once(("stations".into(), state)));
    }
    pub(super) fn results(&self, events: &mut Vec<CommittedResult>) {
        // Process recruits in global creation order before regrouping by Org.
        for (_, _, update, org) in events.iter() {
            if let Some((key, _)) = update {
                self.register(*org, key);
            }
        }
        // Preserve each Org's commit order, wake each interested session once.
        events.sort_by_key(|event| event.3);
        let mut iter = events.drain(..).peekable();
        while let Some(event) = iter.peek() {
            let org = event.3;
            let feed = &self.orgs[org];
            let mut log = feed.log.lock().unwrap();
            while let Some((p, packet, secondary, _)) = iter.next_if(|e| e.3 == org) {
                if let Some((k, v)) = secondary {
                    log.latest.insert(k, body(&v));
                }
                let key = format!("pilot/{p}");
                log.version += 1;
                let frame = delta("org", log.version, &key, &packet[1..]);
                log.append(key, Bytes::from(packet).slice(1..), frame, false);
            }
            drop(log);
            feed.changed.send_replace(false);
        }
    }
}
pub(super) fn router(app: App, hub: Arc<Hub>) -> Router {
    Router::new().route(
        "/ws",
        get(move |ws: WebSocketUpgrade| async move {
            ws.read_buffer_size(8192)
                .max_message_size(65536)
                .on_upgrade(move |socket| async move {
                    if let Err(err) = session(socket, app, hub).await {
                        eprintln!("fleet: {err:#}");
                    }
                })
        }),
    )
}

async fn session(mut socket: WebSocket, app: App, hub: Arc<Hub>) -> Result<()> {
    let Some(Ok(Message::Binary(bytes))) =
        tokio::time::timeout(Duration::from_secs(10), socket.recv()).await?
    else {
        return Ok(());
    };
    let hello: Value = wire::decode(&bytes)?;
    let account = hello["token"].as_str().and_then(|token| {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        hub.keys.iter().position(|k| *k == digest)
    });
    #[cfg(feature = "steam-server")]
    let account = if let Some(verifier) = &hub.steam {
        verifier.authenticate(&app, &hello).await
    } else {
        account
    };
    let Some(index) = account else {
        socket
            .send(Message::Binary(
                wire::encode(&json!({"error":"unauthorized"})).into(),
            ))
            .await?;
        return Ok(());
    };
    #[cfg(feature = "fleet-bench")]
    if index == 100 {
        socket
            .send(Message::Binary(wire::encode(&json!({})).into()))
            .await?;
        while let Some(Ok(Message::Binary(bytes))) = socket.recv().await {
            let mut m: Value = wire::decode(&bytes)?;
            let feed = match m["org"].as_u64() {
                Some(i) => hub
                    .orgs
                    .get(i as usize)
                    .ok_or_else(|| anyhow::anyhow!("invalid org"))?,
                None => &hub.public,
            };
            feed.publish(std::iter::once((
                m["key"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("missing key"))?
                    .into(),
                m["value"].take(),
            )));
        }
        return Ok(());
    }
    let shared = hello["bridge_v1"] == true;
    if let Some(key) = hello["chart_v1"].as_str() {
        if let Some(asset) = app.access(|s| Ok(s.chart(key)))? {
            socket.send(Message::Binary(asset)).await?;
        } else if shared {
            socket
                .send(Message::Binary(vec![CHART_CURRENT].into()))
                .await?;
        }
    }
    let org = &hub.orgs[index];
    let mut public_rx = hub.public.changed.subscribe();
    let mut org_rx = org.changed.subscribe();
    let mut public_pos: Option<usize> = serde_json::from_value(hello["public"].clone())?;
    let mut org_pos: Option<usize> = serde_json::from_value(hello["org"].clone())?;
    if hello["generation"].as_str() != Some(&hub.generation) {
        public_pos = None;
        org_pos = None;
    }
    let batch_books = std::env::var_os("AGENTIC_BATCH_BOOKS").is_some();
    // Replay always starts independently. A snapshot also resets the basis.
    let grouped = hello["account_groups"] == true && !shared;
    let relative = hello["relative_v2"] == true && !shared;
    let mut public_base = if relative {
        public_pos.unwrap_or(0)
    } else {
        usize::MAX
    };
    let mut org_base = if relative {
        org_pos.unwrap_or(0)
    } else {
        usize::MAX
    };
    hub.public
        .sync(&mut socket, &mut public_pos, true, &mut public_base, false)
        .await?;
    org.sync(&mut socket, &mut org_pos, true, &mut org_base, grouped)
        .await?;
    let mut ready = json!({"ready":true,"orgId":index,"generation":hub.generation});
    let compact = !shared && hello["plans_v1"] == true;
    let plan_ids = compact && hello["plans_v2"] == true;
    if plan_ids {
        ready["plans_v2"] = true.into();
    }
    if compact {
        ready["plans_v1"] = true.into();
    }
    if shared {
        ready["bridge_v1"] = app.access(|s| Ok(Value::from(s.chart_version())))?;
    }
    socket
        .send(Message::Binary(wire::encode(&ready).into()))
        .await?;
    #[derive(Deserialize)]
    #[serde(untagged, deny_unknown_fields)]
    enum RunIds {
        Shared(String),
        Individual(Vec<String>),
    }
    #[derive(Deserialize)]
    #[serde(untagged, deny_unknown_fields)]
    enum Request {
        Queue {
            batches: Vec<Batch>,
        },
        Runs {
            runs: Vec<(Vec<agentic_space::Action>, usize, u8, RunIds)>,
        },
        Inspect {
            inspect: usize,
        },
        Edit {
            edit: agentic_space::store::Edit,
        },
    }
    #[cfg(feature = "admission-timing")]
    let trace = std::env::var("AGENTIC_BENCH_TIMING").as_deref() == Ok("1");
    let mut flush = None;
    loop {
        tokio::select! {
            _=public_rx.changed(), if flush.is_none() => {
                let market = *public_rx.borrow_and_update();
                if batch_books && market {
                    flush = Some(tokio::time::Instant::now() + Duration::from_millis(25));
                } else {
                    hub.public.sync(&mut socket,&mut public_pos,false,&mut public_base, false).await?;
                }
            }
            _=async { tokio::time::sleep_until(flush.unwrap()).await }, if flush.is_some() => {
                flush = None;
                public_rx.borrow_and_update();
                hub.public.sync(&mut socket,&mut public_pos,false,&mut public_base, false).await?;
            }
            _=org_rx.changed()=>org.sync(&mut socket,&mut org_pos,false,&mut org_base, grouped).await?,
            message=socket.recv()=>{
                let Some(Ok(Message::Binary(bytes)))=message else {return Ok(())};
                #[cfg(feature = "admission-timing")]
                let started = Instant::now();
                if shared && bytes.as_ref() == [REFRESH] {
                    // A late local subscriber needs a new baseline. Leave the
                    // live cursors untouched so current observers miss nothing.
                    socket.send(Message::Binary(vec![REFRESH].into())).await?;
                    hub.public.sync(&mut socket, &mut None, true, &mut public_base, false).await?;
                    org.sync(&mut socket, &mut None, true, &mut org_base, grouped).await?;
                    continue;
                }
                let request = serde_json::from_value::<Request>(wire::decode(&bytes)?);
                let request = match request {
                    Ok(Request::Runs { runs }) if compact && bytes.len() <= 65536
                        && runs.iter().map(|r|usize::from(r.2)).sum::<usize>() <= 100
                        && runs.iter().all(|(actions, start, count, ids)| *count>0
                            && match ids { RunIds::Shared(_) => true, RunIds::Individual(v) => plan_ids && v.len() == usize::from(*count) }
                            && actions.len()<=256 && start.checked_add(usize::from(*count)).is_some()) => {
                        let mut batches = Vec::new();
                        for (actions, first, count, ids) in runs {
                            let ids = match ids {
                                RunIds::Shared(id) => vec![id; usize::from(count)],
                                RunIds::Individual(ids) => ids,
                            };
                            for (offset, request_id) in ids.into_iter().enumerate() {
                                batches.push(Batch {pilot:first+offset, request_id, actions: actions.clone()});
                            }
                        }
                        Ok(Request::Queue { batches })
                    }
                    other => other,
                };
                #[cfg(feature = "admission-timing")]
                let first = match &request {
                    Ok(Request::Queue {batches}) if trace => batches.first().map(|b| b.pilot),
                    _ => None,
                };
                let reply=match request {
                    Ok(Request::Queue{batches}) if (1..=100).contains(&batches.len()) && hub.owns(index,batches.iter().map(|b|b.pilot))=>
                        {
                            let mut out=vec![wire::PACKET];
                            wire::object(&mut out,1);
                            wire::key(&mut out,"results");
                            encode_submissions(out,app.admit(batches).await?,compact,plan_ids)
                        },
                    Ok(Request::Inspect{inspect}) if hub.owns(index,std::iter::once(inspect))=>
                        wire::encode(&json!({"results":app.access(|s|Ok(s.inspect_queue(inspect)))?})),
                    Ok(Request::Edit{edit}) if hub.owns(index,std::iter::once(edit.pilot))=>
                        wire::encode(&json!({"results":app.edit(edit).await?})),
                    _=>wire::encode(&json!({"error":"invalid fleet batch"}))
                };
                let mut packet = finish(reply);
                if shared {
                    packet.insert(0, REPLY);
                }
                #[cfg(feature = "admission-timing")]
                let elapsed = started.elapsed();
                socket.send(Message::Binary(packet.into())).await?;
                #[cfg(feature = "admission-timing")]
                if let Some(pilot) = first {
                    eprintln!("SOCKET [{pilot},{}]", elapsed.as_micros());
                }
            }
        }
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    #[test]
    fn public_batch_checks_cursor_and_all_dictionary_bases() {
        let feed = Feed::new("public", 16);
        let publish = |n| {
            feed.publish(std::iter::once((
                "industry/7".into(),
                json!({"at":n,"rows":[1,2,3,4,5]}),
            )))
        };
        for n in 1..=3 {
            publish(n);
        }
        {
            let mut log = feed.log.lock().unwrap();
            let packet = log.replay(1, 0, true);
            assert_eq!(packet.len(), 1);
            assert_eq!(packet[0].as_ptr(), log.replay(1, 0, true)[0].as_ptr());
            // A new connection at version 1 needs a full record at 2.
            let late = log.replay(1, 1, true);
            assert_eq!(late.len(), 2);
            assert_eq!(late[0], log.history[1].full);
            assert_eq!(late[1][0], 12);
            assert_eq!(log.replay(2, 0, true)[0], late[1]);
            assert_eq!(log.replay(1, usize::MAX, true)[1], log.history[2].full);
        }
        publish(4);
        assert!(feed.log.lock().unwrap().public_batch.is_none());
    }

    #[test]
    fn sparse_runs_cover_the_last_byte_and_fall_back_for_dense_changes() {
        let basis = vec![0; 8192];
        let mut next = basis.clone();
        next[8184..].fill(1);
        let patch = sparse(11, &next, &basis).unwrap();
        assert_eq!(&patch[..3], &[13, 248, 255]);
        assert_eq!(&patch[3..], &[1; 8]);
        assert!(sparse(11, &next[..8191], &basis).is_none());
        next.fill(1);
        assert!(sparse(11, &next, &basis).is_none());
    }

    #[test]
    fn relative_delivery_requires_a_basis_on_this_connection() {
        for (public, key, tag) in [(true, "industry/7", 10), (false, "intel/7", 11)] {
            let mut log = Log::default();
            let feed = if public { "public" } else { "org" };
            let mut previous = Vec::new();
            let window = if public { 1024 } else { 256 };
            for version in [1, window + 1, 2 * window + 2] {
                log.version = version;
                let value = body(&json!({"at":version,"rows":(0..200).collect::<Vec<_>>()}));
                let frame = delta(feed, version, key, &value);
                log.append(key.into(), value, frame.clone(), public);
                let entry = log.history.back().unwrap();
                assert_eq!(entry.select(usize::MAX), entry.full);
                if version == window + 1 {
                    assert_eq!(entry.select(1), entry.full);
                    let block = entry.select(0);
                    assert_eq!(block[0], tag);
                    let end = block.len() - 1 - usize::from(public);
                    assert_eq!(block[end], 1);
                    assert_eq!(
                        lz4_flex::block::decompress_size_prepended_with_dict(
                            &block[1..end],
                            &previous
                        )
                        .unwrap(),
                        frame
                    );
                } else {
                    assert!(entry.relative.is_none());
                }
                previous = frame;
            }
        }
    }

    #[test]
    fn snapshots_are_shared_only_until_the_next_public_commit() {
        let f = Feed::new("public", 16);
        let publish = |n: u64| f.publish(std::iter::once(("station".into(), json!(n))));
        publish(u64::MAX);
        let old = {
            let mut log = f.log.lock().unwrap();
            assert!(log.public_snapshot.is_none());
            let a = log.snapshot("public", false);
            assert!(a.as_ptr() == log.snapshot("public", false).as_ptr());
            a
        };
        publish(1);
        let next = f.log.lock().unwrap().snapshot("public", false);
        assert!(old.as_ptr() != next.as_ptr());
        let read = |frame: &Bytes| {
            wire::decode(frame).unwrap()["snapshot"]["station"]
                .as_u64()
                .unwrap()
        };
        assert_eq!(read(&old), u64::MAX);
        assert_eq!(read(&next), 1);
        let mut private = Log::default();
        private.snapshot("org", false);
        assert!(private.public_snapshot.is_none());
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn snapshot_fanout() {
        use std::{hint::black_box, time::Instant};
        let mut log = Log::default();
        for i in 0..100 {
            let orders=(0..50).map(|j|json!({"item":"ore","price":250+j,"id":j,"units":i+1,"buy":true,"npc":false})).collect::<Vec<_>>();
            log.latest.insert(
                format!("book/{i}/Port"),
                body(&json!({"orders":orders,"history":[]})),
            );
        }
        for count in [0, 1, 100] {
            for cached in [false, true] {
                let start = Instant::now();
                let mut retained = 0;
                for version in 1..=5 {
                    log.version = version;
                    log.public_snapshot = None;
                    for _ in 0..count {
                        if !cached {
                            log.public_snapshot = None;
                        }
                        let frame = log.snapshot("public", false);
                        retained = frame.len();
                        black_box(frame.clone());
                    }
                }
                println!(
                    "clients={count} reuse={cached} wall_us={} frame_bytes={retained}",
                    start.elapsed().as_micros()
                );
            }
        }
    }
}
