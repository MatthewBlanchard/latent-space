use agentic_space::store::{Batch, COMMIT_LIMIT, EncodedSubmission, Store, Submission};
use agentic_space::wire;
use anyhow::{Result, ensure};
use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
    routing::get,
};
use axum::{body::Bytes, serve::ListenerExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::File,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, mpsc, oneshot, watch};

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) mod bridge;
#[cfg(steam_release)]
mod bridge_steam;
mod fleet;
#[cfg(feature = "steam-server")]
mod steam;
pub(crate) mod viewer;

type PendingEdit = (agentic_space::store::Edit, oneshot::Sender<Value>);
type Pending = (
    Vec<Batch>,
    oneshot::Sender<Vec<EncodedSubmission>>,
    tokio::time::Instant,
);

struct Server {
    store: Mutex<Store>,
    start: Instant,
    clock_rate: u64,
    offset: u64,
    changed: watch::Sender<i64>,
    wake: Notify,
    incoming: mpsc::Sender<Pending>,
    edits: mpsc::Sender<PendingEdit>,
}
type App = Arc<Server>;

// Let small shared-world refills share a commit across Orgs. A full fleet
// already has enough work to amortize a sync, so use its shorter window.
// Once half full, close after a short lull. A fixed cutoff can leave a
// trailing fleet blocked behind indexing thousands of accepted orders.
// The oldest enqueue time caps every wait, including a carried request.
fn admission_deadline(
    pilots: usize,
    first: tokio::time::Instant,
    last: tokio::time::Instant,
) -> tokio::time::Instant {
    let ms = Duration::from_millis;
    match pilots {
        0..=99 => first + ms(6),
        100..=199 => first + ms(3),
        200..=499 => first + ms(10),
        n if n < COMMIT_LIMIT / 2 => first + ms(21),
        _ => (last + ms(4)).clamp(first + ms(10), first + ms(28)),
    }
}

