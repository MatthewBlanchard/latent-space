// Local client for an existing shared universe. Only the initial handshake
// crosses the credential boundary. Relay subsequent binary feeds unchanged.
use super::*;
mod grants;
use futures_util::{SinkExt, StreamExt};
use rand::{RngCore, rngs::OsRng};
use std::collections::VecDeque;
use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
use tokio::sync::broadcast;
use tokio_tungstenite::{WebSocketStream, tungstenite::Message as Remote};

pub struct Session {
    login: Login,
    viewer: String,
    manager: String,
}

fn key() -> Result<String> {
    let mut bytes = [0; 32];
    OsRng.try_fill_bytes(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

enum Login {
    #[cfg(not(steam_release))]
    Local { port: u16, token: String },
    #[cfg(steam_release)]
    Steam(u32),
}
impl Session {
    #[cfg(steam_release)]
    pub fn steam() -> Result<Self> {
        Ok(Self {
            login: Login::Steam(bridge_steam::start()?),
            viewer: key()?,
            manager: key()?,
        })
    }

    #[cfg(not(steam_release))]
    pub fn new(remote: &str) -> Result<Self> {
        let uri: Uri = remote.parse()?;
        let port = uri
            .port_u16()
            .ok_or_else(|| anyhow::anyhow!("Missing shared server port"))?;
        ensure!(
            remote == format!("ws://127.0.0.1:{port}/ws"),
            "Use a loopback server or private tunnel"
        );
        let token = std::env::var("LATENT_TOKEN")?;
        ensure!(
            token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid account key"
        );
        Ok(Self {
            login: Login::Local { port, token },
            viewer: key()?,
            manager: key()?,
        })
    }
}

#[tokio::main]
pub async fn run(session: Session, ready: Option<std::sync::mpsc::Sender<String>>) -> Result<()> {
    let port = std::env::var("AGENTIC_PORT")
        .unwrap_or_else(|_| "0".into())
        .parse::<u16>()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let addr = listener.local_addr()?;
    #[cfg(not(steam_release))]
    let Login::Local { port, .. } = &session.login;
    #[cfg(not(steam_release))]
    ensure!(addr.port() != *port, "Choose a different client port");
    // A private anonymous file disappears on exit, even after a crash.
    let file = tempfile::tempfile()?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    let path = format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd());
    let url = format!("http://{addr}/fleet#{}:{}", session.viewer, session.manager);
    serde_json::to_writer(
        &file,
        &json!({"url":format!("ws://{addr}/ws"),"viewer":url}),
    )?;
    let (joins, mut waiting) = mpsc::channel(32);
    let access = Access {
        viewer: session.viewer,
        manager: session.manager,
        url: format!("ws://{addr}/ws"),
        grants: Mutex::default(),
        joins,
    };
    tokio::spawn(async move {
        // Keep only the public chart across authenticated sessions. The
        // server must confirm its version on every new connection.
        let mut chart = Chart::default();
        while let Some(first) = waiting.recv().await {
            // Drop the channel, replay and outstanding replies together on
            // disconnect. The local SDK reconnects with a new authorization.
            let _ = share(&session.login, first, &mut waiting, &mut chart).await;
        }
    });
    let routes = viewer::assets("/fleet")
        .route("/access", get(grants::list).post(grants::create))
        .route("/access/{id}", axum::routing::delete(grants::revoke))
        .route("/watch", get(open::<true>))
        .route("/ws", get(open::<false>))
        .with_state(Arc::new(access));
    let _marker = crate::sdk_install::advertise(None);
    if let Some(tx) = ready {
        tx.send(url)?;
    }
    eprintln!("Latent Space session {path}");
    axum::serve(
        listener.tap_io(|io| {
            let _ = io.set_nodelay(true);
        }),
        routes,
    )
    .await?;
    Ok(())
}

async fn open<const WATCH: bool>(
    State(session): State<Arc<Access>>,
    ws: WebSocketUpgrade,
) -> Response {
    ws.read_buffer_size(8192)
        .max_message_size(65536)
        .on_upgrade(move |socket| async move {
            let _ = relay::<WATCH>(session, socket).await;
        })
}

async fn relay<const WATCH: bool>(session: Arc<Access>, mut local: WebSocket) -> Result<()> {
    let Some(Ok(Message::Binary(bytes))) =
        tokio::time::timeout(Duration::from_secs(10), local.recv()).await?
    else {
        return Ok(());
    };
    let hello = wire::decode(&bytes)?;
    let token = hello["token"].as_str().unwrap_or_default();
    let grant = if WATCH {
        (token == session.viewer).then_some((grants::Scope::Observe, None))
    } else {
        session
            .grants
            .lock()
            .unwrap()
            .authorize(token)
            .map(|(scope, rx)| (scope, Some(rx)))
    };
    let Some((scope, mut expiry)) = grant else {
        local
            .send(Message::Binary(
                wire::encode(&json!({"error":"unauthorized"})).into(),
            ))
            .await?;
        return Ok(());
    };
    let valid = expiry.clone();
    let live = async {
        let (tx, rx) = oneshot::channel();
        session
            .joins
            .send((
                hello["chart_v1"].as_str().unwrap_or_default().to_owned(),
                tx,
            ))
            .await
            .map_err(|_| anyhow::anyhow!("client stopped"))?;
        let Some(mut subscription) = rx.await? else {
            local
                .send(Message::Binary(
                    wire::encode(&json!({"error":"unauthorized"})).into(),
                ))
                .await?;
            return Ok(());
        };
        for packet in subscription.seed {
            local.send(Message::Binary(packet)).await?;
        }
        let mut pending: Option<oneshot::Receiver<Vec<u8>>> = None;
        loop {
            tokio::select! {
                update=subscription.feed.recv()=> {
                    // Lagging tools resubscribe without applying a partial stream.
                    local.send(Message::Binary(update?)).await?;
                }
                reply=async { pending.as_mut().unwrap().await }, if pending.is_some()=>{
                    pending = None;
                    local.send(Message::Binary(reply?.into())).await?;
                }
                msg=local.recv()=>{
                    let Some(Ok(Message::Binary(bytes)))=msg else {break};
                    // Malformed local packets must never tear down the shared link.
                    let request = wire::decode(&bytes)?;
                    ensure!(pending.is_none(),"one outstanding command per tool");
                    if let Err(code)=scope.check(&request) {
                        local.send(Message::Binary(wire::encode(&json!({"error":code})).into())).await?;
                        continue;
                    }
                    let (tx, rx) = oneshot::channel();
                    subscription.commands.send((bytes.to_vec(),tx,valid.clone())).await.map_err(|_| anyhow::anyhow!("server disconnected"))?;
                    pending = Some(rx);
                }
            }
        }
        Ok(())
    };
    // Cancellation drops any pending join, reply or queued feed without
    // closing the upstream subscription shared by other local clients.
    tokio::select! {
        biased;
        _ = async { let _ = expiry.as_mut().unwrap().changed().await; }, if expiry.is_some() => {}
        result = live => return result,
    }
    local
        .send(Message::Binary(
            wire::encode(&json!({"error":"unauthorized"})).into(),
        ))
        .await?;
    Ok(())
}

type Packet = Bytes;
type Join = (String, oneshot::Sender<Option<Subscription>>);
#[derive(Default)]
struct Chart {
    version: String,
    packet: Packet,
}
type Command = (
    Vec<u8>,
    oneshot::Sender<Vec<u8>>,
    Option<watch::Receiver<()>>,
);
#[cfg(not(steam_release))]
type Link = WebSocketStream<tokio::net::TcpStream>;
#[cfg(steam_release)]
type Link = WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Access {
    viewer: String,
    manager: String,
    url: String,
    grants: Mutex<grants::Grants>,
    joins: mpsc::Sender<Join>,
}

struct Subscription {
    seed: Vec<Packet>,
    feed: broadcast::Receiver<Packet>,
    commands: mpsc::Sender<Command>,
}

// Keep the original encoded chart, snapshots and a short tail of patches.
// The local SDK already understands partial books, inventories and stations.
#[derive(Default)]
struct Replay {
    packets: Vec<Packet>,
    bytes: usize,
    expired: bool,
}

impl Replay {
    async fn load(link: &mut Link) -> Result<Self> {
        let public = handshake(link).await?;
        let org = handshake(link).await?;
        Ok(Self {
            packets: vec![public.into(), org.into()],
            ..Self::default()
        })
    }

    fn record(&mut self, packet: Packet) {
        if self.expired {
            return;
        }
        self.bytes += packet.len();
        if self.packets.len() >= 130 || self.bytes > 1024 * 1024 {
            self.packets.clear();
            self.expired = true;
        } else {
            self.packets.push(packet);
        }
    }
}

// A stalled handshake must not block every local tool indefinitely.
async fn handshake(link: &mut Link) -> Result<Vec<u8>> {
    tokio::time::timeout(Duration::from_secs(10), binary(link)).await?
}

async fn binary(link: &mut Link) -> Result<Vec<u8>> {
    loop {
        match link.next().await {
            Some(Ok(Remote::Binary(bytes))) => return Ok(bytes),
            Some(Ok(Remote::Ping(_))) => link.flush().await?,
            Some(Ok(Remote::Pong(_))) => (),
            _ => anyhow::bail!("shared server closed"),
        }
    }
}

async fn share(
    login: &Login,
    first: Join,
    waiting: &mut mpsc::Receiver<Join>,
    chart: &mut Chart,
) -> Result<()> {
    #[cfg(not(steam_release))]
    let (remote, hello) = {
        let Login::Local { port, token } = login;
        let stream = tokio::net::TcpStream::connect(("127.0.0.1", *port)).await?;
        stream.set_nodelay(true)?;
        let (remote, _) = tokio::time::timeout(
            Duration::from_secs(10),
            tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}/ws"), stream),
        )
        .await??;
        (
            remote,
            json!({"token":token,"chart_v1":chart.version,"bridge_v1":true}),
        )
    };
    #[cfg(steam_release)]
    let (remote, hello, _ticket) = {
        let Login::Steam(appid) = login;
        let url = bridge_steam::URL;
        let uri: Uri = url.parse()?;
        let (remote, _) = tokio::time::timeout(Duration::from_secs(10), async {
            let stream = tokio::net::TcpStream::connect((
                uri.host().unwrap(),
                uri.port_u16().unwrap_or(443),
            ))
            .await?;
            stream.set_nodelay(true)?;
            tokio_tungstenite::client_async_tls(url, stream).await
        })
        .await??;
        let Ok((guard, ticket)) = bridge_steam::issue().await else {
            let _ = first.1.send(None);
            return Ok(());
        };
        (
            remote,
            json!({"steam_ticket":ticket,"appid":appid,"chart_v1":chart.version,"bridge_v1":true}),
            guard,
        )
    };
    let connection = connected(remote, hello, first, waiting, chart);
    #[cfg(not(steam_release))]
    return connection.await;
    // Only pump account changes after issue() has consumed its callback.
    #[cfg(steam_release)]
    tokio::select! {
        result = connection => result,
        _ = async {
            while bridge_steam::poll().is_ok() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        } => anyhow::bail!("Steam account changed")
    }
}

