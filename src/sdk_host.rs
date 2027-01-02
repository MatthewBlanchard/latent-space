//! JSON Lines host for external controllers. No Steam initialization, DNS,
//! filesystem module loader or evaluation of controller-provided source.
use anyhow::{Result, anyhow, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use rquickjs::{
    ArrayBuffer, CatchResultExt, Context, Ctx, Function, Module, Runtime, TypedArray, Value,
    loader::{BuiltinLoader, BuiltinResolver},
};
use std::{
    io::{BufRead, Write},
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::Message;

enum Output {
    Wait(f64),
    Connect(String),
    Send(Vec<u8>),
    Close,
    Reply(String),
    Ready,
}

fn bytes(array: TypedArray<'_, u8>) -> Vec<u8> {
    // SAFETY: The runtime is single threaded, no shared buffers are provided,
    // and the view is copied before making any further call into JS.
    unsafe { array.as_bytes() }
        .expect("live SDK buffer")
        .to_vec()
}

fn setup(ctx: Ctx<'_>, raw: String, token: Option<String>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    globals.set(
        "newRequestId",
        Function::new(ctx.clone(), || {
            use rand::{RngCore, rngs::OsRng};
            let mut bytes = [0; 16];
            OsRng
                .try_fill_bytes(&mut bytes)
                .map_err(|_| rquickjs::Error::new_from_js("OS randomness", "request ID"))?;
            Ok::<_, rquickjs::Error>(format!("{:032x}", u128::from_be_bytes(bytes)))
        })?,
    )?;
    let start = Instant::now();
    globals.set(
        "monotonic",
        Function::new(ctx.clone(), move || start.elapsed().as_secs_f64() * 1000.0)?,
    )?;
    globals.set(
        "readSession",
        Function::new(ctx.clone(), move || raw.clone())?,
    )?;
    globals.set(
        "sharedToken",
        Function::new(ctx.clone(), move || token.clone())?,
    )?;
    globals.set(
        "utf8Encode",
        Function::new(ctx.clone(), |s: String| s.into_bytes())?,
    )?;
    globals.set(
        "utf8Decode",
        Function::new(ctx.clone(), |array: TypedArray<u8>| {
            String::from_utf8(bytes(array))
                .map_err(|_| rquickjs::Error::new_from_js("bytes", "UTF-8"))
        })?,
    )?;
    Module::evaluate(ctx, "native.mjs", include_str!("../sdk/native.mjs"))?.finish::<()>()
}

fn dispatch(ctx: &Context, event: &str, text: &str, packet: Option<Vec<u8>>) -> Result<()> {
    ctx.with(|ctx| {
        let f: Function = ctx.globals().get("dispatch")?;
        if let Some(data) = packet {
            let buf = ArrayBuffer::new(ctx.clone(), data)?;
            f.call::<_, ()>((event, buf))
                .catch(&ctx)
                .map_err(|e| anyhow!("{e}"))?;
        } else {
            f.call::<_, ()>((event, text))
                .catch(&ctx)
                .map_err(|e| anyhow!("{e}"))?;
        }
        ctx.drain_jobs().map_err(|_| anyhow!("SDK event failed"))
    })
}

fn next(ctx: &Context) -> Result<Output> {
    ctx.with(|ctx| {
        let f: Function = ctx.globals().get("next")?;
        let value: Value = f.call(())?;
        if let Some(delay) = value.as_number() {
            return Ok(Output::Wait(delay));
        }
        if value.as_object().is_some_and(|o| o.is_typed_array::<u8>()) {
            return Ok(Output::Send(bytes(TypedArray::from_value(value)?)));
        }
        let obj = value
            .into_object()
            .ok_or_else(|| anyhow!("Invalid SDK output"))?;
        if let Some(url) = obj.get::<_, Option<String>>("connect")? {
            Ok(Output::Connect(url))
        } else if let Some(reply) = obj.get::<_, Option<String>>("reply")? {
            Ok(Output::Reply(reply))
        } else if obj.contains_key("close")? {
            Ok(Output::Close)
        } else if obj.contains_key("ready")? {
            Ok(Output::Ready)
        } else if let Some(failed) = obj.get::<_, Option<String>>("failed")? {
            bail!("{failed}")
        } else {
            bail!("Unable to open session. Check the client and tool permission")
        }
    })
}

#[tokio::main(flavor = "current_thread")]
pub async fn run() -> Result<()> {
    let target = std::env::args()
        .nth(2)
        .ok_or_else(|| anyhow!("Expected a session path or local URL"))?;
    let token = std::env::var("LATENT_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());
    let raw = if target.starts_with("ws://") {
        String::new()
    } else {
        let raw = std::fs::read_to_string(&target)?;
        ensure!(!raw.is_empty(), "Tool access revoked");
        raw
    };
    let rt = Runtime::new()?;
    let mut resolver = BuiltinResolver::default();
    let mut loader = BuiltinLoader::default();
    let mut add = |name: &str, source: &str| {
        resolver.add_module(name);
        loader.add_module(name, source);
    };
    macro_rules! modules {
        ($base:literal, $($file:literal),*) => {
            $(add($file, include_str!(concat!($base,$file)));)*
        }
    }
    modules!(
        "../examples/",
        "local.mjs",
        "client.mjs",
        "fleet.mjs",
        "fields.mjs",
        "block.mjs",
        "galaxy.mjs",
        "steering.mjs",
        "market.mjs",
        "wire.mjs",
        "money.mjs"
    );
    modules!("../sdk/", "line.mjs", "session.mjs");
    add(
        "node:fs",
        "export const readFileSync = globalThis.readSession;",
    );
    add(
        "api.json",
        concat!("export default ", include_str!("../sdk/api.json")),
    );
    rt.set_loader(resolver, loader);
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| {
        setup(ctx.clone(), raw, token)
            .catch(&ctx)
            .map_err(|e| anyhow!("{e}"))
    })?;
    dispatch(&ctx, "start", &target, None)?;
    let (tx, mut input) = tokio::sync::mpsc::channel(1);
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let mut socket = None;
    let mut ready = false;
    loop {
        let wait = match next(&ctx)? {
            Output::Connect(url) => {
                let uri: axum::http::Uri = url.parse()?;
                let port = uri.port_u16().ok_or_else(|| anyhow!("Missing port"))?;
                ensure!(
                    url == format!("ws://127.0.0.1:{port}/ws")
                        || url == format!("ws://127.0.0.1:{port}/watch"),
                    "Expected loopback socket"
                );
                match tokio_tungstenite::connect_async(url).await {
                    Ok((ws, _)) => {
                        socket = Some(ws);
                        dispatch(&ctx, "open", "", None)?;
                    }
                    Err(_) => bail!("Local client unavailable"),
                }
                continue;
            }
            Output::Send(bytes) => {
                if let Some(ws) = &mut socket
                    && ws.send(Message::Binary(bytes)).await.is_err()
                {
                    socket = None;
                    dispatch(&ctx, "close", "", None)?;
                }
                continue;
            }
            Output::Close => {
                if let Some(mut ws) = socket.take() {
                    let _ = tokio::time::timeout(Duration::from_millis(500), ws.close(None)).await;
                    dispatch(&ctx, "close", "", None)?;
                }
                continue;
            }
            Output::Reply(line) => {
                let mut out = std::io::stdout().lock();
                writeln!(out, "{line}")?;
                out.flush()?;
                ready = true;
                continue;
            }
            Output::Ready => {
                ready = true;
                continue;
            }
            Output::Wait(ms) => ms,
        };
        tokio::select! {
            line = input.recv(), if ready => {
                let Some(line) = line else {
                    if let Some(mut ws) = socket.take() {
                        let _ = tokio::time::timeout(Duration::from_millis(500), ws.close(None)).await;
                    }
                    return Ok(());
                };
                ready = false;
                dispatch(&ctx,"line",&line?,None)?;
            }
            message = async {socket.as_mut().unwrap().next().await}, if socket.is_some() => {
                match message {
                    Some(Ok(Message::Binary(data))) => dispatch(&ctx,"message","",Some(data))?,
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => (),
                    _ => {
                        socket = None;
                        dispatch(&ctx,"close","",None)?;
                    }
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(wait as u64)), if wait.is_finite() => {
                dispatch(&ctx,"tick","",None)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lossless_host_values() -> Result<()> {
        let rt = Runtime::new()?;
        let ctx = Context::full(&rt)?;
        ctx.with(|ctx| -> Result<()> {
            // Run the very same module used by the wire adapter.
            let source = format!(
                "{}\nglobalThis.roundtrip = s => stringifyJson(parseJson(s));",
                include_str!("../examples/money.mjs")
            );
            Module::evaluate(ctx.clone(), "money.mjs", source)?.finish::<()>()?;
            let roundtrip: Function = ctx.globals().get("roundtrip")?;
            let text = r#"{"price":18446744073709551615,"name":"太陽 🌞"}"#;
            assert_eq!(roundtrip.call::<_, String>((text,))?, text);
            Ok(())
        })
    }
}