impl Server {
    fn now(&self) -> u64 {
        self.offset + (self.start.elapsed().as_micros() * u128::from(self.clock_rate) / 1000) as u64
    }
    fn access<T>(&self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        tokio::task::block_in_place(|| {
            let mut s = self.store.lock().expect("store lock");
            let before = s.cursor();
            let result = f(&mut s);
            if before != s.cursor() {
                self.changed.send_replace(s.cursor());
                self.wake.notify_one();
            }
            result
        })
    }
    // Local small submissions drain immediately. Full groups never wait.
    async fn admissions(&self, mut rx: mpsc::Receiver<Pending>, shared: bool) -> Result<()> {
        let mut batches = Vec::with_capacity(COMMIT_LIMIT);
        let mut replies = Vec::new();
        #[cfg(feature = "admission-timing")]
        let trace = std::env::var("AGENTIC_BENCH_TIMING").as_deref() == Ok("1");
        let mut carry = None;
        while let Some((first, reply, arrived)) = match carry.take() {
            Some(p) => Some(p),
            None => rx.recv().await,
        } {
            #[cfg(feature = "admission-timing")]
            let mut arrivals = vec![(first.first().map(|b| b.pilot), arrived)];
            replies.push((first.len(), reply));
            batches.extend(first);
            let mut last = arrived;
            // Time spent behind an earlier commit counts toward the batching window.
            loop {
                let deadline = admission_deadline(batches.len(), arrived, last);
                let (more, reply, received) = match rx.try_recv() {
                    Ok(pair) => pair,
                    Err(_)
                        if (shared || batches.len() >= 100)
                            && batches.len() < COMMIT_LIMIT
                            && tokio::time::Instant::now() < deadline =>
                    {
                        match tokio::time::timeout_at(deadline, rx.recv()).await {
                            Ok(Some(pair)) => pair,
                            _ => break,
                        }
                    }
                    _ => break,
                };
                // Keep a single queue_many request atomic even at the group boundary.
                if batches.len() + more.len() > COMMIT_LIMIT {
                    carry = Some((more, reply, received));
                    break;
                }
                #[cfg(feature = "admission-timing")]
                arrivals.push((more.first().map(|b| b.pilot), received));
                replies.push((more.len(), reply));
                batches.extend(more);
                last = last.max(received);
            }
            let result = self.access(|s| {
                #[cfg(feature = "admission-timing")]
                let start = {
                    agentic_space::store::take_commit_timing();
                    tokio::time::Instant::now()
                };
                let now = self.now();
                s.submit_with_receipts(now, &batches, |results| {
                    #[cfg(feature = "admission-timing")]
                    let elapsed = start.elapsed();
                    let mut results = results.into_iter();
                    for (count, reply) in replies.drain(..) {
                        let _ = reply.send(results.by_ref().take(count).collect());
                    }
                    #[cfg(feature = "admission-timing")]
                    if trace {
                        // Emit after waking the sockets. No tokens, request IDs or payloads.
                        let (count, commits) = agentic_space::store::take_commit_timing();
                        let waits: Vec<_> = arrivals
                            .iter()
                            .map(|&(pilot, queued)| {
                                (pilot, start.duration_since(queued).as_micros())
                            })
                            .collect();
                        eprintln!(
                            "ADMISSION {}",
                            json!([now, elapsed.as_micros(), count, commits.as_micros(), waits])
                        );
                    }
                })
            });
            if let Err(e) = result {
                if replies.is_empty() {
                    return Err(e);
                }
                replies.clear();
                eprintln!("queue transaction failed: {e:#}");
            }
            batches.clear();
        }
        Ok(())
    }
    async fn edit(&self, edit: agentic_space::store::Edit) -> Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.edits
            .send((edit, tx))
            .await
            .map_err(|_| anyhow::anyhow!("edit writer stopped"))?;
        Ok(rx.await?)
    }
    async fn write_edits(&self, mut rx: mpsc::Receiver<PendingEdit>) -> Result<()> {
        let mut ready = Vec::with_capacity(128);
        while rx.recv_many(&mut ready, 128).await != 0 {
            let (edits, waiters): (Vec<_>, Vec<_>) = ready.drain(..).unzip();
            match self.access(|s| s.edit_group(self.now(), &edits)) {
                Ok(results) => {
                    for (tx, result) in waiters.into_iter().zip(results) {
                        let _ = tx.send(result);
                    }
                }
                Err(e) => eprintln!("queue edit transaction failed: {e:#}"),
            }
        }
        Ok(())
    }
    async fn admit(&self, b: Vec<Batch>) -> Result<Vec<EncodedSubmission>> {
        let (tx, rx) = oneshot::channel();
        self.incoming
            .send((b, tx, tokio::time::Instant::now()))
            .await
            .map_err(|_| anyhow::anyhow!("admissions stopped"))?;
        Ok(rx.await?)
    }
    async fn maintain_receipts(&self) -> Result<()> {
        loop {
            let more = self.access(|s| s.expire_receipts())?;
            tokio::time::sleep(Duration::from_millis(if more { 25 } else { 1000 })).await;
        }
    }

    async fn drive(&self, shared: bool) -> Result<()> {
        let cadence_ms: u64 = 50;
        #[cfg(feature = "fleet-bench")]
        let cadence_ms = match std::env::var("AGENTIC_BENCH_CADENCE_MS").as_deref() {
            Ok("16") => 16,
            Ok("100") => 100,
            Ok("50") | Err(std::env::VarError::NotPresent) => cadence_ms,
            _ => anyhow::bail!("AGENTIC_BENCH_CADENCE_MS must be 16, 50 or 100"),
        };
        let mut timer_fired = true;
        loop {
            let due = self.access(|s| {
                // An admission or edit already caught up to its command time.
                // Notifications (including our own commits) only invalidate
                // the timer. Avoid a second write just for crossing a deadline
                // during fsync. Commands still catch up before applying orders.
                if timer_fired {
                    s.advance(self.now())?;
                }
                Ok(s.due())
            })?;
            timer_fired = false;
            if let Some(at) = due {
                // Align nearby fleet timers without advancing simulation early.
                // Admissions still catch up immediately and interrupt this sleep.
                let at = if shared && self.clock_rate == 1 {
                    at.checked_next_multiple_of(cadence_ms).unwrap_or(at)
                } else {
                    at
                };
                tokio::select! {
                _=self.wake.notified()=>{},
                _=tokio::time::sleep(Duration::from_millis(at.saturating_sub(self.now()).div_ceil(self.clock_rate)))=>{timer_fired = true}
                }
            } else {
                self.wake.notified().await;
            }
        }
    }
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    State {},
    InspectQueue { pilot: usize },
    EditQueue { edit: agentic_space::store::Edit },
    Catalog {},
    Star { system: u32 },
    Queue { batch: Batch },
    QueueMany { batches: Vec<Batch> },
    Subscribe { after: Option<i64> },
    Unsubscribe {},
}

