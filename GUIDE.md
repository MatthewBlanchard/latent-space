# Latent Space player and developer guide

See the [quickstart](README.md) for your first trip. The [design notes](#what-to-keep-and-change-from-the-spacemolt-experience) include planned features and performance targets.

## Run the Linux client

Build with `tools/package-linux.sh` and launch `target/steam-linux/LatentSpace`. The package contains one executable with the viewer, multilingual SDK and local sandbox rules. It uses system GTK 3 and WebKitGTK 4.1 libraries. Building requires their development files, pkg-config, a C compiler and Rust. The viewer runs without Node or a separate server installation.

Choose **Ask an agent** to copy instructions for a local agent, **Download SDK** to save the bundled ZIP, or **Open viewer** to watch. **Get started** reopens these options. You can also run `LatentSpace --export-sdk` from a writable directory. Extract the ZIP and read its README. Keep the client running while your tools are connected. Use `LatentSpace --sdk TARGET` for [JSON Lines](viewer/sdk.md#other-languages-and-agents), passing the sandbox WebSocket URL or private tool session path. The [first-class SDKs](viewer/sdk.md#first-class-sdks) cover Python, JavaScript, TypeScript, Rust, Go and C#. A further 16 languages have [generated bindings](viewer/sdk.md#generated-bindings). The ZIP lists both tiers in `languages.json`. JavaScript and TypeScript use Node 24 in process. The remaining bindings launch the adapter and automatically find the last client launched under the same Linux user through `$XDG_DATA_HOME/latent-space/sdk-v1` (normally `~/.local/share/latent-space/sdk-v1`). To override it, set `LATENT_CLIENT` to the absolute executable path. If the launcher cannot be registered the bindings use `LatentSpace` on PATH.

By default the prototype runs a local world in the client process. To join a persistent shared world, follow [Connect the official client](#connect-the-official-client). It saves to `$XDG_DATA_HOME/latent-space/world.sqlite` (normally `~/.local/share/latent-space/world.sqlite`). Closing the client stops the local service. Run `node tests/desktop.mjs` with Python 3 available to test the packaged executable, SDK export, an external controller and restart recovery.

## Watch in the browser and connect your own tools

Run `./play viewer` and open [Latent Space](http://127.0.0.1:4317/). The local server keeps your world in `agentic.sqlite`. Use `AGENTIC_DB` for a different save and `AGENTIC_PORT` for a different port. The browser needs no build step. Close it whenever you want. Queues continue while the server runs.

Ask an agent to inspect your pilots, choose a route and queue the actions. The [ops command](ops) uses the JavaScript SDK and Node 24. It accepts commands against the same running world. For example, with a fresh save and pilot 0 docked at New Sol Gateway, the terminal workflow is

```sh
./ops status
./ops system "New Sol"
./ops inspect 0
./ops queue 0 first-trip '["Undock",{"Fly":"Field"},"Gather",{"Fly":"Port"},"Dock","Sell"]'
./ops watch
```

Watch prints an initial status and streams events until Ctrl+C. Keep the request ID and payload unchanged on retries. Use a new ID for a new operation. To edit a queue, inspect it first and use its current revision, for example `./ops edit 0 pause-1 '{"revision":1,"change":"Pause"}'` when the revision is 1. The server rejects stale edits. Your tool makes the decisions. The viewer only observes.

The viewer opens on the galaxy. Select a star, a search result or a pilot in Ships to enter a system. **Back to galaxy** in the upper left restores your previous map view.

In System, drag to rotate the WebGL 2 camera and Shift-drag to pan. Objects use illustrative sizes and orbits. Docked ships in your pilot roster circle their dock in the viewer. The dock label counts each hull type. Hover over a ship to identify it and click to inspect its pilot. These orbits are visual only and the ships remain docked. The galaxy overview emphasizes junctions and lanes used by many sampled shortest paths. Brightness reflects the lane network, independent of actual ship traffic. Zoom in for local connections. In Galaxy, drag to pan. Right-drag or Shift-drag to orbit around the star nearest the center of the view. In both views, panning moves the camera along the plane and keeps the grabbed point on that plane under the cursor. The skybox rotates with the camera. The system overview and SDK expose chart coordinates as `x`, `y` and `z`. Height (`z`) is visual only. It stays fixed across restarts and has no effect on lanes, travel time or fuel use. Use the 2D button for a flat chart and 3D to return to perspective. Hover over a star to trace a shortest permanent-lane route from the current system, and click to enter. Search by name or ID. Scroll to zoom and click the percentage to reset the camera.

Ships shows a pilot's current location, cargo, fuel and pending queue. Activity shows the last 100 events seen by this tab. The browser reconnects with a fresh snapshot after interruptions.

The viewer uses the local read-only `/watch` stream. The separate `/ws` endpoint accepts commands. This local build trusts the operator with every pilot in the save and should stay on loopback. The sandbox has no account isolation. Test the terminal and observer together with `cargo build --release --locked --bin agentic-space && node tests/viewer.mjs`.

## Play with separate Orgs

Use a new save for a private game. Choose 1–100 unique account names at creation. Each starts with one pilot in its own Org. The first account owns pilot 0, the second owns pilot 1, and so on. The roster is fixed for this build.

```sh
cargo build --release --locked --bin agentic-space
export AGENTIC_DB=shared.sqlite
umask 077
target/release/agentic-space create-shared alice bob > "$HOME/latent-keys.json"
target/release/agentic-space serve
```

Choose an unused path for the key file. Creation writes a JSON object containing one random bearer token per name. The save stores only SHA-256 digests. Keep the file private and give each player only their own token. Anyone with access to the server files or operator account is trusted. Use separate client environments with a private tunnel to the loopback server for remote players. There is no built-in TLS or public signup.

In a player terminal, load that player's token at the prompt and inspect their fleet.

```sh
read -rs LATENT_TOKEN
export LATENT_TOKEN
./ops status
./ops inspect 0  # Alice
./ops queue 0 trip-1 '["Undock",{"Fly":"Field"},"Gather",{"Fly":"Port"},"Dock","Sell"]'
./ops watch
```

Bob can run the same trip with pilot 1. Both compete for the same demand. The [fleet SDK](examples/fleet.mjs) connects with `fleet(url, token)`. Await `game.ready`, then use `game.pilotIds()`, `game.pilot(id)` and `game.fresh`. The server selects the authenticated protocol from the save on every restart. It disables the sandbox viewer and unrestricted command socket for shared worlds. Unset `LATENT_TOKEN` before using the sandbox again.

To replace a lost key, stop the server and run `target/release/agentic-space rotate-key alice` with the same `AGENTIC_DB`. Store the replacement securely. Restoring a backup also restores its credentials. Run `node tests/shared.mjs` after the release build to verify isolation, key rotation, restart, retries and contested settlement.

### Connect the official client

Launch the [Linux client](#run-the-linux-client) from the player terminal with the server or private tunnel listening on 127.0.0.1. Use the individual player key from the shared world. Replace 4317 with the server port if needed.

```sh
read -rs LATENT_TOKEN
LATENT_TOKEN="$LATENT_TOKEN" LATENT_WS=ws://127.0.0.1:4317/ws target/steam-linux/LatentSpace
unset LATENT_TOKEN
```

The desktop client connects to the existing server without opening a local save. **Ask an agent** creates a prompt with the SDK address and a private session path. **Download SDK** saves the starter files without granting access. Use **Tool access → Add a tool** to create a session for your own controller. Each grant asks which pilots the tool may control. Pass the private session path to your [chosen binding](viewer/sdk.md). In JavaScript, `local(path)` from `local.mjs` returns the fleet SDK for this Org. The viewer and your tools share one authenticated connection to the server. Each tool receives its own command replies. Opening another tool uses the client's cached state when available. The server runs accepted orders even if every client disconnects.

The read-only viewer can inspect its own queues. Its key cannot authorize edits or submissions. The desktop process signs in with the account key. Local tools use separate session credentials. Choose **Get started → Tool access** to review, add or revoke a tool. Each grant lets the tool read the Org feed. Choose read-only access, control of selected pilots or control of every current and future pilot. The default selects the first pilot. Revoking a grant disconnects all users of that file without canceling accepted orders. Each client launch supports 256 grants, including revoked ones, to avoid reusing paths. Use only trusted tools. Processes running as the same Linux user can read each other's files. Keep session contents private. The path under `/proc` disappears when the client exits. A new launch issues new session keys. The terminal login is for private worlds. The [Steam build](STEAM.md) signs in through the desktop process.

For browser testing, add `--headless` and open the viewer address in the printed owner file. Keep that file and URL private because they allow issuing new grants. Run `node tests/bridge.mjs` after packaging to check two-player isolation, an external controller, read-only enforcement, retries, client restart and settlement. Run `node tests/multiplex.mjs` to verify [one upstream connection](PERSISTENCE.md#shared-desktop-connection) with concurrent tools, a late join, dropped link and rotated key. Use the same build on the desktop and server.

### Run two autonomous trading partners

Run `node tests/partners.mjs` after the release build for a disposable two-Org game. Both pilots mine iron, sell into the same station bids and refine ore. Each round one pilot makes three parts and posts an ask. The other buys them, then they trade roles. Each controller uses its own authenticated connection and reads its own inventory and the public market. When the station stops buying iron, the pilots draw on savings and reuse stored ore.

To watch each side independently, start a fresh shared save with exactly two players. In two separate Node 24 terminals, load each player's token as above and run `node examples/partners.mjs` in both within a few seconds. Each prints four rounds of balances in hundredths and holdings, then lists its remaining parts at 0.80 credits and plates at 8 credits per unit. Private buyers and funded station bids can fill these orders after the controller exits. The station account holds proceeds until the pilot queues `{"Frontier":"Collect"}`. This example assumes fresh pilots, the default rules and no other operators. Its request IDs are fixed so use a new save for a new run.

The [controller](examples/partners.mjs) uses `await game.waitFor(predicate, timeoutMs)` to make decisions without network polling. A synchronous predicate reads the local cache and returns a truthy result when ready. It runs only while the session is fresh, including after reconnect. The default timeout is 60 seconds. A thrown error, timeout or session close rejects the wait. For a lost acknowledgment, `game.queueMany(batches, { retryDisconnect: true })` retries the original encoded submission once after reconnect. If that retry also fails, retain the original request IDs and payload for recovery.

See the [economic measurements](PERSISTENCE.md#autonomous-trading-partners) for the effects of reusing stored ore and the [civilian sales test](PERSISTENCE.md#civilian-purchases-of-finished-goods) for public procurement and restart verification.

## Pick a language and fly

For Steam and shared play, extract **Download SDK** and run `bash trip.sh python --practice` for a temporary world. The same executable runs the practice server on a separate port. The launcher prints a viewer link. The trip uses no shared credentials, issues no orders to your Org and leaves your saved sandbox untouched. Test with `node tests/practice.mjs`.

For the local sandbox, extract **Download SDK** and run `bash trip.sh python` with a single local sandbox viewer open. The launcher uses `LatentSpace --sandbox-url` to discover the live port. With more than one viewer open, give the URL explicitly, for example `bash trip.sh python ws://127.0.0.1:4317/ws`. Substitute any of the [six starter languages](viewer/sdk.md#fly-your-first-trip). The launcher builds the selected example and runs it for sandbox pilot 0. The exported `starters.json` lists the editable controllers and exact command arguments for both modes. Live viewers hold locked markers in the local data directory under `latent-space/viewers-v1`. A shared viewer records only its presence. Discovery ignores unlocked entries after a crash. Run `node tests/discovery.mjs` to check concurrent viewers, explicit targeting, shared session isolation and recovery.

Run one command from this checkout. Your pilot flies to the field, gathers until full and sells the ore. In about 32 seconds after startup you should see **20 credits, 0 ore aboard**.

| Edit this example | Run it | Client requirement |
| --- | --- | --- |
| [TypeScript](examples/trip.ts) | `./play ts` | Node 24+ |
| [Python](examples/trip.py) | `./play python` | uv |
| [Rust](examples/trip.rs) | `./play rust` | Cargo |
| [JavaScript](examples/trip.mjs) | `./play js` | Node 22.4+ |

The local launcher needs Bash and a current Rust toolchain to run the server. Cargo builds it on first use. The Python example uses uv to install its WebSocket dependency automatically. Each run starts a disposable world on a free local port and removes it on exit. No database configuration, account, npm install or second terminal is needed.

Run `./play frontier` for a second example that mines, sells, manufactures and loads freight with a single queue. See [Frontier gameplay](FRONTIER.md) for markets, jump lanes, production, fleet growth and combat.

### Credits and exact amounts

One credit equals 100 hundredths. Wallets, accounts and escrow balances use unsigned 64-bit integers. The maximum wallet holds **184,467,440,737,095,516.15 credits**. Prices, fees, budgets, limits and receipts in the SDK, data packs and binary protocol use integer hundredths. For instance, a `price` of 125 means 1.25 credits per unit. Unit prices are bounded separately from balances.

The viewer and example clients show decimal credits. For the JavaScript SDK, import `credits` and `formatCredits` from `examples/client.mjs`. Use `credits("1.25")` when entering an amount and `formatCredits(pilot.credits)` when displaying it. The SDK reads safe integers as numbers and larger integers as BigInt. For arithmetic across the whole range, convert both operands with `BigInt` first. The SDK decodes large integers directly from [binary packets](#binary-gameplay-v1). Unsafe Number inputs are rejected. Prices are exact to two decimal places. An insufficient balance or wallet overflow pauses a transfer before goods move.

Run `node tests/credits.mjs` with the fleet release build to check maximum balances, overflow, restart and both clients.

### Connecting to an existing server

Players should only need their language runtime and a server address. The launcher is for local development. For example, connect Python directly with `uv run --script examples/trip.py ws://127.0.0.1:4317/ws`. The other examples also accept the socket URL as their first argument. These are working protocol examples. See the [packaged SDK](viewer/sdk.md#choose-your-language) for supported languages and setup.

For a persistent local world, run `cargo run -- serve`. Repeating an example on the same world reuses the same trip ID. Set `AGENTIC_DB` to a new path for a fresh world and `AGENTIC_PORT` to change the port. For an accelerated in-memory simulation use `cargo run` or `cargo run -- race` for two pilots competing for one buy order.

### Items, ships and gathering

Edit [items](data/items.json), [ships](data/ships.json) and [modules](data/modules.json) before creating a world. Set `AGENTIC_DATA` to an alternate directory containing those files. IDs use lowercase letters, digits and underscores. Choose exactly one default ship. Every referenced module must exist.

Ask for `{"id":"defs","op":"catalog"}` to discover the definitions. Cargo uses volume. Each resource specifies units per cycle, field stock, depot demand, sale lot size and price. Each ship has a hold, fuel capacity, flight and gather times, and a fixed module loadout. Swap starter ships at New Sol’s station (`Port`). Cargo and fuel must fit and transfer unchanged.

| Resource | Required module | Example hull |
| --- | --- | --- |
| Iron ore | None | Kestrel |
| Water ice | Cryogenic scoop | Longhaul |
| Prism crystal | Crystal resonator | Burrower |

Queue `"Gather"` once. Each cycle extracts one eligible resource, rotating through item IDs in sorted order. The Kestrel can gather ore. The Burrower can collect ore and prism, and the Longhaul can collect ice and ore. The final cycle takes only whole units that fit and remain in the field. When no eligible unit fits or remains, the queue continues automatically.

To focus on a single resource, use `{"GatherTarget":"prism"}`. The ship must have both the required equipment and a module whose `targets` matches the item. The bundled resonator targets prism, the cryogenic scoop targets ice and the ore separator targets ore. The Burrower can collect ore in a mixed hold but has no separator to isolate it.

Each cycle reports `receipt.moved` and keeps the same action ID. While another cycle is scheduled or paused, `receipt.continuing` is true. Canceling preserves previous yields. A Burrower gathering without a target from a fresh field collects five ore, one prism, then one ore to fill twelve volume units.

Run a starter ore sale first to fund refueling. The Burrower carries 1,200 fuel but inherits only the fuel left in the previous ship. Top off before the crystal run.

```json
{"id":"p","op":"queue","batch":{"pilot":0,"request_id":"crystals-1","actions":[{"Swap":"burrower"},"Undock",{"Fly":"FuelDepot"},"Dock","Refuel","Undock",{"Fly":"Field"},{"GatherTarget":"prism"},{"Fly":"Port"},"Dock",{"Trade":"prism"}]}}
```

Gather checks the current ship at execution. Missing equipment pauses the queue with `MissingModule` and the required module ID. Unknown IDs reject the entire batch. `{"Gather":"ore"}` and `"Mine"` run one fixed cycle. They respect targeting modules. `"Sell"` refers to ore. Run `cargo build && node tests/catalog.mjs` to test a customized world and restart.

### NPC facilities

Add one object to the `facilities` array in [data/stations.json](data/stations.json). For example, this workshop would compete with the repair yard for ore at New Sol.

```json
{
  "id": "hull_shop", "name": "Hull workshop", "station": "NewSol",
  "inputs": { "ore": 10 },
  "outputs": { "hull_panel": 2 },
  "cycle_ms": 45000, "funded_cycles": 30, "buffer_cycles": 3
}
```

Run `cargo run --locked -- validate` to check the pack and see maximum hourly input and output rates without opening a world. With a built binary use `target/debug/agentic-space validate`. Start a **new** save to try edits, for example `AGENTIC_DB=workshop.sqlite target/debug/agentic-space serve`.

The example makes two panels per 45 seconds and stops at six panels. To use them, add a second facility at New Sol with `"inputs": {"hull_panel": 2}` and omit its outputs. The second facility starts when the first batch arrives. No client commands are required between steps.

- **Station and funding.** Choose `NewSol` or `Proxima`. IDs must be unique across the pack. A facility has one production line and a finite number of funded cycles. Set `funded_cycles` to zero to disable work and purchases. Each cycle reserves its inputs until completion. Available raw material purchases are limited by local storage and remaining funded requirements across all local recipes. Base prices and lot sizes come from items.json. Managed stations only bid for listed inputs. The station pays on delivery. Failed sales leave the cargo aboard and pause the queue.
- **Inputs and outputs.** Raw inputs must fit the item’s `depot_demand` storage limit and use whole sale lots. Outputs define station-local intermediates with one producer per product at each station. To make an output tradable, declare it as a manufactured item in items.json with zero field stock and yield. Multiple inputs and outputs are allowed. Each output stores up to `buffer_cycles` batches, default one. A full buffer blocks the whole recipe. A job without outputs is final consumption. Products absent from items.json stay inside the station.
- **Competition.** Catalog order gives priority when idle jobs contend for the same stock. Deadlines break ties by facility ID, before pilot sales. Check that upstream production, buffer sizes and downstream demand work together. Validation checks references, impossible single batches, cycles, timing and arithmetic. It cannot guarantee that every funded job gets supplies.

### Maintenance and NPC markets

New worlds run the following chain from [stations.json](data/stations.json). Ten ore make a plate. Four ice make two coolant. A plate and one coolant make two maintenance kits. New Sol keeps one for local service and offers surplus to haulers. Proxima imports the same kit. Both stations have specialist jobs that use prism. The common kit requires no rare inputs.

Each facility can name a local maintenance provider. For instance, `"maintenance": {"provider":"station_maintenance","initial_cycles":2,"cycles_per_service":1}` allows two startup runs and unlocks one additional run per completed service. One service covers every subscribed facility at that station. Service credits accumulate and are capped by funded work. Without kits, a line eventually reaches `needs_maintenance`. No periodic checks or upkeep timers run when work is blocked. Startup allowances let the line make its first kits. Set them high enough for the recipes you choose.

Each manager starts with a finite credit balance. Sales transfer money back to the manager. Purchasing stops when the cash, target inventory, funded work or output buffer is exhausted. Orders share the wallet and settle in execution order. Quotes are indicative until the action executes.

- `bids` buy inputs up to a target quantity. A band's first number is a stock threshold and its second is a percentage of the item's base price. The highest applicable threshold wins. Set `signal` to a local output ID to price against downstream inventory. For example, New Sol pays 20 credits per ten ore when it has no plates and 15 with one plate. It stops bidding when the plate buffer fills.
- `asks` sell only finished manufactured goods above the local reserve, excluding inputs committed to active jobs. The configured price floor gates exports. A line idles at `below_export_floor` if another batch would price below the floor and the reserve is covered. This uses a configured cost estimate. The manager does not infer costs from trade history.
- `lot_credits` is the integer settlement price for one whole lot. Pricing rounds down once per lot with a 0.01 credit minimum per lot. Unit quotes are rounded to the nearest hundredth for display. `demand` and `supply` are quantities in units. A price without available quantity is not an executable order.

For a funded pilot docked at New Sol with room and fuel, these queue entries buy one kit, haul it and sell it with price protection.

```json
[
  {"Buy":{"item":"maintenance_kit","max_lot_credits":1600}},
  "Undock", {"Frontier":{"Jump":1}}, "Dock",
  {"SellAt":{"item":"maintenance_kit","min_lot_credits":2000}}
]
```

The original `Sell` and `Trade` commands sell at the current bid. A failed limit check pauses the queue with `PriceChanged` and leaves inventory and credits untouched. Successful trades include `receipt.fill`. Manufactured cargo supports ordinary storage and transfers. Station `used` and `produced` counters distinguish plate production from final kit consumption. See the [balance experiment](GOVERNMENT.md#maintenance-kit-experiment).

After a fresh subscription or fleet SDK startup, these reads use local state.

```js
client.facility("ice_processor") // recipe, status, completed cycles and due_ms
client.station("NewSol").market.maintenance_kit // supply, ask and lot_credits
client.station("Proxima").market.prism // stock, demand, lot and credits_per_unit
```

Statuses include `waiting_inputs`, `needs_maintenance`, `running`, `below_export_floor`, `output_full` and `finished`. The server emits `facility_completed` with facility ID, station, inputs and outputs. The New Sol yard emits `repair_completed`. The SDK merges station changes and keeps cleared deadlines as null. Run `cargo build && node tests/market.mjs && node tests/facilities.mjs && node tests/stations.mjs` for custom production and station WebSocket tests. See [ore intake and recovery](GOVERNMENT.md#repair-yard-experiment) and [performance](PERSISTENCE.md#data-driven-facilities).

### Flight cost and speed

After a fresh `subscribe` or `state`, call `client.travel("burrower")` to read `{ flight_ms: 6500, fuel_cost: 30, jump_fuel: 150 }` locally. The fleet SDK has the same lookup after `ready`. Use the hull active when the action executes.

| Hull | Tank | Jump fuel | Jump range | Full flight | Short flight | Full flight time |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Kestrel | 1,200 | 100 | 12 | 20 | 10 | 5 s |
| Burrower | 1,200 | 150 | 8 | 30 | 15 | 6.5 s |
| Longhaul | 4,008 | 167 | 24 | 34 | 17 | 8 s |
| Excavator | 1,600 | 200 | 8 | 40 | 20 | 8 s |
| Atlas | 2,400 | 150 | 16 | 30 | 15 | 5.653 s |

Range assumes a full tank and consecutive jumps. Leave fuel for local flights. A Kestrel can jump 11 times and still reach a depot. From a full tank it can also make 29 round trips to a distant field and still fly to the local pump.

Use `system.travel(fromPOI, toPOI, client.travel("burrower"))` for local quotes. Jump cost is `ceil(100 × mass_t / fuel_efficiency)`. Full local flights cost one fifth of a jump and take `520000 / speed` milliseconds. Within 160 map units, flights take a quarter of the full time and cost half the full flight fuel. Round each step up. Cargo only uses hold volume. Insufficient fuel pauses the queue with location, cargo and fuel unchanged. Drive stats must be positive integers and one jump must fit in the tank.

### Refueling

Dock at a fuel depot to refill. Reserve enough fuel for the flight there. A Kestrel can sell ten ore at New Sol, fly to the depot and refill in one queue.

```json
{"id":"depart","op":"queue","batch":{"pilot":0,"request_id":"return-1","actions":["Sell","Undock",{"Fly":"FuelDepot"},"Dock","Refuel"]}}
```

The server calculates the top-off at execution. It takes 250 ms. NPC depots charge 0.01 credits per unit. A 50-unit top-off at 0.03 costs exactly 1.50 credits. A single unit can be bought or sold. Player depots can set a price or reserve stock for their Org. A full tank succeeds for zero credits. A shortage of funds or stock pauses the queue without changing the tank or wallet. The result includes `receipt.refuel` with the actual `units` and `credits` spent.

After synchronization, `client.refuelQuote(pilotState)` estimates the top-off locally, including tanker capacity. A missing or private pump returns a null credit estimate for visitors. Check `system.fuelDepot.stock` separately. Pump stock, personal reserves, Org reserves and station inventories are independent. See [fuel logistics](FRONTIER.md#fuel-logistics) for delivery, storage and direct sales.

### Station storage and cargo transfers

Each station and outpost has separate personal and Org storage. An outpost is a dockable warehouse. Miners can deposit ore there for haulers to collect. Stations host markets. Fuel depots sell directly from their pumps. Only docked pilots can move goods. Depositing at Port leaves the goods at Port until someone hauls them away. Storage has no volume limit or fee in this prototype. Ship holds still enforce the combined volume of the entire list.

Each example below is one action in a queue. The pilot executing the action supplies the station, ship and Org. A direct transfer names the receiving pilot. Both pilots must belong to the same Org and dock at the same station or outpost for cargo, or the same fuel depot for loose fuel.

```json
{"Deposit":{"storage":"personal","items":[{"item":"ore","quantity":5},{"item":"ice","quantity":"all"}]}}
{"Withdraw":{"storage":"org","items":[{"item":"ore","quantity":5},{"item":"ice","quantity":2}]}}
{"Transfer":{"to":1,"items":[{"item":"ore","quantity":"all"},{"item":"ice","quantity":1}]}}
```

- Use 1–64 distinct catalog items per action. Use a positive integer or `"all"` for each quantity. Duplicate items, zero quantities and unknown items reject the submitted queue batch.
- Each list takes 250 ms. The server resolves `"all"` against that item's source balance at execution. An empty source, insufficient stock, wrong location or insufficient space moves nothing and pauses the queue. The server never silently trims an order to fit. Separate actions settle independently.
- A successful result includes `receipt.moved` with exact quantities, the acting pilot's updated state, and `inventory` with the other endpoint's key and replacement value. An empty storage value clears that bin. Snapshots expose nonempty bins under `storage`, keyed like `Port/personal/0` or `Outpost/org/0`.
- In a shared world, `client.personalStorage("Port", 0)`, `client.orgStorage("Port")` and `client.pilot(1)` read the SDK cache. The sandbox remains a trusted, single-controller sandbox. Both starting pilots belong to Org 0. Personal ownership restricts which pilot can withdraw. It does not hide the inventory from the controller.

Run `cargo build --locked && node tests/storage.mjs` for a two-pilot example that gathers ore and ice, stores them, restarts, retries, moves them through shared storage and hands them back directly.

### Managing a live queue

The JavaScript client and fleet SDK expose the same controls. The server assigns stable action IDs per pilot. A new acceptance includes `first_id` and `revision`. Each result carries `receipt.action_id` and the new `pilot_state.revision`. Use the revision from the event or acceptance you are acting on. Inspect the full queue only when you need the pending list.

```js
const q = await client.inspectQueue(0);
if (q.paused && q.failure?.MissingModule) {
  await client.editQueue({
    pilot: 0,
    revision: q.revision,
    request_id: crypto.randomUUID(),
    change: { Replace: ["Gather", { Fly: "Port" }, "Dock"] },
  });
}
```

This example assumes the pilot is at the field. Save the entire edit before sending if you need to retry after a disconnect. An identical retry returns the original acknowledgment. Use a fresh request ID for each new decision.

| Change | Effect |
| --- | --- |
| `"Pause"` | Finish the current action or gathering cycle, then hold the remaining queue. |
| `"Resume"` | Retry the paused head, or undo a pending pause without resetting its deadline. |
| `"Skip"` | Drop the paused head and resume the next entry. |
| `{"Cancel":3}` | Cancel action ID 3, including an unfinished active step. Other IDs stay unchanged. A paused queue stays paused if work remains. |
| `"ClearTail"` | Preserve the head and its deadline. Cancel all following entries. |
| `"Clear"` | Stop outstanding work and empty the queue. |
| `{"Replace":["Undock",{"Fly":"Field"},"Gather"]}` | Atomically cancel unfinished work and start a validated replacement of 1–256 actions. |

The server commits any actions already due before applying an edit. Completed work and cargo stand. A stale edit returns `stale_revision` with the current revision. A late cancellation distinguishes `already_completed`, `already_cancelled` and `unknown_action`. JavaScript helpers reject with `error.code`. Inspect returns `entries`, `paused`, `failure`, `pause_after`, `due_ms` and `revision`.

The normal socket uses `{"id":"i","op":"inspect_queue","pilot":0}` and `{"id":"e","op":"edit_queue","edit":{"pilot":0,"revision":1,"request_id":"pause-1","change":"Pause"}}`. Successful edits publish a `queue_edited` event. For a full test of cancellation, stale revisions, restart, authorization and recovery, build the debug server and the release fleet fixture, then run `node tests/queue.mjs`.

### Gameplay protocol

Connect to `ws://127.0.0.1:4317/ws`. Send one [binary command](#binary-gameplay-v1) per message, up to 64 KiB. The examples below show decoded objects. All pilots share the same socket. HTTP only upgrades the socket and serves `GET /health`. See [the small browser and Node client](examples/client.mjs).

```json
{"id":"a","op":"subscribe"}
{"id":"b","op":"queue","batch":{"pilot":0,"request_id":"trip-1","actions":["Undock",{"Fly":"Field"},"Gather",{"Fly":"Port"},"Dock","Sell"]}}
{"id":"c","op":"state"}
```

- Give each in-flight command a unique string `id`. Match responses by ID even when events arrive between replies. Success returns `{"type":"reply","id":"c","data":...}`. Errors carry `type`, `id`, `code` and `message`. Malformed frames without a usable ID return a null ID.
- Send up to 128 pilot batches in one message with `{"id":"fleet","op":"queue_many","batches":[...]}`. Each element uses the same batch fields as `queue`. The reply lists `accepted`, `invalid` or `"conflict"` in input order. Invalid batches do not block other pilots. Storage failures roll back the group. The 64 KiB message limit still applies.
- A queue submission has a separate durable `request_id` scoped to the zero-based pilot ID. Send 1–256 actions. If disconnected before acknowledgment, retry the same batch with a new transport ID. The original acceptance is returned. Changed actions produce `request_conflict`.
- `subscribe` returns a snapshot and then pushes `{"type":"event","data":...}` messages for subsequent accepted batches, edits and results. Store the last processed event's `data.cursor`. A queue reply may repeat an acceptance, so advance the event cursor only from the subscription. Use `state` for a one-off snapshot.
- Full snapshots include each pilot's `queue`. In new result events, read `pilot_state.pending`, `next_action`, `queue_cursor` and `queue_end` instead of the queue array. The per-pilot cursor points to the next unfinished action. The end position is exclusive. These positions are separate from the global event cursor.
- Reconnect with `{"id":"d","op":"subscribe","after":4}` to replay events starting at 5 and continue live. A new subscription replaces the previous one. On `invalid_cursor`, subscribe without `after` for a fresh snapshot. Send `{"id":"e","op":"unsubscribe"}` to stop events without stopping queued actions.

SQLite commits changed pilots, material balances, deadlines, the simulation clock and ordered events together. A separate durable receipt preserves retry behavior after the last 100,000 events roll out of replay history. See [storage and recovery](PERSISTENCE.md). Simulation time resumes at the last committed event after a restart. Uncommitted elapsed time and downtime do not advance the world. Run `cargo build && node tests/restart.mjs` to verify two pilots sharing one socket, two process kills and one payout.

The local sandbox protocol has no user authentication or Org permissions. Shared worlds use the authenticated fleet protocol. The server still serializes writes through one SQLite connection. Request receipts are retained indefinitely. Sustained mixed-workload tests remain planned.

### Binary gameplay v1

All gameplay WebSockets use binary frames. Use the SDK for normal play. To inspect a packet, pass the bytes to `decode` in [wire.mjs](examples/wire.mjs) or call `inspectPacket` in [fleet.mjs](examples/fleet.mjs) on a fleet delivery. The SDK handles the chart separately. The [Rust codec](src/wire.rs) and [Python example codec](examples/wire.py) use the same field IDs. Run `python3 tools/wire_fields.py` to regenerate the field tables. Field order determines IDs. Append fields to keep IDs stable.

The first byte selects the record format.

| Tag | Payload |
|---|---|
| 0, 1 | [Market delta or full book](FRONTIER.md#market-transport) |
| 2 | LZ4 gameplay record or private batch |
| 3 | LZ4 market record |
| 4 | LZ4 static chart |
| 5 | One gameplay value |
| 6 | A sequence of length-prefixed records |

Commands start with tag 5. Each LZ4 block starts with a four-byte little-endian decoded length, capped at 1 MiB for feed records and 32 MiB for the chart. The chart has its own cache key. Batch lengths and counts use unsigned base-128 integers with the low seven bits first. Each batch member includes its own tag. The fleet SDK decodes the whole batch before applying any change.

A gameplay value starts with one byte. Tags 0 through 2 mean null, false and true. Tags 3 and 4 carry an unsigned integer or a negative integer's magnitude. Tag 5 carries a little-endian finite f64. Tag 6 holds a UTF-8 byte count and text. Tags 7 and 8 hold counted objects and arrays. Tags 9 through 255 represent integers 0 through 246 directly. Object keys use a numeric field ID starting at 1. ID 0 introduces a length-prefixed UTF-8 key for dynamic names. Integers span signed i64 negatives and the full positive u64 range. The JavaScript decoder returns BigInt outside the safe integer range.

The server rejects malformed commands, excessive nesting, duplicate fields and trailing data. Text commands cannot enqueue work. The ordinary socket returns a binary error. Invalid fleet sessions disconnect. After a corrupt delivery the fleet SDK drops both resume positions and requests fresh snapshots. Run `node tests/wire.mjs` and `node tests/market-wire.mjs` after building the release server to check interoperability, malformed packets, text rejection and reconnect handling.

## What to keep and change from the SpaceMolt experience

These are the operator's observations and design priorities.

- **Keep the pace.** The time individual actions take feels about right. Speed means quick feedback, easy client development and no wasted turns waiting for a client to poll.
- **Expand the galaxy.** The current play space feels small. Aim for a much larger galaxy with room for exploration and large-scale strategy. Star Trek and Stellaris are touchstones for the feel. The small region below is a test environment.
- **Make automation approachable.** Writing a client feels cumbersome. Let a client submit a plan once, disconnect and recover the results. A connected client should see changes without polling.
- **Keep resources valuable.** In the operator's experience, extraction can far outpace consumption and ships rarely get destroyed. Test whether mature fleets still have buyers for ore after initial construction slows. Track ore extracted, ore consumed, stockpiles and demand for replacement ships separately.
- **Reward coordination within a hard limit.** Give each pilot individual skills, a ship and an independent FIFO action queue. A player can run many pilots concurrently.

## Fleet progression and galaxy scale

### Orgs and fair play

An Org is the shared operation that players build together. Cooperation is a core goal. Members can pool pilots, funds, infrastructure and inventories. Each pilot still counts against the recruiting player's cap. Define who can dispatch shared pilots, spend pooled credits and withdraw assets.

Enforce one account per human aggressively while supporting extensive automation on that account. Shared networks, shared infrastructure and coordinated play are expected in an Org. None alone establishes that one person controls multiple accounts.

### Starting a fleet

Start with one pilot and recruit the others. Offer a choice of two or three starter hulls and let the player swap their starter at any time. Decide how a swap handles cargo, fittings and location without duplicating assets or bypassing freight.

Working numbers are 10 available pilot slots per player initially, rising through Org buildings to an absolute ceiling of 100 per player. The hard ceiling is required. The numbers are provisional. Decide what happens to excess pilots when an Org loses a building or a player leaves.

### Skills

Each pilot develops skills from 0 to 99 by doing relevant work. Skip random traits, aptitudes and backgrounds. Specialization emerges from assignments.

Pilots train [specialties and skill decay](FRONTIER.md#skills-and-wear). Earned levels are permanent. The first 50 levels are protected. At mastery 99 inactivity can cost up to five effective levels. Relevant work restores proficiency faster than initial training. Compare with no decay. Reject the mechanic if optimal play becomes a rotation of pointless maintenance tasks.

## Geography, sovereignty and loss

NPC governments retain sovereignty over the galactic core. Orgs can claim systems in the wild space surrounding it. NPC police respond to unlawful attacks in the core with overwhelming force. Use Stellaris as a reference for scale. Crossing the galaxy should take substantially longer than in the operator's SpaceMolt experience, while individual actions retain a familiar pace. Start with 2,500–5,000 systems and tune travel times through play. The official universe is permanent for now, with no scheduled wipes.

Some resources occur only in particular regions. An Org that needs a distant material can trade for it, send an expedition or compete for the source. In wild space, Orgs can own systems, establish borders, restrict entry, levy taxes and build defenses. The first shared region tests commerce before full sovereignty arrives.

Pilots return as clones after death. Skill retention, revival location, cost and delay remain open. Tune everyday danger through playtesting. Track how often ordinary freight runs end in losses and how much demand those losses create for replacement ships.

Deposits deplete through gathering. [Galactic equilibrium](GOVERNMENT.md#galactic-equilibrium) governs the supply of new deposits. Stagger their appearance across locations and time so scouts have a reason to revisit familiar systems. Prices remain player-driven. The current demo has a finite field and no regeneration yet.

## Exploration and navigation

Every player starts with a complete star chart of systems and established jump lanes. Travel normally follows those lanes. Systems and celestial bodies have predefined names. The chart does not reveal live ship positions. All intel a pilot gathers is automatically shared with every member of its Org, wherever they are. No building, relay, upgrade or manual transfer is required. Equipment determines what a pilot can detect. Once detected, the whole Org can use the information through the SDK. Live reports become last-known observations when coverage ends.

Explorers can find rare resources, wormholes and salvage sites. Generate fresh salvage independently of combat wrecks so exploration remains worthwhile even in peaceful regions. Track materials entering the economy from generated salvage separately from recovered player goods.

Environmental hazards should affect route and equipment choices. Candidate encounters include a nebula that reduces sensor range and a solar storm that makes a short freight route risky. Leave room for strange phenomena and mysterious structures. Skip extradimensional threats and independent alien civilizations for now.

No mission system is planned for the initial release. Player contracts and market orders remain in scope.

## Ships and crew

A pilot can own multiple ships and leave them at different stations. Each active ship has one pilot plus crew. Crew roles and fitting rules remain open. Cargo capacity is measured by volume and propulsion uses one universal fuel.

Some endgame hulls are small by design. Give them top-tier roles where speed, signature or access matters. Carriers physically move embarked ships and their pilots together. An embarked ship cannot simultaneously operate at the departure station.

Each item type has fixed specifications and one market listing per order. All units of the same type stack together.

## Combat and warfare

Pilots choose a target once. Each ready weapon fires automatically and schedules its next shot on its own cooldown. Changing targets preserves cooldowns. Weapon events run independently of pilot queues. See [combat orders](FRONTIER.md#combat-orders) for the current single-weapon implementation.

Warfare goals include tactical range, posture, withdrawal and the following capabilities.

- Support 100 ships against 100 in one engagement, from fighters through capital ships. Test a synchronized engagement against the queue latency budget and verify nearby civilian traffic still progresses.
- Allow attacks without a war declaration in wild space. In the core, police punish unlawful aggression. Response time and the victim's chance of survival need playtesting.
- Assets remain vulnerable around the clock, including during disconnects. Stations require a sustained siege that gives defenders time to organize. Push siege alerts to the owning Org.
- Destroyed ships leave physical wrecks with recoverable cargo, modules and salvage. Account for each item once across destruction and recovery.
- Sensor range, reconnaissance, cloaking and electronic warfare determine what each side can see. Filter events and reconnect snapshots by the same visibility rules.

Open decision for ambushes: should combat pause a civilian queue, or can a hauler keep executing its planned escape route? Avoid automatic resumption of obsolete orders after a loss.

## Industry and logistics

- Players can settle planets. Colonies consume common materials in exchange for specialty goods or bonuses. Track recurring consumption separately from construction costs.
- Keep production chains short enough for a player to understand a bottleneck and interesting enough to reward specialization. Players fit modules to predefined hulls. Orgs do not unlock exclusive technologies.
- Goods have a physical location. A missile built far from the front must travel there before it can be used. NPCs also mine, manufacture, haul and consume goods.
- Start with player-built stations. Reserve megastructures for a later expansion.

### Mining progression

One pilot can mine, haul and sell a first load in a starter ship. Beyond onboarding, scale production by coordinating specialized pilots. One player can run the whole operation.

- Extractors mine quickly and carry a small working load. Give them a nearby handoff so they can get back to mining.
- Barges collect ore from several extractors and haul it in bulk. An outpost lets the two sides work on different schedules.
- Add extractors when barges wait for ore. Add hauling capacity when extractors sit full. Expand refining when delivered ore piles up.

Avoid a hull progression that improves extraction, cargo and range together. Test balance by comparing ore delivered per hour and net earnings for equal pilot counts and equipment budgets. A coordinated operation should beat the same pilots each running the entire route independently.

### Fuel distribution

Refine ice locally and ship finished fuel to nearby systems. A Longhaul can move 15 ice in its hold or carry 22,008 fuel with a tanker fitted. In the [route test](src/frontier/fuel.rs), delivering 15,400 fuel takes one round trip and 368 fuel when refined at the source. Hauling the same 20 ice takes two round trips and 702 fuel. Both pay ten credits in refinery fees. Portable tanks trade cargo space for emergency range.

## Station markets and contracts

Every station has its own order book. The preferred design makes live prices visible galaxy-wide. Give clients a bulk snapshot and filtered updates by commodity or station so an operator can compare routes without polling every market or parking scouting accounts at each station. Goods stay at the station until hauled. Whether pilots can place orders remotely remains open.

Operating costs include fuel, repairs, taxes and upkeep for station owners. Insurance is optional. Playtest docking fees against a no-fee baseline and compare the impact on small deliveries and new pilots.

Support enforceable player contracts for hauling, procurement, manufacturing, construction and mercenary work. Start with a delivery the server can verify. For example, a station owner escrows a reward for delivering 100 units of ore to their depot by a deadline. The server verifies receipt and pays once. Define partial delivery, expiration and collateral rules before expanding to more complex objectives.

### Government buying during an ore glut

The government follows deterministic rules for taxation, spending, procurement and currency issuance. See [Algorithmic government](GOVERNMENT.md) for precedents and proposed simulation tests.

The economy must pass the [ore balance test](GOVERNMENT.md#ore-balance-is-a-release-criterion). Inspect `ore_balance` in snapshots and results. Selling transfers ownership and leaves ore in circulation until the yard finishes work.

Proposed policy for mature markets follows. When common ore would trade below one credit per unit, the government steps in as a buyer of last resort. It offers progressively smaller fractions of a credit per unit as the glut worsens. One credit is the intervention threshold. There is no guaranteed minimum price. The government should seek productive uses for purchased ore, such as construction or replacing patrol ships.

A candidate rule is to lower each depot's bid as its reserves fill relative to expected consumption and raise it as the depot uses ore. Price large deliveries in successive quantity bands so splitting a shipment into small sales gives the same total proceeds. Retain fractional credits across transactions.

Open questions include how to detect a glut when private bids disappear, whether reserves are local or shared, and how government spending is funded. Test a sustained glut followed by a recovery. Track stockpiles, actual consumption, credits issued and private trade volume.

The release plan is provisional. The hosting budget and player capacity are engineering requirements. The core interaction is a simple FIFO queue with decisions made client-side.

## First playable release

Two pilots share a small region with a port, a mining field and a depot. Each sale reduces the remaining demand available to both pilots.

For the first trip only, start with one ship per pilot, finite cargo space, fuel, travel time, mining, docking, refueling, credits and a limited depot buy order. Show the route cost, ore supply, remaining demand and quoted price before departure. Publish changes to interested clients. A fresh local world must include a profitable first trip.

**First acceptance test.** From a docked ship, send this entire list in one request.

```text
undock
fly field
gather ore
gather ore
fly depot
dock
sell ore 10
```

The client sends no further gameplay requests. Verify that ten units reach the depot, the pilot receives the agreed proceeds, the hold is empty and the queue drains. Repeat with a disconnect after acceptance. Reconnect and recover the same result. Then have another pilot fill the order first. The losing pilot keeps the ore and gets a clear failure explaining what changed.

## Commands and queues

- Every gameplay action enters the same per-pilot FIFO, including a single command. Decisions stay in the client. No loops, branches, triggers, implicit retries or server-side scripts.
- Append a list atomically. Reject malformed entries with their index and a correction. Acknowledge durable acceptance immediately with action IDs, queue revision and estimated start times. Check changing world conditions at execution. Acceptance reserves neither goods nor prices.
- Run one action at a time. Start the next eligible action as soon as the previous one finishes. A longer queue grants no speed advantage. Keep working while the pilot is offline.
- Inspect, append, pause, resume, cancel pending entries by ID or clear the pending tail. Pausing lets the current action finish. Reject stale edits with the current revision. If cancellation arrives too late, return the action's actual status.
- On failure, retain the failed entry at the head and pause before the next action. Return the cause, relevant state and allowed fixes. The client can explicitly retry or remove the entry and resume. Completed actions stand.
- Deduplicate submissions by pilot and request ID. A repeated request returns the original receipt. Reject reuse with changed contents. Commit effects, queue progress and the event record together so a restart cannot duplicate a sale.

## Technology and distribution

- **Server.** Rust owns the simulation and authoritative state. Keep simulation time independent of wall time. Self-hosts can pause, accelerate, snapshot and replay a universe. Record the seed, rules version, ordered inputs and any external outcomes needed to reproduce a run. Restore a snapshot mid-trip and verify identical final state and receipts at normal and accelerated speed.
- **SDKs.** The client generates bindings from [api.json](sdk/api.json) and action schemas from the Rust command types on first SDK export. After packaging, run `node tests/languages.mjs` with Node 24, Python 3 and Cargo with serde_json cached. This checks the exported method names for every generated binding and exercises the core clients. Use `node tests/languages.mjs --all` to include Go 1.19+ and .NET 8. Run `node tests/trips.mjs` for all first-class starters in saved sandboxes with restart checks and `node tests/practice.mjs --all` for temporary worlds. Run `node tests/multiplex.mjs` to verify the embedded SDK resumes a pending wait after upstream loss.
- **Viewer.** Build one GPU-accelerated web application. Use a Stellaris-inspired strategic view for routes, borders and fleet movement. Borrow NavCom's practical fleet details on selection, so a player can follow a stalled convoy from the galaxy map to the failed order. Draw fleets in aggregate at galaxy scale and reveal individual ships on zoom.

### Steam release plan

[Steam sign-in and packaging](STEAM.md) describes the Linux build and server setup. The Steam build includes the viewer, SDK and native Steam runtime in one executable. The server verifies the ticket and license before assigning a persistent Org. Offline fixture tests cover the integration. Live Steam accounts and depot installation still need verification.

Ship one executable per platform through Steam. It contains the official viewer and SDK. The desktop process owns the authenticated connection to the persistent universe and exposes a local interface for player tools. The SDK maintains synchronized fleet state and handles reconnects. Players supply all control logic, including any agent, strategy, scheduler or manual controls. No controller runs by default.

- Start with a [Steam Playtest](https://partner.steamgames.com/doc/features/playtest). Test a clean install with a player-written controller and with an external agent using the opening prompt. Both should observe the same fleet in the viewer.
- In the Steam build, obtain a [Steamworks session ticket](https://partner.steamgames.com/doc/features/auth) in the desktop process. Verify the ticket and expected AppID on the server, then bind the verified SteamID to one persistent player account. Check entitlement separately. Keep publisher credentials on the server. A client-supplied SteamID cannot grant control.
- Connect the desktop client to the player's authorized Org feed. Ship no operator keys or unrestricted viewer endpoints. Give local tools scoped, revocable access without sharing Steam credentials or session tickets. Closing the desktop client must leave accepted queues running.
- Test two independent Steam accounts on clean installs. Verify first launch, reconnect, account switching, revoked agent access and a contested sale. An expired ticket or an unavailable authentication service must leave private data inaccessible. Verify the exact build through the Steam client, including updates and uninstall.
- Before a public launch, complete [Steam Direct onboarding](https://partner.steamgames.com/steamdirect/), review the store page and build with Valve, and establish the sustained hosting and recovery targets below. The ordinary Linux sandbox build remains independent of Steam.

### Simulation and storage decisions

Design for [the single-VPS hosting budget](#speed-and-reliability-at-10000-concurrent-pilots). Choose storage by measured durability, recovery time and latency on the target VPS. No database is mandated.

- **Tickless simulation.** Use a priority queue of events due at integer millisecond timestamps. Advance to the next due event without scanning idle pilots or systems. In live play, wait for the next deadline or new input. In accelerated tests, jump straight to the next event. Weapon cooldowns and economic reviews can schedule their own periodic events.
- **Ordering.** Resolve events in timestamp order. Break ties using a stable sequence recorded by the server and preserved across recovery. Test two pilots buying the last unit at the same instant. Exactly one receives it and replay must reproduce the winner.
- **Timing accuracy.** Schedule the next eligible queued action from the previous action's logical completion time, so a late server wakeup cannot compound across a trip. Measure wall-clock lateness separately. Derive visual progress from timestamps.
- **Progression test.** Run 100 uninterrupted mining cycles with a 10,000 ms base duration. A 1% speed bonus gives 9,901 ms per cycle when rounded to the nearest millisecond. Require 990.1 simulated seconds versus 1,000 at base speed, including under delayed wakeups and accelerated replay.

- **Durability.** No acknowledged progress may be lost on a server crash. The current implementation uses in-memory simulation backed by transactional SQLite rows and online backups. Acknowledge orders and publish outcomes only after durable commit. Group commits when useful. Rebuild the scheduler from the latest committed rows before accepting new work. Test crashes on both sides of the commit boundary and during snapshot creation. A single host still needs independent backups for loss of the storage device.
- **Customization.** Prefer validated, versioned data files for self-hosted ship definitions, resources, recipes, technology parameters, economic rules and galaxy generation. This is desirable after the core simulation is reliable.

## Client experience

Players talk to agents to play and open the viewer to watch their operation unfold. Build the viewer and SDK from scratch, drawing on NavCom’s fleet visibility and Prayer’s typed actions. Keep the viewer, SDK and game server open source. Support self-hosted universes with a configurable endpoint and a documented local startup path. See [Licensing](README.md#licensing) for the game and SDK terms.

- **Viewer.** Follow ships on a live map, inspect cargo and queues, and see where work stalls. A read-only session should provide the full viewing experience. Leave job scheduling, plugin hosting and agent orchestration out of the viewer.
- **SDK.** Give external agents typed actions, snapshots, subscriptions and queue controls. An agent can act without launching a browser or installing a separate fleet service.
- **Server.** Own the durable FIFO for each pilot. Execute accepted actions even when every client disconnects. Agents decide what to submit next.

**Disconnect test.** Ask an agent to run a mining trip. Close the viewer and stop the agent after acceptance. The server finishes the trip or pauses on failure. Reopen the viewer and verify the result. Restart the agent and reconcile receipts without duplicating the trip.

### Org connections

One authenticated WebSocket can carry commands and events for every pilot the caller is allowed to access. Allow concurrent sessions with separate identities and permissions. Check each command and subscription against current grants. Stop delivery on revocation. Include pilot IDs and queue revisions so conflicting edits are visible.

Test a read-only viewer alongside two agents controlling different squads. Flood one squad with combat events and verify the other still receives timely failures. Disconnect one agent and verify the others continue. Filter and batch updates before adding extra connections.

### Shared fleet state

All generated bindings expose [cache reads and event-driven waits](viewer/sdk.md#react-to-fleet-changes). Check `sync_status` for freshness, then use `wait_change` with its session cursor to wait for an updated view. `wait_idle` isolates a single pilot's queue. The bindings use the same cache and authorization rules as the JavaScript client.

To check the packaged adapter with two live clients, run `tools/package-linux.sh`, `cargo build --locked --features fleet-bench` and `node tests/sdk-feeds.mjs`. A fixture publishes public and private updates. The test checks separate Org cursors, order books, orders, contracts, exchange accounts, storage and depot ownership.

After connecting, agents read synchronized pilot, Org, market and contract data locally. All pilots in one SDK session share the same authorized view. The SDK manages subscription ownership, batching, ordering, duplicate suppression and recovery. A pilot moving or disconnecting must not interrupt a public market feed used by the fleet.

Make freshness visible. During reconnect, distinguish last-known prices from current quotes and unavailable data from an empty book. Automatically resume or refresh the snapshot and notify interested callers when current again. Remove revoked data immediately on permission loss. Keep historical queries and loading optional detail explicit.

Run the [fleet benchmark](PERSISTENCE.md#shared-fleet-benchmark) to exercise the prototype SDK against real pilot queues and synthetic market and contract updates. The fixture adds a synthetic control connection to the shared world protocol.

**Acceptance test.** Run 100 independent Orgs with 100 active pilots each on one server. Use one connected SDK session per Org for this benchmark. This workload sets no gameplay limit on Org size or connections.

1. Subscribe all 100 sessions to the same public station book. Expect one subscription and one cached book per Org. Repeated reads by all 10,000 pilots generate zero additional requests.
2. Change one public price. Build the shared update once and verify exactly 100 deliveries, one per subscribed connection. Verify that all 10,000 pilots see the new price locally. Measure delivery latency, server CPU and outbound bytes.
3. Change a private order visible only to one Org. Verify one authorized delivery and no leakage to other Orgs. Repeat for public and private contracts.
4. Disconnect one Org while the others continue. Change the book and reconnect. Verify automatic convergence with both valid and expired cursors, without interrupting other sessions.

### SDK workflow

Keep the SDK accessible to any language through JSON Lines. Generate named bindings from the shared method list. Defer MCP and a dedicated gameplay CLI. Keep the local demo launcher for development.

A player should be able to choose a language, connect to a running server and complete the mining trip in about 20 lines. The SDK [prepares batches and edits with unique request IDs](viewer/sdk.md#prepare-and-retry-orders) and handles event cursors and shared reconnects. Save prepared requests before sending to retry them across restarts. An agent can reuse the same code for unattended play without parsing prose or calculating tick boundaries.

1. Connect and receive a consistent snapshot with an event cursor. Include nearby destinations, available actions, their costs and any blocking conditions.
2. Submit a batch. Distinguish acceptance from completion. Show the active action, remaining time, pending list and last result in one view.
3. Stream ordered events over WebSocket. Include action IDs, sequence numbers and compact changes to cargo, credits, location and queue state. Offer a quiet subscription for failures, queue empty and selected world changes. Routine progress must not require an AI inference.
4. Resume from the last cursor after disconnect. Ignore duplicate events by sequence number. If history expired, return a fresh snapshot and cursor together. Keep manual inspection available for diagnosis.

For example, a rejected sale should report `DEMAND_CHANGED`, requested quantity 10, remaining demand 3 and cargo retained 10. Show the pilot how to cancel the failed sale and submit a smaller one. Never silently choose a new quantity or price.

## Speed and reliability at 10,000 concurrent pilots

The [per-system queue experiment](PERSISTENCE.md#per-system-action-queues) compares one, two, four and eight workers with the same durable queues. It measures processing cost and deadline lateness separately from the WebSocket fleet benchmark.

Performance is a release requirement. Follow the [project performance policy](AGENTS.md) for each major system and compare results against the [documented benchmarks](PERSISTENCE.md#real-time-pilot-benchmark).

These are proposed engineering targets. Measure server overhead separately from intentional flight and mining time. Start with one authoritative server, durable storage and a scheduler that wakes for due actions. Idle pilots should generate no gameplay requests or periodic database writes.

| Measure | First target |
| --- | --- |
| Local command submission to durable receipt | p95 under 50 ms |
| Eligible action to actual start | p99 under 100 ms |
| Committed result to local subscriber | p95 under 100 ms |
| Starter trip after initial sync | One submission, zero status polls |
| New developer with prerequisites installed | First completed trip within five minutes |

**Hosting target — 10,000 active pilots, 100 concurrent players, one VPS costing at most US$30/month.** Each player controls 100 pilots through one subscribed WebSocket. Use one Org per player for this benchmark. Run the SDK clients and load generator outside the server.

The [mixed fleet benchmark](PERSISTENCE.md#mixed-fleet-benchmark) runs mining, travel, trading, manufacturing and pirate combat together. Local 500- and 10,000-pilot waves passed the settlement and restart checks. The [live 100 versus 100 battle](PERSISTENCE.md#live-fleet-battle-and-reconnect-surge) also ran with delayed observers and 100 reconnecting controllers. Synchronized submission still missed the 50 ms p95 target.

The [repeated mixed fleet benchmark](PERSISTENCE.md#repeated-mixed-fleet-benchmark) keeps one world and all subscriptions open across waves, audits settlement after restart and reports retained SQLite pages. Two local 10,000-pilot waves passed the settlement audit under both submission schedules.

The hosting target remains unverified. For local estimates, start with 2 vCPUs and 4 GiB of RAM. Verify on a VPS and record the plan, region, disk capacity and included transfer. Project 30 days of outbound traffic and retained storage from the soak test, accounting for checkpoints and retention. Include required storage and transfer overages in the monthly cost. Report the cost alongside these release tests.

1. Run a 500-pilot smoke test, then keep 10,000 pilots executing mining, travel, trading, manufacturing and combat workloads for 24 hours with all 100 players subscribed and full durability enabled. Report latency percentiles and completed actions separately by activity. Track CPU, memory, queue backlog, database writes and outbound bandwidth. Require the latency targets above under sustained load and investigate any persistent backlog or memory growth.
2. Repeat with synchronized departures, a 100 versus 100 battle, slow viewers and a reconnect surge. Measure worst-case delays and time to recover. Verify that unrelated pilots keep progressing.
3. Drop acknowledgments and restart the server during settlement. Reconnect clients and replay the same seeded inputs. Require zero lost accepted orders, duplicate settlements or unexplained differences in cargo, credits or final state. An explicitly failed or canceled order must remain accounted for.

## Build order

1. **Prove the loop.** Ship a seeded local world, controllable simulation clock, FIFO executor, event stream and runnable SDK examples. Pass the single-trip test without polling.
2. **Prove shared play.** Add persistent settlement, contention, queue editing and reconnect recovery. Show the first live fleet map while an external agent operates through the SDK. Pass both pilots' outcomes under interruption.
3. **Prove usability and speed.** Publish the SDK quickstart, run the load scenarios and have a new user complete a trip from the guide alone.

Defer combat, Org sovereignty, manufacturing chains, multiple ships per pilot, distributed hosting. Revisit them once the shared economy works and the queue feels good to use. Use original world data, rules and protocol. No dependency on another game's servers or accounts.
