# Latent Space on Steam

## Player experience

Steam launches one Linux executable. The official viewer observes the fleet. **Ask an agent** and **Download SDK** give the player access to their own tools. Each local tool gets a separate grant for observation, selected pilots or the entire Org. **Get started → Tool access** shows active grants and revokes them without canceling accepted orders. All grants allow reading Org state. Only use trusted processes under your Linux account. They never need a Steam ticket, account password or publisher key.

After **Download SDK**, extract the ZIP and run `bash trip.sh python --practice` from the extracted folder. Run `bash trip.sh --help` to list the six first-class starters. See `languages.json` for all available bindings. The launcher starts a separate process of the same binary with a private temporary save and a loopback port. It prints a temporary viewer link and discards the save when the example exits. This explicit local mode never requests a ticket, connects to the shared service or uses an Org grant. Normal Steam startup and login failures never enter practice automatically.

The distribution build uses the AppID and secure WebSocket endpoint selected at build time. It ignores private-world login settings. A new upstream connection requests a fresh [Web API ticket](https://partner.steamgames.com/doc/api/ISteamUser#GetAuthTicketForWebApi) for the service identity `latent-space`. The client cancels the ticket when that link ends. A change of signed-in account ends the connection. Relaunch under the new account.

## Server setup

Use the AppID for the build being tested. Keep the publisher key on the server. Build from the repository root. Set `LATENT_STEAM_APP_ID` to the numeric AppID and `AGENTIC_DB` to a new persistent database path. The last argument to `create-steam` reserves 1–100 Org slots. Each starts with one pilot.

```sh
cargo build --release --locked --features steam-server --bin agentic-space
install -Dm755 target/release/agentic-space target/steam-server/latent-server
target/steam-server/latent-server create-steam "$LATENT_STEAM_APP_ID" 100
```

Run `target/steam-server/latent-server serve` with the same database path and supply `LATENT_STEAM_PUBLISHER_KEY` through the service's secret configuration. The listener uses 127.0.0.1 and port 4317 by default. Configure the deployment's TLS reverse proxy for WebSocket upgrades on `/ws`. The client requires a trusted certificate for the configured host. Keep the listener private and exclude frame contents from logs.

The server uses Valve's [publisher API key header](https://partner.steamgames.com/doc/webapi_overview/auth), [AuthenticateUserTicket](https://partner.steamgames.com/doc/webapi/ISteamUserAuth#AuthenticateUserTicket) and [CheckAppOwnership](https://partner.steamgames.com/doc/webapi/ISteamUser#CheckAppOwnership). Each login checks the AppID stored in the world. Only a verified SteamID with an active license can claim an Org. The player identity comes from the ticket response, including for shared licenses. The server commits the mapping before sending private state. Full worlds still admit returning players. This build checks entitlement on connection. It has no periodic entitlement check during an open session.

The server limits concurrent ticket checks to 16. An unavailable service, exhausted verification capacity, invalid ticket, missing entitlement or full roster denies new access. Denials do not grant a sandbox session. The service has no automatic slot expansion. Preserve the database and its account mappings in backups.

## Release licensing

Follow the [project licensing terms](../README.md#licensing). For each release, make the matching source and build scripts available at no extra charge alongside the binary download and verify the link as a player. For modified network deployments, show the source offer to remote users and check that it matches the deployed revision.

The Steam client embeds Valve’s proprietary redistributable. Before distributing that build, review the Steamworks terms and AGPL compatibility, including whether a linking exception from the copyright holders is needed. This project grants no such exception at present. Keep Valve’s SDK and credentials out of the public source archive.

## Client build

Use Linux x86-64 with the desktop build dependencies from the README, a C++ compiler and the Steamworks SDK. Set `LATENT_STEAM_SDK` to the SDK directory containing `public/steam` and `redistributable_bin`. Set `LATENT_STEAM_APP_ID` to the same AppID as the server and `LATENT_STEAM_URL` to the public `wss://` address ending in `/ws`.

```sh
tests/steam-client.sh
tools/package-steam.sh
```

The depot artifact is `target/steam-depot/LatentSpace`. The build embeds the Linux Steam API redistributable and loads it through an anonymous memory file. The current bindings target SteamUser023 and SteamUtils010. Run the export check above with the selected SDK. GTK 3 and WebKitGTK 4.1 remain system dependencies. Verify these libraries, memory-file loading, the SDK download and private session path in the target Steam runtime before shipping. Do not include SDK headers, server binaries, credentials, development AppID files or save files in the depot.

## Verification

- `cargo test --all-features --locked` runs a local HTTP fixture for ticket and entitlement responses, login through the game WebSocket, assignment races, capacity, restart, denial and Org isolation. Run it in a development shell without Steam release variables.
- `tests/steam-client.sh` checks symbols in the selected redistributable and exercises the native loader against a callback fixture. It needs the SDK path and does not start Steam.
- After building the server and running `tools/package-linux.sh`, run `node tests/steam-server.mjs` to check missing credentials, wrong saves, malformed logins and isolation from sandbox builds.
- Run `AGENTIC_BIN=target/steam-depot/LatentSpace node tests/practice.mjs` to verify the practice launcher, local viewer, cleanup and isolation without starting Steam. This checks the exact depot executable independently of online login.
- Live acceptance still requires a configured Steam Playtest, publisher credentials, a hosted endpoint and two licensed accounts. Verify installation, first login, separate fleets, an external order, account switching, reconnect after an interruption, settlement after closing the viewer and the same Org after relaunch. Confirm denied access with a revoked or expired ticket and check updates and uninstall through Steam.
