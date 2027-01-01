//! Ten waves of independent starter trips, using real queue admission and SQLite.
mod fixture;
use agentic_space::{
    STARTER_TRIP,
    store::{Batch, Change, Edit, Store, Submission},
};
fn main() -> anyhow::Result<()> {
    for rate in [1, 10] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("economy.sqlite");
        let db = fixture::pilots(&path, rate * 10)?;
        let mut catalog = agentic_space::catalog::Catalog::bundled();
        catalog.stations = serde_json::from_str(include_str!("../tests/fixtures/pre-market.json"))?;
        db.execute(
            "UPDATE definitions SET catalog=?",
            [serde_json::to_string(&catalog)?],
        )?;
        drop(db);
        let mut s = Store::open(&path)?;
        for wave in 0..10 {
            let batches: Vec<_> = (wave * rate..(wave + 1) * rate)
                .map(|pilot| Batch {
                    pilot,
                    request_id: agentic_space::store::request_id("haul"),
                    actions: STARTER_TRIP.to_vec(),
                })
                .collect();
            assert!(
                s.submit_group(wave as u64 * 32500, &batches)?
                    .iter()
                    .all(|r| matches!(r, Submission::Accepted(_)))
            );
        }
        s.advance(325000)?;
        let state = s.state();
        let pilots = state["pilots"].as_array().unwrap();
        let unsold: u64 = pilots.iter().map(|p| p["ore"].as_u64().unwrap()).sum();
        let paused = pilots.iter().filter(|p| p["paused"] == true).count();
        let balance = &state["ore_balance"];
        assert_eq!(
            balance["gathered"].as_u64().unwrap(),
            unsold
                + balance["stored_at_depot"].as_u64().unwrap()
                + balance["consumed"].as_u64().unwrap()
        );
        println!(
            "Loads per 32.5s = {rate} over 325s: {balance}, {unsold} unsold, {paused} paused, {} credits left",
            agentic_space::catalog::format_credits(
                state["stations"]["NewSol"]["repair_yard"]["credits_remaining"]
                    .as_u64()
                    .unwrap()
            )
        );

        // Stop mining. A dispatcher retries just one seller per reopened bid.
        for (pilot, p) in pilots
            .iter()
            .enumerate()
            .filter(|(_, p)| p["paused"] == true)
        {
            let open = s.due().expect("pending repair");
            s.advance(open)?;
            assert_eq!(s.stations()["NewSol"]["ore"]["demand"], 10);
            let reply = s.edit_queue(
                open,
                Edit {
                    pilot,
                    revision: p["revision"].as_u64().unwrap(),
                    request_id: agentic_space::store::request_id("retry"),
                    change: Change::Resume,
                },
            )?;
            assert!(reply.get("error").is_none(), "{reply}");
            s.advance(s.due().unwrap())?;
        }
        while let Some(at) = s.due() {
            s.advance(at)?;
        }
        assert_eq!(s.state()["ore_balance"]["consumed"], balance["gathered"]);
        println!(
            "All ore consumed after another {:.2}s of simulation time",
            (s.now() - 325000) as f64 / 1000.
        );
    }
    Ok(())
}
