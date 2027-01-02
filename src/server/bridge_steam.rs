use super::*;

unsafe extern "C" {
    fn astraorba_init(image: *const u8, size: usize, appid: u32) -> bool;
    fn astraorba_request() -> bool;
    fn astraorba_poll(out: *mut u8, capacity: usize) -> i32;
    fn astraorba_cancel();
}

pub(super) const URL: &str = env!("LATENT_STEAM_URL");
pub(super) fn start() -> Result<u32> {
    let appid: u32 = env!("LATENT_STEAM_APP_ID").parse()?;
    let uri: Uri = URL.parse()?;
    ensure!(
        appid > 0
            && uri.scheme_str() == Some("wss")
            && uri.host().is_some()
            && uri.path_and_query().is_some_and(|p| p.as_str() == "/ws"),
        "Invalid Steam release settings"
    );
    let lib = include_bytes!(env!("LATENT_STEAM_LIB"));
    // The SDK image lives for the entire process. The native shim serializes calls.
    ensure!(
        unsafe { astraorba_init(lib.as_ptr(), lib.len(), appid) },
        "Launch Astra Orba through Steam with the configured AppID"
    );
    Ok(appid)
}

pub(super) struct Ticket;
impl Drop for Ticket {
    fn drop(&mut self) {
        unsafe { astraorba_cancel() }
    }
}

pub(super) fn poll() -> Result<Option<String>> {
    let mut bytes = [0u8; 2560];
    // Native code checks the callback handle, result, user and buffer bounds.
    let n = unsafe { astraorba_poll(bytes.as_mut_ptr(), bytes.len()) };
    ensure!(n >= 0, "Steam session ended");
    Ok((n > 0).then(|| {
        bytes[..n as usize]
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect()
    }))
}

pub(super) async fn issue() -> Result<(Ticket, String)> {
    ensure!(unsafe { astraorba_request() }, "Steam ticket request failed");
    let ticket = Ticket;
    let bytes = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(hex) = poll()? {
                return Ok::<_, anyhow::Error>(hex);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await??;
    Ok((ticket, bytes))
}