async fn connected(
    mut remote: Link,
    hello: Value,
    first: Join,
    waiting: &mut mpsc::Receiver<Join>,
    chart: &mut Chart,
) -> Result<()> {
    remote.send(Remote::Binary(wire::encode(&hello))).await?;
    drop(hello);
    let response = handshake(&mut remote).await?;
    let packet = if response == [fleet::CHART_CURRENT] && !chart.version.is_empty() {
        chart.packet.clone()
    } else if response.first() == Some(&4) {
        response.into()
    } else {
        if wire::decode(&response)?["error"] == "unauthorized" {
            // This process holds one immutable account key. A rejected key
            // invalidates every local session, including future joins.
            drop(remote);
            *chart = Chart::default();
            let _ = first.1.send(None);
            #[cfg(not(steam_release))]
            while let Some((_, join)) = waiting.recv().await {
                let _ = join.send(None);
            }
        }
        return Ok(());
    };
    let mut replay = Replay::load(&mut remote).await?;
    let ready: Packet = handshake(&mut remote).await?.into();
    let ack = wire::decode(&ready)?;
    let version = ack["bridge_v1"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("server needs shared client support"))?;
    *chart = Chart {
        version: version.to_owned(),
        packet,
    };

    let (feed, _) = broadcast::channel(128);
    let (commands, mut requests) = mpsc::channel::<Command>(32);
    let subscribe = |(known, join): Join, replay: &Replay| {
        let mut seed = Vec::with_capacity(replay.packets.len() + 2);
        if known != chart.version {
            seed.push(chart.packet.clone());
        }
        seed.extend_from_slice(&replay.packets);
        seed.push(ready.clone());
        let _ = join.send(Some(Subscription {
            seed,
            feed: feed.subscribe(),
            commands: commands.clone(),
        }));
    };
    subscribe(first, &replay);
    let mut joining = None;
    let mut replies: VecDeque<oneshot::Sender<Vec<u8>>> = VecDeque::new();
    let mut deadline = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = feed.closed(), if joining.is_none() => return Ok(()),
            _ = tokio::time::sleep_until(deadline), if joining.is_some() || !replies.is_empty() => {
                anyhow::bail!("upstream reply timed out");
            }
            Some(join)=waiting.recv(), if joining.is_none()=>{
                if replay.expired {
                    if replies.is_empty() {
                        deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                    }
                    joining = Some(join);
                    remote.send(Remote::Binary(vec![fleet::REFRESH])).await?;
                } else {
                    subscribe(join,&replay);
                }
            }
            Some((request,tx,valid))=requests.recv(), if replies.len()<64=>{
                if valid.is_some_and(|v|v.has_changed().is_err()) {continue;}
                remote.send(Remote::Binary(request)).await?;
                if replies.is_empty() && joining.is_none() {
                    deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                }
                replies.push_back(tx);
            }
            result=binary(&mut remote)=>{
                let bytes=result?;
                match bytes.first() {
                    Some(&fleet::REPLY)=>{
                        // The server handles one command at a time. Consume the
                        // slot even if the requesting process already exited.
                        let tx=replies.pop_front().ok_or_else(||anyhow::anyhow!("unsolicited reply"))?;
                        let _ = tx.send(bytes[1..].to_vec());
                        deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                    }
                    Some(&fleet::REFRESH)=>{
                        let join=joining.take().ok_or_else(||anyhow::anyhow!("unsolicited refresh"))?;
                        replay=Replay::load(&mut remote).await?;
                        subscribe(join, &replay);
                        deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                    }
                    _=>{
                        let packet:Packet=bytes.into();
                        replay.record(packet.clone());
                        let _=feed.send(packet);
                    }
                }
            }
        }
    }
}
