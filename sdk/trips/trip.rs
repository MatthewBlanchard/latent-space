use latent_space_sdk::Client;
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut game = Client::new(&std::env::args().nth(1).ok_or("Missing target")?)?;
    let p = game.pilot(0)?;
    if game.can_control(0)? != true
        || p["docked"] != true
        || p["pending"] != 0
        || p["paused"] != false
    {
        return Err("Expected an idle pilot at port".into());
    }
    let actions = game.mining_trip()?;
    let batch = game.prepare_batch(0, actions)?;
    let reply = game.queue_many(json!([batch]))?;
    let revision = reply[0]["accepted"]["revision"]
        .as_u64()
        .ok_or("Order rejected")?;
    let done = game.wait_idle(0, revision, 60000)?;
    if done["paused"] == true {
        return Err("Trip interrupted".into());
    }
    println!("{} {}", done["credits"], done["ore"]);
    Ok(())
}
