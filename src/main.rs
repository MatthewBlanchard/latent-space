#[cfg(all(feature = "desktop", target_os = "linux"))]
mod sdk_host;
#[cfg(all(feature = "desktop", target_os = "linux"))]
mod sdk_install;
mod server;
use agentic_space::{Pilot, STARTER_TRIP, World};
fn main() {
    let n = match std::env::args().nth(1).as_deref() {
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        None | Some("--headless") | Some("--combat") => {
            return desktop().unwrap_or_else(|e| {
                eprintln!("{e:#}");
                std::process::exit(1)
            });
        }
        #[cfg(not(all(feature = "desktop", target_os = "linux")))]
        None => 1,
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        Some("--practice") => {
            return server::practice().unwrap_or_else(|e| {
                eprintln!("Practice session failed ({e:#})");
                std::process::exit(1);
            });
        }
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        Some("--sandbox-url") => {
            match sdk_install::sandbox_url() {
                Ok(url) => println!("{url}"),
                Err(e) => {
                    eprintln!("Sandbox discovery failed ({e})");
                    std::process::exit(1);
                }
            }
            return;
        }
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        Some("--sdk") => {
            if let Err(error) = sdk_host::run() {
                eprintln!("SDK session failed ({error})");
                std::process::exit(1);
            }
            return;
        }
        Some("--license") => {
            print!(
                "{}",
                concat!(
                    "Latent Space, Copyright (c) 2026 Agentic Space contributors\n",
                    "Game, server and viewer — AGPL-3.0-only, without warranty\n\n",
                    include_str!("../LICENSE"),
                    "\nSDK and protocol — MIT\n\n",
                    include_str!("../sdk/LICENSE"),
                    "\nThird-party notices\n\n",
                    include_str!("../sdk/NOTICE"),
                )
            );
            return;
        }
        Some("--export-sdk") => {
            if let Err(e) = std::fs::File::create_new("latent-space-sdk.zip")
                .and_then(|mut file| std::io::Write::write_all(&mut file, &server::viewer::SDK))
            {
                eprintln!("Unable to export latent-space-sdk.zip ({e})");
                std::process::exit(1);
            }
            return;
        }
        Some("race") => 2,
        Some("validate") => {
            let catalog = agentic_space::catalog::Catalog::configured().unwrap_or_else(|e| {
                eprintln!("{e:#}");
                std::process::exit(1)
            });
            for f in &catalog.stations.facilities {
                let rate = 3_600_000.0 / f64::from(f.cycle_ms);
                println!(
                    "{:?} / {} ({}) — {:.2} cycles/hour, {} funded",
                    f.station, f.name, f.id, rate, f.funded_cycles
                );
                if let Some(rule) = &f.maintenance {
                    println!(
                        "  {} startup runs, {} more per {} completion",
                        rule.initial_cycles, rule.cycles_per_service, rule.provider
                    );
                }
                for (item, n) in &f.inputs {
                    println!("  uses {:.2} {item}/hour", rate * f64::from(*n));
                }
                for (item, n) in &f.outputs {
                    println!(
                        "  produces {:.2} {item}/hour, buffer {}",
                        rate * f64::from(*n),
                        n * f.buffer_cycles
                    );
                }
            }
            for manager in &catalog.stations.managers {
                println!(
                    "{:?} manager — {} credits, {} bids, {} asks",
                    manager.station,
                    agentic_space::catalog::format_credits(manager.credits),
                    manager.bids.len(),
                    manager.asks.len()
                );
            }
            println!("Validated {} facilities", catalog.stations.facilities.len());
            return;
        }
        Some("backup") => {
            let Some(destination) = std::env::args_os().nth(2) else {
                eprintln!("Usage: agentic-space backup NEW_FILE");
                std::process::exit(2)
            };
            let source = std::env::var_os("AGENTIC_DB").unwrap_or_else(|| "agentic.sqlite".into());
            let cursor = agentic_space::store::backup(source.as_ref(), destination.as_ref())
                .unwrap_or_else(|e| {
                    eprintln!("{e:#}");
                    std::process::exit(1)
                });
            println!("Verified backup at cursor {cursor}");
            return;
        }
        #[cfg(feature = "steam-server")]
        Some("create-steam") => {
            let create = || -> anyhow::Result<()> {
                let path = std::path::PathBuf::from(std::env::var("AGENTIC_DB")?);
                anyhow::ensure!(!path.as_os_str().is_empty() && path.to_str() != Some(":memory:"));
                let args: Vec<_> = std::env::args().skip(2).collect();
                anyhow::ensure!(
                    args.len() == 2,
                    "Usage: agentic-space create-steam APPID SLOTS"
                );
                agentic_space::store::Store::create_steam(&path, args[0].parse()?, args[1].parse()?)
            };
            return create().unwrap_or_else(|e| {
                eprintln!("{e:#}");
                std::process::exit(1)
            });
        }
        Some(command @ ("create-shared" | "rotate-key")) => {
            return accounts(command).unwrap_or_else(|e| {
                eprintln!("{e:#}");
                std::process::exit(1)
            });
        }
        Some("combat") => {
            return server::drill(None).unwrap_or_else(|e| {
                eprintln!("Combat practice failed ({e:#})");
                std::process::exit(1)
            });
        }
        Some("serve") => {
            return server::run(None, None).unwrap_or_else(|e| {
                eprintln!("{e:#}");
                std::process::exit(1)
            });
        }
        _ => {
            eprintln!(
                "Usage: agentic-space [race|serve|combat|validate|backup NEW_FILE|create-shared NAME...|rotate-key NAME]"
            );
            std::process::exit(2)
        }
    };
    let catalog = agentic_space::catalog::Catalog::configured().unwrap_or_else(|e| {
        eprintln!("{e:#}");
        std::process::exit(1)
    });
    let mut world = World::with_catalog((0..n).map(|_| Pilot::new(0)).collect(), catalog);
    for id in 0..n {
        world.submit(id, &STARTER_TRIP).unwrap();
    }
    while let Some(r) = world.step() {
        println!(
            "{:>6} ms   pilot {}   {:<14} {:?}",
            r.at_ms,
            r.pilot + 1,
            r.action
                .map_or_else(|| format!("{:?}", r.weapon), |a| format!("{a:?}")),
            r.outcome
        );
    }
    println!("New Sol received {} ore", world.delivered());
    for (i, p) in world.pilots().iter().enumerate() {
        println!(
            "Pilot {}: {} credits, {} ore, {} pending, {}",
            i + 1,
            agentic_space::catalog::format_credits(p.credits()),
            p.ore(),
            p.pending(),
            if p.paused() { "paused" } else { "idle" }
        );
    }
}

