use agentic_space::STARTER_TRIP;
use agentic_space::wire;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use tungstenite::{Message, connect};

fn main() -> Result<()> {
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "ws://127.0.0.1:4317/ws".into());
    let (mut socket, _) = connect(url.as_str())?;
    let batch = json!({"pilot":0,"request_id":agentic_space::store::request_id("trip-1"),"actions":STARTER_TRIP});
    for command in [
        json!({"id":"2","op":"queue","batch":batch}),
        json!({"id":"3","op":"subscribe"}),
    ] {
        socket.send(Message::Binary(wire::encode(&command)))?;
    }
    loop {
        let frame: Value = wire::decode(&socket.read()?.into_data())?;
        let data = &frame["data"];
        let pilot = match frame["type"].as_str() {
            Some("error") => bail!("{frame}"),
            Some("event") if data["receipt"]["pilot"] == 0 => {
                println!("{}", data["receipt"]["action"]);
                &data["pilot_state"]
            }
            Some("reply") if frame["id"] == "3" => &data["pilots"][0],
            _ => continue,
        };
        if pilot["paused"] == true {
            bail!("queue paused: {pilot}")
        }
        if pilot["pending"] == 0 {
            println!(
                "{} credits, {} ore aboard",
                agentic_space::catalog::format_credits(pilot["credits"].as_u64().unwrap()),
                pilot["ore"]
            );
            break;
        }
    }
    socket.close(None)?;
    Ok(())
}
