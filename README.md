<img src="assets/icon.svg" width="64" height="64" alt="">

# Latent Space

The war that shattered the galactic empire took Sol with it. You start at New Sol Gateway with one pilot, a ship and a chart of 2,500 star systems.

You control your fleet by writing code or giving an AI agent access to the SDK. The viewer shows where your ships are and what happens as they carry out your orders. Start with a mining run. Then decide what to automate.

**Early development.** Play locally on Linux or host a private multiplayer world. Development saves can break between versions. The official universe and Steam release are still in development.

## Fly your first trip

Use a recent stable Rust toolchain with Cargo, a C compiler, pkg-config, and the development packages for GTK 3 and WebKitGTK 4.1. The example below also uses Bash and Python 3.

```sh
git clone https://github.com/MatthewBlanchard/latent-space.git
cd latent-space
tools/package-linux.sh
./target/steam-linux/LatentSpace
```

Choose **Ask an agent** to copy a prompt for a local coding agent, **Download SDK** to write your own controller, or **Open viewer** to explore the galaxy. Select New Sol to see the system. Hover over a star on the galaxy map to trace a route.

To try a mining run without changing your save, open a second terminal at the repository root and run these commands once.

```sh
export LATENT_CLIENT="$PWD/target/steam-linux/LatentSpace"
mkdir -p target/first-trip
cd target/first-trip
"$LATENT_CLIENT" --export-sdk
python3 -m zipfile -e latent-space-sdk.zip sdk
cd sdk
bash trip.sh python --practice
```

Open the temporary viewer link printed in the terminal. Watch pilot 0 undock, collect ore, return to port and sell it. After about 33 seconds, expect `2000 0` for 20.00 credits and an empty hold. The practice world disappears when the script exits.

To fly in your saved sandbox, keep one local viewer open and run `bash trip.sh python` from the extracted SDK directory. This sends real orders to pilot 0. Start with an idle ship at New Sol Gateway.

## Build your controller

Edit `trips/trip.py` in the extracted SDK or pick another [starter](viewer/sdk.md#fly-your-first-trip). Python, JavaScript, TypeScript, Rust, Go and C# have runnable examples. There are [16 more generated bindings](viewer/sdk.md#generated-bindings) and a [JSON Lines interface](viewer/sdk.md#other-languages-and-agents) for other tools.

The SDK keeps a local copy of fleet state. Your controller can submit a queue, wait for a change, then decide what to do next. In a shared world, accepted orders keep running on the server after you disconnect.

## Where to go next

- [Explore the frontier](FRONTIER.md) to survey deposits, refine ore, trade with stations and build fuel depots beyond the 100 policed systems.
- [Host a private world](GUIDE.md#play-with-separate-orgs) to give each player a separate organization. Keep the single-user sandbox on loopback. Anyone who can reach its control socket can issue orders.
- [Read the player and developer guide](GUIDE.md) for browser play, queue examples, protocol details and design plans.
- [Check the benchmarks](PERSISTENCE.md) for measured performance, durability and remaining scale tests.

## Contributing

Bug reports are welcome. Include the revision, what you tried and what happened. Remove session files, credentials and private save data before sharing logs. To test a change, run `cargo test --locked --all-features` in a development shell without Steam release variables. With the Linux client built, Node 24 and Python 3 can run `node tests/desktop.mjs` to check SDK export, a complete trip and restart recovery.

## Licensing

Copyright © 2026 Agentic Space contributors. Latent Space, including its simulation, server and official viewer, is free software under the [GNU Affero General Public License version 3 only](LICENSE) (`AGPL-3.0-only`). You may use, modify, self-host and redistribute it under those terms, without warranty. Run `LatentSpace --license` to read the licenses offline.

The following project files and outputs are under the [MIT license](sdk/LICENSE) instead.

- The SDK in `sdk/`, its generated bindings, schemas, examples and exported documentation, including `viewer/sdk.md`.
- The protocol specifications in [Gameplay protocol](GUIDE.md#gameplay-protocol) and [Binary gameplay v1](GUIDE.md#binary-gameplay-v1), plus the Rust codecs in `src/wire.rs`, `src/wire_fields.rs` and `src/wire/`.
- The standalone client examples in `examples/` with extensions `.mjs`, `.py` or `.ts`, plus `examples/trip.rs`.

Choose your own license for independent controllers. Retain the MIT notice when redistributing SDK code. Third-party components retain their own licenses. See [SDK notices](sdk/NOTICE).

When distributing a build, provide its corresponding source under section 6 of the AGPL. If you run a modified version over a network, prominently offer all remote users free access to its corresponding source under section 13. Include the changes and scripts needed to build and install that version.