fn accounts(command: &str) -> anyhow::Result<()> {
    use agentic_space::store::Store;
    use rand::{RngCore, rngs::OsRng};
    use sha2::{Digest, Sha256};
    use std::{fs::File, path::Path};
    let path = std::env::var("AGENTIC_DB")
        .map_err(|_| anyhow::anyhow!("set AGENTIC_DB to the shared save path"))?;
    anyhow::ensure!(
        !path.is_empty() && path != ":memory:",
        "a persistent path is required"
    );
    let names: Vec<_> = std::env::args().skip(2).collect();
    anyhow::ensure!(
        (1..=100).contains(&names.len())
            && names.iter().all(|n| (1..=48).contains(&n.len())
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))),
        "supply 1 to 100 names of 1–48 letters, digits, underscores or hyphens"
    );
    let lock = File::options()
        .create(true)
        .append(true)
        .open(format!("{path}.lock"))?;
    lock.try_lock()?;
    let mut secrets = std::collections::BTreeMap::new();
    let mut accounts = Vec::new();
    for name in names {
        let mut bytes = [0u8; 32];
        OsRng.try_fill_bytes(&mut bytes)?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        accounts.push((name.clone(), Sha256::digest(token.as_bytes()).into()));
        anyhow::ensure!(
            secrets.insert(name, token).is_none(),
            "duplicate account name"
        );
    }
    if command == "rotate-key" {
        anyhow::ensure!(accounts.len() == 1, "rotate one key at a time");
        Store::rotate_key(Path::new(&path), &accounts[0].0, accounts[0].1)?;
    } else {
        Store::create_shared(Path::new(&path), &accounts)?;
    }
    println!("{}", serde_json::to_string(&secrets)?);
    Ok(())
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
fn desktop() -> anyhow::Result<()> {
    use std::{
        env,
        ffi::{CString, c_char},
        path::PathBuf,
    };
    unsafe extern "C" {
        fn latent_window(url: *const c_char) -> i32;
    }
    anyhow::ensure!(
        !cfg!(all(feature = "steam-client", not(steam_release))),
        "Steam client requires tools/package-steam.sh and the Steamworks SDK"
    );
    let headless = env::args().nth(1).as_deref() == Some("--headless");
    let drill = env::args().nth(1).as_deref() == Some("--combat");
    let (tx, rx) = std::sync::mpsc::channel();
    #[cfg(steam_release)]
    let online = Some(server::bridge::Session::steam()?);
    #[cfg(not(steam_release))]
    let online = env::var_os("LATENT_WS")
        .map(|remote| server::bridge::Session::new(remote.to_string_lossy().as_ref()))
        .transpose()?;
    // Discovery is optional on read-only installations. Explicit paths still work.
    let _ = sdk_install::register();
    let thread = if drill {
        std::thread::spawn(move || server::drill(Some(tx)))
    } else if let Some(session) = online {
        if headless {
            return server::bridge::run(session, None);
        }
        std::thread::spawn(move || server::bridge::run(session, Some(tx)))
    } else {
        let path = if let Some(path) = env::var_os("AGENTIC_DB") {
            PathBuf::from(path)
        } else {
            let dir = sdk_install::directory()
                .ok_or_else(|| anyhow::anyhow!("Missing home directory"))?;
            std::fs::create_dir_all(&dir)?;
            dir.join("world.sqlite")
        };
        let path = path
            .into_os_string()
            .into_string()
            .map_err(|_| anyhow::anyhow!("Invalid save path"))?;
        if headless {
            return server::run(Some(path), None);
        }
        std::thread::spawn(move || server::run(Some(path), Some(tx)))
    };
    let Ok(url) = rx.recv() else {
        return thread.join().expect("viewer startup");
    };
    let url = CString::new(url)?;
    // GTK runs on the main thread and borrows the URL until the window closes.
    anyhow::ensure!(
        unsafe { latent_window(url.as_ptr()) } == 0,
        "No graphical display available"
    );
    Ok(())
}
