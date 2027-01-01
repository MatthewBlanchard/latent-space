//! Compare the same ore traffic with and without ice and a profitable export route.
mod fixture;
use agentic_space::{
    Action, Place, STARTER_TRIP, SingleCycle,
    store::{Batch, Store, Submission},
};
fn main() -> anyhow::Result<()> {
    for (ice, haul) in [(false, false), (true, false), (true, true)] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("economy.sqlite");
        drop(fixture::pilots(&path, 60)?);
        let mut s = Store::open(&path)?;
        let mut next_carrier = 0;
        for wave in 0..40 {
            let now = wave as u64 * 32500;
            s.advance(now)?;
            let mut batches = vec![Batch {
                pilot: wave,
                request_id: agentic_space::store::request_id("ore"),
                actions: STARTER_TRIP.to_vec(),
            }];
            if ice && wave % 2 == 0 {
                let extract = Action::Cycle(SingleCycle { item: "ice".into() });
                batches.push(Batch {
                    pilot: 40 + wave / 2,
                    request_id: agentic_space::store::request_id("ice"),
                    actions: vec![
                        Action::Swap("longhaul".into()),
                        Action::Undock,
                        Action::Fly(Place::Field),
                        extract.clone(),
                        extract,
                        Action::Fly(Place::Port),
                        Action::Dock,
                        Action::Trade("ice".into()),
                    ],
                });
            }
            if haul {
                let view = s.stations();
                let ask = &view["NewSol"]["market"]["maintenance_kit"];
                let bid = &view["Proxima"]["market"]["maintenance_kit"];
                if ask["supply"].as_u64().unwrap() > 0
                    && bid["demand"].as_u64().unwrap() > 0
                    && bid["lot_credits"].as_u64().unwrap()
                        > ask["lot_credits"].as_u64().unwrap() + 100
                {
                    let state = s.state();
                    while next_carrier < wave {
                        let pilot = next_carrier;
                        next_carrier += 1;
                        if state["pilots"][pilot]["credits"].as_u64().unwrap()
                            < ask["lot_credits"].as_u64().unwrap()
                        {
                            continue;
                        }
                        batches.push(Batch {
                            pilot,
                            request_id: agentic_space::store::request_id("export"),
                            actions: vec![
                                Action::Buy {
                                    item: "maintenance_kit".into(),
                                    max_lot_credits: 1600,
                                },
                                Action::Undock,
                                Action::Frontier(Box::new(agentic_space::frontier::Command::Jump(
                                    1,
                                ))),
                                Action::Dock,
                                Action::SellAt {
                                    item: "maintenance_kit".into(),
                                    min_lot_credits: 1600,
                                },
                            ],
                        });
                        break;
                    }
                }
            }
            assert!(
                s.submit_group(now, &batches)?
                    .iter()
                    .all(|b| matches!(b, Submission::Accepted(_)))
            );
        }
        s.advance(1_300_000)?;
        let state = s.state();
        let pilots = state["pilots"].as_array().unwrap();
        let sum = |key: &str| pilots.iter().map(|p| p[key].as_u64().unwrap()).sum::<u64>();
        let depot = &state["stations"]["NewSol"];
        let port = &state["stations"]["Proxima"];
        let cash = |site: &serde_json::Value| site["credits_remaining"].as_u64().unwrap();
        assert_eq!(sum("credits") + cash(port) + cash(depot), 500000);
        println!(
            "ice={ice} haul={haul}: {} unsold ore, {} plates in stock, {} kits assembled, {} used locally, {} used at Proxima, {} credits paid to pilots",
            sum("ore"),
            depot["products"]["plate"],
            depot["produced"]["maintenance_kit"],
            depot["used"]["maintenance_kit"],
            port["used"]["maintenance_kit"],
            agentic_space::catalog::format_credits(sum("credits"))
        );
        drop(s);
        assert_eq!(Store::open(&path)?.state(), state);
    }
    Ok(())
}