fn error(id: Value, code: &str, message: &str) -> Vec<u8> {
    wire::encode(&json!({"type":"error","id":id,"code":code,"message":message}))
}

// Place already encoded durable values directly into a transport envelope.
fn envelope(kind: &str, id: Option<&Value>) -> Vec<u8> {
    let mut out = vec![wire::PACKET];
    wire::object(&mut out, 2 + usize::from(id.is_some()));
    wire::key(&mut out, "type");
    wire::write(&mut out, &Value::from(kind));
    if let Some(id) = id {
        wire::key(&mut out, "id");
        wire::write(&mut out, id);
    }
    wire::key(&mut out, "data");
    out
}
fn submissions(out: Vec<u8>, results: Vec<EncodedSubmission>) -> Vec<u8> {
    encode_submissions(out, results, false, false)
}
fn encode_submissions(
    mut out: Vec<u8>,
    results: Vec<EncodedSubmission>,
    compact: bool,
    plan_ids: bool,
) -> Vec<u8> {
    let mut previous = None;
    out.push(8);
    wire::number(&mut out, results.len() as u64);
    for result in &results {
        match result {
            Submission::Accepted(packet) => {
                let next = if compact {
                    wire::acceptance(packet)
                } else {
                    None
                };
                let prior = previous.take();
                previous = next;
                if let (Some(current), Some(last)) = (&previous, &prior)
                    && current.follows_except_request(last)
                {
                    if current.request == last.request {
                        out.push(0);
                        continue;
                    }
                    if plan_ids {
                        wire::object(&mut out, 1);
                        wire::key(&mut out, "accepted");
                        out.extend_from_slice(current.request);
                        continue;
                    }
                }
                wire::object(&mut out, 1);
                wire::key(&mut out, "accepted");
                if let (Some(current), Some(last)) = (&previous, &prior)
                    && current.actions == last.actions
                {
                    out.extend_from_slice(&packet[1..packet.len() - current.actions.len()]);
                    out.push(0);
                    continue;
                }
                out.extend_from_slice(&packet[1..]);
            }
            Submission::Conflict => wire::write(&mut out, &json!("conflict")),
            Submission::Invalid(reason) => wire::write(&mut out, &json!({"invalid":reason})),
        }
    }
    out
}

async fn handle<const WATCH: bool>(app: &Server, bytes: &[u8], cursor: &mut Option<i64>) -> Bytes {
    let Ok(frame) = wire::decode(bytes) else {
        return error(
            Value::Null,
            "invalid_packet",
            "expected a binary gameplay packet",
        )
        .into();
    };
    if let Some(key) = frame["chart"].as_str()
        && frame.as_object().is_some_and(|o| o.len() == 1)
    {
        return match app.access(|s| Ok(s.chart(key))) {
            Ok(Some(asset)) => asset,
            Ok(None) => wire::encode(&json!({"cached":true})).into(),
            Err(_) => error(Value::Null, "storage_error", "chart unavailable").into(),
        };
    }
    command::<WATCH>(app, frame, cursor).await.into()
}

