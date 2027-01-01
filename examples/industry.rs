//! Exercise the production deadlines independently of pilot traffic and sockets.
//! Seed one real delivery, then accelerate simulation time through a funded backlog.
mod fixture;
use agentic_space::{
    Action, Place,
    catalog::Catalog,
    store::{Batch, Store, Submission},
};
use std::time::Instant;

fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("industry.sqlite");
    let db = fixture::pilots(&path, 1)?;
    let mut catalog = Catalog::bundled();
    catalog.stations = serde_json::from_str(include_str!("../tests/fixtures/pre-market.json"))?;
    let cycles = 10000;
    for f in &mut catalog.stations.facilities {
        if matches!(f.id.as_str(), "ice_processor" | "station_maintenance") {
            f.funded_cycles = cycles;
        }
    }
    let mut catalog = serde_json::to_value(catalog)?;
    catalog["items"]["ice"]["field_stock"] = (cycles * 4).into();
    catalog["items"]["ice"]["depot_demand"] = (cycles * 4).into();
    db.execute(
        "UPDATE materials SET field=4, depot=? WHERE item='ice'",
        [(cycles - 1) * 4],
    )?;
    db.execute(
        "UPDATE industry SET data=json_set(data,'$.due',json(?))",
        [serde_json::json!([[24000, "ice_processor"]]).to_string()],
    )?;
    db.execute(
        "UPDATE definitions SET catalog=?",
        [serde_json::to_string(&catalog)?],
    )?;
    drop(db);
    let mut s = Store::open(&path)?;
    let reply = s.submit(
        0,
        Batch {
            pilot: 0,
            request_id: agentic_space::store::request_id("last-load"),
            actions: vec![
                Action::Swap("longhaul".into()),
                Action::Undock,
                Action::Fly(Place::Field),
                Action::GatherTarget("ice".into()),
                Action::Fly(Place::Port),
                Action::Dock,
                Action::Trade("ice".into()),
            ],
        },
    )?;
    assert!(matches!(reply, Submission::Accepted(_)));
    let start = Instant::now();
    s.advance(500_000_000)?;
    let elapsed = start.elapsed();
    let view = s.stations();
    for id in ["ice_processor", "station_maintenance"] {
        assert_eq!(view["NewSol"]["facilities"][id]["completed"], cycles);
    }
    assert_eq!(view["NewSol"]["products"]["coolant"], 0);
    assert_eq!(view["NewSol"]["market"]["ice"]["stock"], 0);
    assert_eq!(s.state()["pilots"][0]["credits"], 1200);
    assert_eq!(s.due(), None);
    let size = std::fs::metadata(&path)?.len()
        + std::fs::metadata(path.with_extension("sqlite-wal"))?.len();
    drop(s);
    assert_eq!(Store::open(&path)?.stations(), view);
    println!(
        "{cycles} processing and {cycles} maintenance cycles in {elapsed:?}, zero backlog, DB + WAL {size} bytes"
    );
    Ok(())
}
