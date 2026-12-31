// Ticket exchange happens outside the simulation lock. Neither the publisher
// key nor the ticket belongs in the database, logs or fleet protocol replies.
use super::*;
use reqwest::{Client, header::HeaderValue};

pub(super) struct Verifier {
    appid: u32,
    client: Client,
    key: HeaderValue,
    base: String,
    permits: tokio::sync::Semaphore,
}

impl Verifier {
    pub(super) fn production(appid: u32) -> Result<Self> {
        let key = std::env::var("LATENT_STEAM_PUBLISHER_KEY")?;
        ensure!(!key.trim().is_empty(), "missing Steam publisher key");
        let mut key = HeaderValue::from_str(&key)?;
        key.set_sensitive(true);
        Ok(Self {
            appid,
            key,
            client: Client::builder()
                .https_only(true)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(4))
                .build()?,
            base: "https://partner.steam-api.com".into(),
            permits: tokio::sync::Semaphore::new(16),
        })
    }

    async fn get(&self, path: &str, args: &[(&str, &str)]) -> Option<Value> {
        let res = self
            .client
            .get(format!("{}/{path}", self.base))
            .header("x-webapi-key", self.key.clone())
            .query(&[("appid", self.appid)])
            .query(args)
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        res.json().await.ok()
    }

    pub(super) async fn authenticate(&self, app: &App, hello: &Value) -> Option<usize> {
        let ticket = hello["steam_ticket"].as_str()?;
        if hello.get("token").is_some()
            || hello["appid"] != self.appid
            || !(2..=5120).contains(&ticket.len())
            || ticket.len() % 2 != 0
            || !ticket.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        let _permit = self.permits.try_acquire().ok()?;
        let auth = self
            .get(
                "ISteamUserAuth/AuthenticateUserTicket/v1/",
                &[("ticket", ticket), ("identity", "latent-space")],
            )
            .await?;
        let params = &auth["response"]["params"];
        if params["result"] != "OK" || auth["response"].get("error").is_some() {
            return None;
        }
        let id = params["steamid"].as_str()?.parse::<u64>().ok()?;
        if id == 0 {
            return None;
        }
        let owned = self
            .get(
                "ISteamUser/CheckAppOwnership/v4/",
                &[("steamid", &id.to_string())],
            )
            .await?;
        if owned["appownership"]["ownsapp"] != true {
            return None;
        }
        app.access(|s| s.bind_steam_player(self.appid, id)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, extract::Query};
    use std::collections::HashMap;

    fn app(path: &std::path::Path) -> App {
        Arc::new(Server {
            incoming: mpsc::channel(1).0,
            edits: mpsc::channel(1).0,
            store: Mutex::new(Store::open(path).unwrap()),
            start: Instant::now(),
            offset: 0,
            clock_rate: 1,
            changed: watch::channel(0).0,
            wake: Notify::new(),
        })
    }
    fn verifier(base: &str) -> Verifier {
        Verifier {
            appid: 123,
            base: base.to_owned(),
            key: HeaderValue::from_static("fixture"),
            client: Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap(),
            permits: tokio::sync::Semaphore::new(4),
        }
    }
    async fn mock() -> (String, tokio::task::JoinHandle<()>) {
        type Args = Query<HashMap<String, String>>;
        let router=Router::new()
            .route("/ISteamUserAuth/AuthenticateUserTicket/v1/",get(|headers:HeaderMap, Query(q): Args| async move {
                assert_eq!(headers["x-webapi-key"],"fixture");
                assert_eq!(q["identity"],"latent-space");
                assert_eq!(q["appid"],"123");
                assert_eq!(q.len(),3);
                let id=match q["ticket"].as_str(){
                    "aa"|"ab"=>"76561198000000001",
                    "bb"=>"76561198000000002",
                    "cc"=>"76561198000000003",
                    "dd"=>"76561198000000004",
                    _=>return Json(json!({"response":{"error":{"errorcode":101}}})),
                };
                Json(json!({"response":{"params":{"result":"OK","steamid":id,"ownersteamid":"76561198000000001"}}}))
            }))
            .route("/ISteamUser/CheckAppOwnership/v4/",get(|headers:HeaderMap, Query(q):Args| async move{
                assert_eq!(headers["x-webapi-key"],"fixture");
                assert_eq!(q.len(),2);
                assert_eq!(q["appid"],"123");
                Json(json!({"appownership":{"ownsapp":q["steamid"]!="76561198000000003"}}))
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        (
            url,
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
        )
    }
    fn hello(ticket: &str) -> Value {
        json!({"steam_ticket":ticket,"appid":123,"steamid":"76561198000000002","orgId":1})
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn persistent_identity_is_bound_only_after_entitlement() -> Result<()> {
        let (base, mock) = mock().await;
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("playtest");
        Store::create_steam(&path, 123, 2)?;
        let game = app(&path);
        let v = verifier(&base);
        assert!(game.access(|s| s.account_keys()).is_err());
        assert!(game.access(|s| s.bind_steam_player(456, 1)).is_err());
        for invalid in [
            json!({"token":"abc"}),
            json!({"steamid":"76561198000000001"}),
            json!({"steam_ticket":"aa","appid":999}),
            hello("cc"),
            hello("ee"),
            hello("zz"),
            hello("a"),
        ] {
            assert_eq!(v.authenticate(&game, &invalid).await, None);
        }
        let ticket = hello("aa");
        let retry = hello("ab");
        let (a, b) = tokio::join!(
            v.authenticate(&game, &ticket),
            v.authenticate(&game, &retry)
        );
        assert_eq!((a, b), (Some(0), Some(0)));
        drop(game);
        let game = app(&path);
        let bob = hello("bb");
        let dan = hello("dd");
        let (b, d) = tokio::join!(v.authenticate(&game, &bob), v.authenticate(&game, &dan));
        assert!(matches!((b, d), (Some(1), None) | (None, Some(1))));
        assert_eq!(v.authenticate(&game, &ticket).await, Some(0));
        assert_eq!(v.authenticate(&game, &bob).await, b);
        mock.abort();
        let _ = mock.await;
        assert_eq!(verifier(&base).authenticate(&game, &ticket).await, None);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn authenticated_socket_exposes_only_the_verified_org() -> Result<()> {
        let (base, mock) = mock().await;
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("playtest");
        Store::create_steam(&path, 123, 2)?;
        let game = app(&path);
        let hub = fleet::Hub::steam(verifier(&base))?;
        game.access(|s| {
            hub.restore_travel(s)?;
            s.restore_fleet(|org, k, v| hub.restore(org, k, v))
        })?;
        let routes = fleet::router(game, hub);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let host = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        tokio::task::spawn_blocking(move || -> Result<()> {
            use tungstenite::Message as Frame;
            for (ticket, expected) in [
                ("cc", None),
                ("aa", Some(0)),
                ("bb", Some(1)),
                ("ab", Some(0)),
            ] {
                let (mut ws, _) = tungstenite::connect(format!("ws://{addr}/ws"))?;
                let mut msg = hello(ticket);
                msg["bridge_v1"] = json!(true);
                msg["chart_v1"] = json!("");
                ws.send(Frame::Binary(wire::encode(&msg)))?;
                let first = ws.read()?.into_data();
                let Some(org) = expected else {
                    assert_eq!(wire::decode(&first)?["error"], "unauthorized");
                    continue;
                };
                assert_eq!(first[0], 4);
                ws.read()?; // public snapshot
                ws.read()?; // Org snapshot
                let ready = wire::decode(&ws.read()?.into_data())?;
                assert_eq!(ready["orgId"], org);
                ws.send(Frame::Binary(wire::encode(&json!({"inspect":1-org}))))?;
                let reply = ws.read()?.into_data();
                assert_eq!(reply[0], fleet::REPLY);
                assert_eq!(wire::decode(&reply[1..])?["error"], "invalid fleet batch");
            }
            Ok(())
        })
        .await??;
        host.abort();
        mock.abort();
        Ok(())
    }
}