async fn command<const WATCH: bool>(
    app: &Server,
    mut frame: Value,
    cursor: &mut Option<i64>,
) -> Vec<u8> {
    let id = frame
        .as_object_mut()
        .and_then(|o| o.remove("id"))
        .unwrap_or(Value::Null);
    if !id
        .as_str()
        .is_some_and(|v| !v.trim().is_empty() && v.len() <= 128)
    {
        return error(
            Value::Null,
            "invalid_id",
            "id must be a nonblank string of at most 128 bytes",
        );
    }

    let cmd = match serde_json::from_value::<Command>(frame) {
        Ok(c) => c,
        Err(e) => return error(id, "invalid_command", &e.to_string()),
    };
    if WATCH
        && matches!(
            cmd,
            Command::Queue { .. } | Command::QueueMany { .. } | Command::EditQueue { .. }
        )
    {
        return error(id, "read_only", "viewer cannot change queues");
    }
    let data = match cmd {
        Command::InspectQueue { pilot } => app.access(|s| Ok(s.inspect_queue(pilot))),
        Command::EditQueue { edit } => app.edit(edit).await,
        Command::State {} => app.access(|s| Ok(s.state())),
        Command::Star { system } => app.access(|s| Ok(s.star(system))),
        Command::Catalog {} => app.access(|s| Ok(s.catalog())),
        Command::QueueMany { batches } => {
            if !(1..=128).contains(&batches.len()) {
                return error(id, "invalid_batch", "send 1–128 batches");
            }
            match app.admit(batches).await {
                Ok(replies) => return submissions(envelope("reply", Some(&id)), replies),
                Err(e) => Err(e),
            }
        }
        Command::Queue { batch } => match app.admit(vec![batch]).await.map(|mut r| r.remove(0)) {
            Ok(Submission::Accepted(v)) => {
                let mut out = envelope("reply", Some(&id));
                out.extend_from_slice(&v[1..]);
                return out;
            }
            Ok(Submission::Invalid(
                msg @ ("receipt_expired" | "invalid_request_id" | "request_in_future"),
            )) => return error(id, msg, msg),
            Ok(Submission::Invalid(msg)) => return error(id, "invalid_batch", msg),
            Ok(Submission::Conflict) => {
                return error(
                    id,
                    "request_conflict",
                    "request_id already used for different actions",
                );
            }
            Err(e) => Err(e),
        },
        Command::Subscribe { after } => app.access(|s| {
            let start = after.unwrap_or(s.cursor());
            if !s.can_resume(start) {
                return Ok(Value::Null);
            }
            *cursor = Some(start);
            Ok(if after.is_some() {
                json!({"cursor":start})
            } else {
                s.state()
            })
        }),
        Command::Unsubscribe {} => {
            *cursor = None;
            Ok(json!({}))
        }
    };
    match data {
        Ok(Value::Null) => error(
            id,
            "invalid_cursor",
            "subscribe without after for a fresh snapshot",
        ),
        Ok(data) => {
            let mut out = envelope("reply", Some(&id));
            wire::write(&mut out, &data);
            out
        }
        Err(e) => {
            eprintln!("command: {e:#}");
            error(id, "storage_error", "retry with the same request_id")
        }
    }
}

// Each socket fetches one bounded page at a time. Sending never holds the store lock.
async fn next_event(rx: &mut watch::Receiver<i64>, cursor: Option<i64>) -> Option<i64> {
    let Some(after) = cursor else {
        return std::future::pending().await;
    };
    while *rx.borrow_and_update() <= after {
        rx.changed().await.ok()?;
    }
    Some(after + 1)
}

async fn session<const WATCH: bool>(mut socket: WebSocket, app: App) -> Result<()> {
    let mut page = std::collections::VecDeque::new();
    let mut rx = app.changed.subscribe();
    let mut cursor = None;
    loop {
        let frame = tokio::select! {
            message = socket.recv() => match message.transpose()? {
                Some(Message::Binary(bytes)) => {
                    let previous=cursor;
                    let reply=handle::<WATCH>(&app,&bytes,&mut cursor).await;
                    if cursor!=previous{page.clear();}
                    reply
                },
                Some(Message::Text(_)) => error(Value::Null, "binary_required", "use binary gameplay v1").into(),
                Some(Message::Close(_)) | None => break,
                _ => continue,
            },
            next = next_event(&mut rx, cursor) => {
                let Some(seq) = next else { break };
                if page.is_empty(){page=app.access(|s|s.replay_page(seq))?;}
                let packet = page.pop_front()
                    .ok_or_else(|| anyhow::anyhow!("missing event {seq}"))?;
                cursor = Some(seq);
                let mut out=envelope("event",None); out.extend_from_slice(&packet[1..]); Bytes::from(out)
            }
        };
        tokio::time::timeout(Duration::from_secs(15), socket.send(Message::Binary(frame)))
            .await??;
    }
    Ok(())
}

async fn upgrade<const WATCH: bool>(
    State(app): State<App>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, StatusCode> {
    // The prototype has no accounts. Block connections from unrelated websites.
    if let Some(origin) = headers.get("origin") {
        let uri = origin.to_str().ok().and_then(|s| s.parse::<Uri>().ok());
        if !matches!(
            uri.as_ref().and_then(Uri::host),
            Some("localhost" | "127.0.0.1" | "[::1]")
        ) {
            return Err(StatusCode::FORBIDDEN);
        }
    }
    Ok(ws
        .read_buffer_size(8192)
        .max_message_size(65536)
        .max_frame_size(65536)
        .on_upgrade(move |socket| async move {
            if let Err(e) = session::<WATCH>(socket, app).await {
                eprintln!("websocket: {e:#}");
            }
        }))
}
pub fn run(
    local_save: Option<String>,
    ready: Option<std::sync::mpsc::Sender<String>>,
) -> Result<()> {
    serve(local_save, ready, None, false)
}

// The starter owns stdin. Losing that pipe also ends practice if the
// controller launcher is killed. Drop the runtime before removing SQLite.
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub fn practice() -> Result<()> {
    let dir = tempfile::Builder::new()
        .prefix("latent-practice-")
        .tempdir()?;
    let path = dir
        .path()
        .join("practice.sqlite")
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("Invalid temporary path"))?;
    let (stop, closed) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = stop.send(());
    });
    serve(Some(path), None, Some(closed), false)?;
    Ok(dir.close()?)
}

pub fn drill(ready: Option<std::sync::mpsc::Sender<String>>) -> Result<()> {
    serve(None, ready, None, true)
}

fn serve(
    local_save: Option<String>,
    ready: Option<std::sync::mpsc::Sender<String>>,
    shutdown: Option<oneshot::Receiver<()>>,
    drill: bool,
) -> Result<()> {
    // Socket tasks fan out together on commit. Limit wakeup contention
    // with the writer and simulation pool, respecting an operator override.
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
        let available = std::thread::available_parallelism().map_or(1, usize::from);
        runtime.worker_threads(available.min(2));
    }
    runtime
        .enable_all()
        .build()?
        .block_on(serve_world(local_save, ready, shutdown, drill))
}

async fn serve_world(
    local_save: Option<String>,
    ready: Option<std::sync::mpsc::Sender<String>>,
    shutdown: Option<oneshot::Receiver<()>>,
    drill: bool,
) -> Result<()> {
    let practice = shutdown.is_some();
    let desktop = local_save.is_some();
    // A drill is always a new, disposable loopback world. Never modify a
    // regular save or enable training controls on a shared viewer.
    let temp = drill.then(tempfile::tempdir).transpose()?;
    let path = temp
        .as_ref()
        .map(|t| t.path().join("duel.sqlite").to_string_lossy().into_owned())
        .or(local_save)
        .unwrap_or_else(|| std::env::var("AGENTIC_DB").unwrap_or_else(|_| "agentic.sqlite".into()));
    let publisher = std::env::var_os("LATENT_STEAM_PUBLISHER_KEY").is_some();
    if publisher {
        ensure!(
            !desktop
                && std::env::var_os("AGENTIC_DB").is_some()
                && std::path::Path::new(&path).is_file(),
            "Steam service requires an existing Steam save"
        );
    }
    let lock = File::options()
        .create(true)
        .append(true)
        .open(format!("{path}.lock"))?;
    lock.try_lock()?;
    // Accelerate economic experiments without changing pinned gameplay timers.
    // Real-time latency and capacity runs always use rate 1.
    let clock_rate = match std::env::var_os("AGENTIC_BENCH_RATE") {
        None => 1,
        #[cfg(feature = "fleet-bench")]
        Some(value) => {
            let rate = value.to_string_lossy().parse::<u64>()?;
            ensure!((1..=1000).contains(&rate), "invalid benchmark clock rate");
            rate
        }
        #[cfg(not(feature = "fleet-bench"))]
        Some(_) => anyhow::bail!("AGENTIC_BENCH_RATE requires fleet-bench"),
    };
    if drill {
        ensure!(!publisher && std::env::var_os("AGENTIC_FIXTURE").is_none());
        drop(Store::open_world(&path, true)?);
        let db = rusqlite::Connection::open(&path)?;
        for id in 0..16 {
            if id >= 2 {
                db.execute(
                    "INSERT INTO pilots(id,data) SELECT ?,data FROM pilots WHERE id=0",
                    [id],
                )?;
            }
            db.execute("UPDATE pilots SET data=json_set(data,'$.profile.system',?1,'$.docked',json('false'),'$.ship',?2) WHERE id=?3",
                rusqlite::params![100 + id/2, if id%2==0 {"kestrel"} else {"atlas"},id])?;
        }
    }
    let mut db = Store::open_world(&path, desktop || drill)?;
    if drill {
        for id in 0..2 {
            let order = serde_json::from_value(json!({"Frontier":{"Maneuver":{
                "mode":"Orbit","target":1-id,"distance":4800
            }}}))?;
            ensure!(matches!(
                db.submit(
                    0,
                    Batch {
                        pilot: id,
                        request_id: agentic_space::store::request_id(format!("orbit-{id}")),
                        actions: vec![order]
                    }
                )?,
                Submission::Accepted(_)
            ));
        }
    }
    ensure!(
        !publisher || db.steam_app_id()?.is_some(),
        "Steam service requires a Steam save"
    );
    if desktop {
        ensure!(
            db.account_keys()?.is_none() && std::env::var_os("AGENTIC_FIXTURE").is_none(),
            "Use a local viewer save"
        );
    }
    let hub = if let Some(appid) = db.steam_app_id()? {
        ensure!(!desktop && std::env::var_os("AGENTIC_FIXTURE").is_none());
        #[cfg(not(feature = "steam-server"))]
        anyhow::bail!("Steam world {appid} requires the steam-server feature");
        #[cfg(feature = "steam-server")]
        {
            Some(fleet::Hub::steam(steam::Verifier::production(appid)?)?)
        }
    } else {
        match (db.account_keys()?, std::env::var_os("AGENTIC_FIXTURE")) {
            (Some(keys), None) => Some(fleet::Hub::new(keys)?),
            (None, None) => None,
            #[cfg(feature = "fleet-bench")]
            (None, Some(keys)) => Some(fleet::Hub::fixture(
                keys.to_str()
                    .ok_or_else(|| anyhow::anyhow!("invalid fixture"))?,
            )?),
            _ => anyhow::bail!("fixture requires fleet-bench and a sandbox save"),
        }
    };
    if hub.is_some() {
        db.enable_checkpoints()?;
    }
    let (incoming, rx) = mpsc::channel(1024);
    let (edits, edit_rx) = mpsc::channel(1024);
    let app = Arc::new(Server {
        incoming,
        edits,
        offset: db.now(),
        clock_rate,
        start: Instant::now(),
        changed: watch::channel(db.cursor()).0,
        store: Mutex::new(db),
        wake: Notify::new(),
    });
    let router = Router::new()
        .merge(viewer::routes())
        .route("/ws", get(upgrade::<false>))
        .route("/health", get(|| async { "ok" }))
        .with_state(app.clone());
    let router = if drill {
        router.route(
            "/drill",
            get(|| async { axum::response::Html(include_str!("../viewer/index.html")) }),
        )
    } else {
        router
    };
    let router = match &hub {
        Some(h) => {
            let feed = h.clone();
            app.access(|s| {
                feed.restore_travel(s)?;
                s.restore_fleet(|org, key, value| feed.restore(org, key, value))?;
                let markets = feed.clone();
                s.on_exchanges(move |updates, intel| markets.exchange(updates, intel));
                let station_feed = feed.clone();
                s.on_stations(move |state| station_feed.stations(state));
                s.on_results(move |events| feed.results(events));
                Ok(())
            })?;
            fleet::router(app.clone(), h.clone()).route("/health", get(|| async { "ok" }))
        }
        None => router,
    };
    let port = if practice || (drill && ready.is_some()) {
        0
    } else {
        std::env::var("AGENTIC_PORT")
            .unwrap_or_else(|_| "4317".into())
            .parse::<u16>()?
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    ensure!(listener.local_addr()?.ip().is_loopback());
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    let _marker = if desktop && !practice {
        crate::sdk_install::advertise(Some(listener.local_addr()?.port()))
    } else {
        None
    };
    if let Some(tx) = ready {
        let route = if drill { "drill" } else { "" };
        tx.send(format!("http://{}/{route}", listener.local_addr()?))?;
    }
    if practice {
        use std::io::Write;
        let mut output = std::io::stdout().lock();
        writeln!(output, "ws://{}/ws", listener.local_addr()?)?;
        output.flush()?;
    } else {
        eprintln!("Latent Space ws://{}/ws ({path})", listener.local_addr()?);
    }
    tokio::select! {
    _=async {
        match shutdown {
            Some(closed) => { let _ = closed.await; },
            None => std::future::pending().await,
        }
    }=>Ok(()),
    result=app.maintain_receipts()=>result,
    result=app.drive(hub.is_some())=>result,
    result=app.admissions(rx, hub.is_some())=>result,
    result=app.write_edits(edit_rx)=>result,
    result=axum::serve(listener.tap_io(|io| {let _=io.set_nodelay(true);}),router)=>Ok(result?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fleet_deadline_uses_a_bounded_quiet_period() {
        let first = tokio::time::Instant::now();
        let ms = Duration::from_millis;
        let deadline =
            |pilots, elapsed| admission_deadline(pilots, first, first + ms(elapsed)) - first;
        for (pilots, wait) in [(1, 6), (99, 6), (100, 3), (200, 10), (500, 21), (4999, 21)] {
            assert_eq!(deadline(pilots, 25), ms(wait));
        }
        assert_eq!(deadline(1, 0), ms(6));
        assert_eq!(deadline(99, 5), ms(6));
        assert_eq!(deadline(5000, 2), ms(10));
        assert_eq!(deadline(6000, 11), ms(15));
        assert_eq!(deadline(9000, 20), ms(24));
        assert_eq!(deadline(9900, 26), ms(28));
        assert_eq!(deadline(9900, 100), ms(28));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn waking_the_timer_does_not_lose_or_duplicate_a_deadline() -> Result<()> {
        let (changed, mut observed) = watch::channel(0);
        let app = Arc::new(Server {
            incoming: mpsc::channel(1).0,
            edits: mpsc::channel(1).0,
            store: Mutex::new(Store::open(":memory:")?),
            start: Instant::now(),
            clock_rate: 10,
            offset: 0,
            changed,
            wake: Notify::new(),
        });
        let driver = app.clone();
        let worker = tokio::spawn(async move { driver.drive(true).await });
        app.access(|store| {
            store.submit(
                app.now(),
                Batch {
                    pilot: 0,
                    request_id: agentic_space::store::request_id("wake"),
                    actions: vec![agentic_space::Action::Undock, agentic_space::Action::Dock],
                },
            )
        })?;
        let first = app.access(|s| Ok(s.due().unwrap()))?;
        for _ in 0..5 {
            app.wake.notify_one();
            tokio::task::yield_now().await;
        }
        tokio::time::timeout(
            Duration::from_secs(3),
            observed.wait_for(|&cursor| cursor >= 3),
        )
        .await??;
        app.access(|store| {
            let event = wire::decode(&store.event(2)?.unwrap())?;
            assert_eq!(event["receipt"]["at_ms"], first);
            assert_eq!(store.cursor(), 3);
            assert_eq!(store.inspect_queue(0)["entries"], json!([]));
            Ok(())
        })?;
        worker.abort();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn errors_preserve_the_subscription_and_do_not_enqueue() {
        let (incoming, rx) = mpsc::channel(1024);
        let app = Arc::new(Server {
            incoming,
            edits: mpsc::channel(1).0,
            store: Mutex::new(Store::open(":memory:").unwrap()),
            start: Instant::now(),
            clock_rate: 1,
            offset: 0,
            changed: watch::channel(0).0,
            wake: Notify::new(),
        });
        let writer = app.clone();
        let worker = tokio::spawn(async move { writer.admissions(rx, true).await });
        let mut cursor = None;
        macro_rules! send {
            ($s:expr) => {
                wire::decode(
                    &handle::<false>(
                        &app,
                        &serde_json::from_str::<Value>($s)
                            .map(|v| wire::encode(&v))
                            .unwrap_or_default(),
                        &mut cursor,
                    )
                    .await,
                )
                .unwrap()
            };
        }
        assert_eq!(send!(r#"{"id":"1","op":"subscribe"}"#)["data"]["cursor"], 0);
        for (text, code) in [
            ("{", "invalid_packet"),
            ("[]", "invalid_id"),
            (r#"{"op":"state","id":""}"#, "invalid_id"),
            (
                r#"{"op":"subscribe","id":"x","after":-1}"#,
                "invalid_cursor",
            ),
            (
                r#"{"op":"queue","id":"x","batch":{"pilot":0,"request_id":"a","actions":["Undock","Invalid"]}}"#,
                "invalid_command",
            ),
            (
                r#"{"op":"queue","id":"x","batch":{"pilot":4,"request_id":"a","actions":["Undock"]}}"#,
                "invalid_batch",
            ),
        ] {
            let err = send!(text);
            assert_eq!(err["code"], code);
            if text.contains("\"x\"") {
                assert_eq!(err["id"], "x");
            }
        }
        assert_eq!(send!(r#"{"id":"2","op":"state"}"#)["data"]["cursor"], 0);
        assert_eq!(cursor, Some(0));
        worker.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mixed_requests_keep_reply_order_across_commit_boundaries() -> Result<()> {
        let (incoming, rx) = mpsc::channel(COMMIT_LIMIT / 100 + 3);
        let app = Arc::new(Server {
            incoming,
            edits: mpsc::channel(1).0,
            store: Mutex::new(Store::open(":memory:")?),
            start: Instant::now(),
            clock_rate: 1,
            offset: 0,
            changed: watch::channel(0).0,
            wake: Notify::new(),
        });
        let mut waiters = vec![];
        let mut index = 0;
        for size in [100, 1]
            .into_iter()
            .chain(std::iter::repeat_n(100, COMMIT_LIMIT / 100))
        {
            let batches = (index..index + size)
                .map(|n| Batch {
                    pilot: n % 2,
                    request_id: agentic_space::store::request_id(n.to_string()),
                    actions: vec![agentic_space::Action::Undock],
                })
                .collect();
            let (tx, rx) = oneshot::channel();
            app.incoming
                .try_send((batches, tx, tokio::time::Instant::now()))
                .unwrap();
            waiters.push((index, size, rx));
            index += size;
        }
        let writer = app.clone();
        let worker = tokio::spawn(async move { writer.admissions(rx, true).await });
        for (start, size, rx) in waiters {
            let replies = tokio::time::timeout(Duration::from_secs(5), rx).await??;
            assert_eq!(replies.len(), size);
            for (i, reply) in replies.iter().enumerate() {
                let Submission::Accepted(event) = reply else {
                    panic!("unexpected rejection")
                };
                let event: Value = wire::decode(event)?;
                assert_eq!(
                    event["request_id"]
                        .as_str()
                        .unwrap()
                        .split_once(':')
                        .unwrap()
                        .1,
                    (start + i).to_string()
                );
                assert_eq!(event["cursor"], start + i + 1);
            }
        }
        worker.abort();
        let page = app.access(|s| s.replay_page(500))?;
        assert_eq!(page.len(), 32);
        for (i, text) in page.iter().enumerate() {
            assert_eq!(wire::decode(text)?["cursor"], 500 + i);
        }
        Ok(())
    }
}
