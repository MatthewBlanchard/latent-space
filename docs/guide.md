# Player guide

[Browser viewer](#watch-in-the-browser-and-connect-your-own-tools) · [Multiplayer](#play-with-separate-orgs) · [Examples](#pick-a-language-and-fly) · [Queues](#managing-a-live-queue) · [Protocol](#gameplay-protocol)

## Run the Linux client

Build with `tools/package-linux.sh` and launch `target/steam-linux/LatentSpace`. The package contains one executable with the viewer, multilingual SDK and local sandbox rules. It uses system GTK 3 and WebKitGTK 4.1 libraries. Building requires their development files, pkg-config, a C compiler and Rust. The viewer runs without Node or a separate server installation.

Choose **Ask an agent** to copy instructions for a local agent, **Download SDK** to save the bundled ZIP, or **Open viewer** to watch. **Get started** reopens these options. You can also run `LatentSpace --export-sdk` from a writable directory. Extract the ZIP and read its README. Keep the client running while your tools are connected. Use `LatentSpace --sdk TARGET` for [JSON Lines](../viewer/sdk.md#other-languages-and-agents), passing the sandbox WebSocket URL or private tool session path. The [first-class SDKs](../viewer/sdk.md#first-class-sdks) cover Python, JavaScript, TypeScript, Rust, Go and C#. A further 16 languages have [generated bindings](../viewer/sdk.md#generated-bindings). The ZIP lists both tiers in `languages.json`. JavaScript and TypeScript use Node 24 in process. The remaining bindings launch the adapter and automatically find the last client launched under the same Linux user through `$XDG_DATA_HOME/latent-space/sdk-v1` (normally `~/.local/share/latent-space/sdk-v1`). To override it, set `LATENT_CLIENT` to the absolute executable path. If the launcher cannot be registered the bindings use `LatentSpace` on PATH.

By default the prototype runs a local world in the client process. To join a persistent shared world, follow [Connect the official client](#connect-the-official-client). It saves to `$XDG_DATA_HOME/latent-space/world.sqlite` (normally `~/.local/share/latent-space/world.sqlite`). Closing the client stops the local service. Run `node tests/desktop.mjs` with Python 3 available to test the packaged executable, SDK export, an external controller and restart recovery.

## Watch in the browser and connect your own tools

Run `./play viewer` and open [Latent Space](http://127.0.0.1:4317/). The local server keeps your world in `agentic.sqlite`. Use `AGENTIC_DB` for a different save and `AGENTIC_PORT` for a different port. The browser needs no build step. Close it whenever you want. Queues continue while the server runs.

Ask an agent to inspect your pilots, choose a route and queue the actions. The [ops command](../ops) uses the JavaScript SDK and Node 24. It accepts commands against the same running world. For example, with a fresh save and pilot 0 docked at New Sol Gateway, the terminal workflow is

```sh
./ops status
./ops system "New Sol"
./ops inspect 0
order=$(./ops request-id)
./ops queue 0 "$order" '["Undock",{"Fly":"Field"},"Gather",{"Fly":"Port"},"Dock","Sell"]'
./ops watch
```

Watch prints an initial status and streams events until Ctrl+C. Keep the request ID and payload unchanged on retries. Use a new ID for a new operation. To edit a queue, inspect it first and use its current revision, for example `pause=$(./ops request-id)` followed by `./ops edit 0 "$pause" '{"revision":1,"change":"Pause"}'` when the revision is 1. The server rejects stale edits. Your tool makes the decisions. The viewer only observes.

### Retrying orders and edits

Save the prepared request before sending it. For **15 minutes from ID creation**, retrying the same request returns the original acceptance, even after a restart. The window uses wall time, including downtime. A retry never extends it. After expiry the server rejects the ID with `receipt_expired`, even if the first attempt never arrived. This leaves existing orders alone. The SDK refreshes state. Inspect the queue, cargo and balances before deciding what to do next. Generating a new ID can repeat a successful order.

For JavaScript import `requestId` from `examples/client.mjs`. In shell use `./ops request-id`. Replace `<saved-request-id>` in wire examples with the saved value for that operation. SDK IDs contain 12 lowercase hex digits of Unix milliseconds followed by 32 random hex digits. Custom IDs can instead append a colon and a nonblank label to the timestamp (128 bytes total maximum). Untimed IDs return `invalid_request_id`. Keep clocks synchronized. IDs over 30 seconds ahead return `request_in_future`.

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
order=$(./ops request-id)
./ops queue 0 "$order" '["Undock",{"Fly":"Field"},"Gather",{"Fly":"Port"},"Dock","Sell"]'
./ops watch
```

Bob can run the same trip with pilot 1. Both compete for the same demand. The [fleet SDK](../examples/fleet.mjs) connects with `fleet(url, token)`. Await `game.ready`, then use `game.pilotIds()`, `game.pilot(id)` and `game.fresh`. The server selects the authenticated protocol from the save on every restart. It disables the sandbox viewer and unrestricted command socket for shared worlds. Unset `LATENT_TOKEN` before using the sandbox again.

To replace a lost key, stop the server and run `target/release/agentic-space rotate-key alice` with the same `AGENTIC_DB`. Store the replacement securely. Restoring a backup also restores its credentials. Run `node tests/shared.mjs` after the release build to verify isolation, key rotation, restart, retries and contested settlement.

### Connect the official client

Launch the [Linux client](#run-the-linux-client) from the player terminal with the server or private tunnel listening on 127.0.0.1. Use the individual player key from the shared world. Replace 4317 with the server port if needed.

```sh
read -rs LATENT_TOKEN
LATENT_TOKEN="$LATENT_TOKEN" LATENT_WS=ws://127.0.0.1:4317/ws target/steam-linux/LatentSpace
unset LATENT_TOKEN
```

The desktop client connects to the existing server without opening a local save. **Ask an agent** creates a prompt with the SDK address and a private session path. **Download SDK** saves the starter files without granting access. Use **Tool access → Add a tool** to create a session for your own controller. Each grant asks which pilots the tool may control. Pass the private session path to your [chosen binding](../viewer/sdk.md). In JavaScript, `local(path)` from `local.mjs` returns the fleet SDK for this Org. The viewer and your tools share one authenticated connection to the server. Each tool receives its own command replies. Opening another tool uses the client's cached state when available. The server runs accepted orders even if every client disconnects.

The read-only viewer can inspect its own queues. Its key cannot authorize edits or submissions. The desktop process signs in with the account key. Local tools use separate session credentials. Choose **Get started → Tool access** to review, add or revoke a tool. Each grant lets the tool read the Org feed. Choose read-only access, control of selected pilots or control of every current and future pilot. The default selects the first pilot. Revoking a grant disconnects all users of that file without canceling accepted orders. Each client launch supports 256 grants, including revoked ones, to avoid reusing paths. Use only trusted tools. Processes running as the same Linux user can read each other's files. Keep session contents private. The path under `/proc` disappears when the client exits. A new launch issues new session keys. The terminal login is for private worlds. The [Steam build](steam.md) signs in through the desktop process.

For browser testing, add `--headless` and open the viewer address in the printed owner file. Keep that file and URL private because they allow issuing new grants. Run `node tests/bridge.mjs` after packaging to check two-player isolation, an external controller, read-only enforcement, retries, client restart and settlement. Run `node tests/multiplex.mjs` to verify [one upstream connection](benchmarks.md#shared-desktop-connection) with concurrent tools, a late join, dropped link and rotated key. Use the same build on the desktop and server.

### Run two autonomous trading partners

Run `node tests/partners.mjs` after the release build for a disposable two-Org game. Both pilots mine iron, sell into the same station bids and refine ore. Each round one pilot makes three parts and posts an ask. The other buys them, then they trade roles. Each controller uses its own authenticated connection and reads its own inventory and the public market. When the station stops buying iron, the pilots draw on savings and reuse stored ore.

To watch each side independently, start a fresh shared save with exactly two players. In two separate Node 24 terminals, load each player's token as above and run `node examples/partners.mjs` in both within a few seconds. Each prints four rounds of balances in hundredths and holdings, then lists its remaining parts at 0.80 credits and plates at 8 credits per unit. Private buyers and funded station bids can fill these orders after the controller exits. The station account holds proceeds until the pilot queues `{"Frontier":"Collect"}`. This example assumes fresh pilots, the default rules and no other operators. Its request IDs are fixed so use a new save for a new run.

The [controller](../examples/partners.mjs) uses `await game.waitFor(predicate, timeoutMs)` to make decisions without network polling. A synchronous predicate reads the local cache and returns a truthy result when ready. It runs only while the session is fresh, including after reconnect. The default timeout is 60 seconds. A thrown error, timeout or session close rejects the wait. For a lost acknowledgment, `game.queueMany(batches, { retryDisconnect: true })` retries the original encoded submission once after reconnect. If that retry also fails, retain the original request IDs and payload for recovery.

See the [economic measurements](benchmarks.md#autonomous-trading-partners) for the effects of reusing stored ore and the [civilian sales test](benchmarks.md#civilian-purchases-of-finished-goods) for public procurement and restart verification.

## Pick a language and fly

For Steam and shared play, extract **Download SDK** and run `bash trip.sh python --practice` for a temporary world. The same executable runs the practice server on a separate port. The launcher prints a viewer link. The trip uses no shared credentials, issues no orders to your Org and leaves your saved sandbox untouched. Test with `node tests/practice.mjs`.

For the local sandbox, extract **Download SDK** and run `bash trip.sh python` with a single local sandbox viewer open. The launcher uses `LatentSpace --sandbox-url` to discover the live port. With more than one viewer open, give the URL explicitly, for example `bash trip.sh python ws://127.0.0.1:4317/ws`. Substitute any of the [six starter languages](../viewer/sdk.md#fly-your-first-trip). The launcher builds the selected example and runs it for sandbox pilot 0. The exported `starters.json` lists the editable controllers and exact command arguments for both modes. Live viewers hold locked markers in the local data directory under `latent-space/viewers-v1`. A shared viewer records only its presence. Discovery ignores unlocked entries after a crash. Run `node tests/discovery.mjs` to check concurrent viewers, explicit targeting, shared session isolation and recovery.

Run one command from this checkout. Your pilot flies to the field, gathers until full and sells the ore. In about 32 seconds after startup you should see **20 credits, 0 ore aboard**.

| Edit this example | Run it | Client requirement |
| --- | --- | --- |
| [TypeScript](../examples/trip.ts) | `./play ts` | Node 24+ |
| [Python](../examples/trip.py) | `./play python` | uv |
| [Rust](../examples/trip.rs) | `./play rust` | Cargo |
| [JavaScript](../examples/trip.mjs) | `./play js` | Node 22.4+ |

The local launcher needs Bash and a current Rust toolchain to run the server. Cargo builds it on first use. The Python example uses uv to install its WebSocket dependency automatically. Each run starts a disposable world on a free local port and removes it on exit. No database configuration, account, npm install or second terminal is needed.

Run `./play frontier` for a second example that mines, sells, manufactures and loads freight with a single queue. See [Frontier gameplay](frontier.md) for markets, jump lanes, production, fleet growth and combat.

### Credits and exact amounts

One credit equals 100 hundredths. Wallets, accounts and escrow balances use unsigned 64-bit integers. The maximum wallet holds **184,467,440,737,095,516.15 credits**. Prices, fees, budgets, limits and receipts in the SDK, data packs and binary protocol use integer hundredths. For instance, a `price` of 125 means 1.25 credits per unit. Unit prices are bounded separately from balances.

The viewer and example clients show decimal credits. For the JavaScript SDK, import `credits` and `formatCredits` from `examples/client.mjs`. Use `credits("1.25")` when entering an amount and `formatCredits(pilot.credits)` when displaying it. The SDK reads safe integers as numbers and larger integers as BigInt. For arithmetic across the whole range, convert both operands with `BigInt` first. The SDK decodes large integers directly from [binary packets](#binary-gameplay-v1). Unsafe Number inputs are rejected. Prices are exact to two decimal places. An insufficient balance or wallet overflow pauses a transfer before goods move.

Run `node tests/credits.mjs` with the fleet release build to check maximum balances, overflow, restart and both clients.

### Connecting to an existing server

Players should only need their language runtime and a server address. The launcher is for local development. For example, connect Python directly with `uv run --script examples/trip.py ws://127.0.0.1:4317/ws`. The other examples also accept the socket URL as their first argument. These are working protocol examples. See the [packaged SDK](../viewer/sdk.md#choose-your-language) for supported languages and setup.

For a persistent local world, run `cargo run -- serve`. Repeating an example on the same world reuses the same trip ID. Set `AGENTIC_DB` to a new path for a fresh world and `AGENTIC_PORT` to change the port. For an accelerated in-memory simulation use `cargo run` or `cargo run -- race` for two pilots competing for one buy order.

### Items, ships and gathering

Edit [items](../data/items.json), [ships](../data/ships.json) and [modules](../data/modules.json) before creating a world. Set `AGENTIC_DATA` to an alternate directory containing those files. IDs use lowercase letters, digits and underscores. Choose exactly one default ship. Every referenced module must exist.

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
{"id":"p","op":"queue","batch":{"pilot":0,"request_id":"<saved-request-id>","actions":[{"Swap":"burrower"},"Undock",{"Fly":"FuelDepot"},"Dock","Refuel","Undock",{"Fly":"Field"},{"GatherTarget":"prism"},{"Fly":"Port"},"Dock",{"Trade":"prism"}]}}
```

Gather checks the current ship at execution. Missing equipment pauses the queue with `MissingModule` and the required module ID. Unknown IDs reject the entire batch. `{"Gather":"ore"}` and `"Mine"` run one fixed cycle. They respect targeting modules. `"Sell"` refers to ore. Run `cargo build && node tests/catalog.mjs` to test a customized world and restart.

### NPC facilities

Add one object to the `facilities` array in [data/stations.json](../data/stations.json). For example, this workshop would compete with the repair yard for ore at New Sol.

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

New worlds run the following chain from [stations.json](../data/stations.json). Ten ore make a plate. Four ice make two coolant. A plate and one coolant make two maintenance kits. New Sol keeps one for local service and offers surplus to haulers. Proxima imports the same kit. Both stations have specialist jobs that use prism. The common kit requires no rare inputs.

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

The original `Sell` and `Trade` commands sell at the current bid. A failed limit check pauses the queue with `PriceChanged` and leaves inventory and credits untouched. Successful trades include `receipt.fill`. Manufactured cargo supports ordinary storage and transfers. Station `used` and `produced` counters distinguish plate production from final kit consumption. See the [balance experiment](economy.md#maintenance-kit-experiment).

After a fresh subscription or fleet SDK startup, these reads use local state.

```js
client.facility("ice_processor") // recipe, status, completed cycles and due_ms
client.station("NewSol").market.maintenance_kit // supply, ask and lot_credits
client.station("Proxima").market.prism // stock, demand, lot and credits_per_unit
```

Statuses include `waiting_inputs`, `needs_maintenance`, `running`, `below_export_floor`, `output_full` and `finished`. The server emits `facility_completed` with facility ID, station, inputs and outputs. The New Sol yard emits `repair_completed`. The SDK merges station changes and keeps cleared deadlines as null. Run `cargo build && node tests/market.mjs && node tests/facilities.mjs && node tests/stations.mjs` for custom production and station WebSocket tests. See [ore intake and recovery](economy.md#repair-yard-experiment) and [performance](benchmarks.md#data-driven-facilities).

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
{"id":"depart","op":"queue","batch":{"pilot":0,"request_id":"<saved-request-id>","actions":["Sell","Undock",{"Fly":"FuelDepot"},"Dock","Refuel"]}}
```

The server calculates the top-off at execution. It takes 250 ms. NPC depots charge 0.01 credits per unit. A 50-unit top-off at 0.03 costs exactly 1.50 credits. A single unit can be bought or sold. Player depots can set a price or reserve stock for their Org. A full tank succeeds for zero credits. A shortage of funds or stock pauses the queue without changing the tank or wallet. The result includes `receipt.refuel` with the actual `units` and `credits` spent.

After synchronization, `client.refuelQuote(pilotState)` estimates the top-off locally, including tanker capacity. A missing or private pump returns a null credit estimate for visitors. Check `system.fuelDepot.stock` separately. Pump stock, personal reserves, Org reserves and station inventories are independent. See [fuel logistics](frontier.md#fuel-logistics) for delivery, storage and direct sales.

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
    request_id: requestId(),
    change: { Replace: ["Gather", { Fly: "Port" }, "Dock"] },
  });
}
```

This example assumes the pilot is at the field. Save the entire edit before sending if you need to retry after a disconnect. Within 15 minutes an identical retry returns the original acknowledgment. Use a fresh request ID for each new decision.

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

The normal socket uses `{"id":"i","op":"inspect_queue","pilot":0}` and `{"id":"e","op":"edit_queue","edit":{"pilot":0,"revision":1,"request_id":"<saved-request-id>","change":"Pause"}}`. Successful edits publish a `queue_edited` event. For a full test of cancellation, stale revisions, restart, authorization and recovery, build the debug server and the release fleet fixture, then run `node tests/queue.mjs`.

### Gameplay protocol

Connect to `ws://127.0.0.1:4317/ws`. Send one [binary command](#binary-gameplay-v1) per message, up to 64 KiB. The examples below show decoded objects. All pilots share the same socket. HTTP only upgrades the socket and serves `GET /health`. See [the small browser and Node client](../examples/client.mjs).

```json
{"id":"a","op":"subscribe"}
{"id":"b","op":"queue","batch":{"pilot":0,"request_id":"<saved-request-id>","actions":["Undock",{"Fly":"Field"},"Gather",{"Fly":"Port"},"Dock","Sell"]}}
{"id":"c","op":"state"}
```

- Give each in-flight command a unique string `id`. Match responses by ID even when events arrive between replies. Success returns `{"type":"reply","id":"c","data":...}`. Errors carry `type`, `id`, `code` and `message`. Malformed frames without a usable ID return a null ID.
- Send up to 128 pilot batches in one message with `{"id":"fleet","op":"queue_many","batches":[...]}`. Each element uses the same batch fields as `queue`. The reply lists `accepted`, `invalid` or `"conflict"` in input order. Invalid batches do not block other pilots. Storage failures roll back the group. The 64 KiB message limit still applies.
- A queue submission has a separate durable `request_id` scoped to the zero-based pilot ID. Send 1–256 actions. If disconnected before acknowledgment, retry the same batch with a new transport ID. Within the retry window the original acceptance is returned. Changed actions produce `request_conflict`.
- `subscribe` returns a snapshot and then pushes `{"type":"event","data":...}` messages for subsequent accepted batches, edits and results. Store the last processed event's `data.cursor`. A queue reply may repeat an acceptance, so advance the event cursor only from the subscription. Use `state` for a one-off snapshot.
- Full snapshots include each pilot's `queue`. In new result events, read `pilot_state.pending`, `next_action`, `queue_cursor` and `queue_end` instead of the queue array. The per-pilot cursor points to the next unfinished action. The end position is exclusive. These positions are separate from the global event cursor.
- Reconnect with `{"id":"d","op":"subscribe","after":4}` to replay events starting at 5 and continue live. A new subscription replaces the previous one. On `invalid_cursor`, subscribe without `after` for a fresh snapshot. Send `{"id":"e","op":"unsubscribe"}` to stop events without stopping queued actions.

SQLite commits changed pilots, material balances, deadlines, the simulation clock and ordered events together. A separate durable receipt preserves retry behavior after the last 100,000 events roll out of replay history. See [storage and recovery](benchmarks.md). Simulation time resumes at the last committed event after a restart. Uncommitted elapsed time and downtime do not advance the world. Run `cargo build && node tests/restart.mjs` to verify two pilots sharing one socket, two process kills and one payout.

The local sandbox protocol has no user authentication or Org permissions. Shared worlds use the authenticated fleet protocol. The server still serializes writes through one SQLite connection. The [benchmark](benchmarks.md) checks recovery and receipt retention.

### Binary gameplay v1

All gameplay WebSockets use binary frames. Use the SDK for normal play. To inspect a packet, pass the bytes to `decode` in [wire.mjs](../examples/wire.mjs) or create one `packetReader()` from [fleet.mjs](../examples/fleet.mjs) per fleet socket and pass each delivery to it in order. Use `inspectPacket` for independent deliveries. The SDK handles the chart separately. The [Rust codec](../src/wire.rs) and [Python example codec](../examples/wire.py) use the same field IDs. Run `python3 tools/wire_fields.py` to regenerate the field tables. Field order determines IDs. Append fields to keep IDs stable.

The first byte selects the record format.

| Tag | Payload |
|---|---|
| 0, 1 | [Market delta or full book](frontier.md#market-transport) |
| 2 | LZ4 gameplay record or batch |
| 3 | LZ4 market record |
| 4 | LZ4 static chart |
| 5 | One gameplay value |
| 6 | A sequence of length-prefixed records |
| 10 | Public industry LZ4 block with a two-byte dictionary index |
| 11 | Private sensor LZ4 block with a one-byte dictionary index |
| 12 | Public industry byte ranges with a two-byte dictionary index |
| 13 | Private sensor byte ranges with a one-byte dictionary index |

On direct connections the SDK offers `plans_v1: true` and uses it only when echoed in `ready`. A queue request can encode consecutive pilots sharing actions and a request ID as `{runs: [[actions, firstPilot, count, request_id], ...]}`. The encoded request is limited to 64 KiB and the expanded request to 100 orders. Ownership and validation apply to every pilot. In a negotiated reply, `accepted.actions: null` reuses the last full accepted plan in that reply. A null result repeats the preceding acceptance with pilot and cursor each incremented by one. The SDK gives each receipt independent actions. Regular `batches` requests still work.

Direct fleet connections also offer `plans_v2: true`. When both plan flags are echoed, the fourth element of a run may be an array of exactly one request ID per pilot in order. The JavaScript client groups consecutive pilots that share the same actions array. An `accepted` string in a result supplies the next request ID and advances the previous acceptance's pilot and cursor by one. Each receipt still represents an independent durable submission. Plain connections and the shared desktop bridge keep their existing format.

The SDK requests `relative_v2: true` in the hello. For tags 10 through 13 the index follows the payload, little-endian. For tags 10 and 11 use the decoded tag-5 record at that index as the LZ4 external dictionary. Store each complete industry or sensor record up to 8192 bytes at its version modulo 1024 (public) or 256 (Org), after decoding. A snapshot clears the corresponding history. Start both histories empty on every connection. Missing dictionaries invalidate the delivery and the SDK reconnects for a fresh snapshot.

For tags 12 and 13, copy the indexed record and overwrite the changed bytes. Each range starts with a little-endian 16-bit word. Its low 13 bits give the byte offset and its high three bits give the number of replacement bytes minus one. Read those bytes immediately after the word. Ranges must be in ascending order, disjoint and within the copied record. Stop before the trailing index. No ranges means the record is unchanged.

Commands start with tag 5. Each LZ4 block starts with a four-byte little-endian decoded length, capped at 1 MiB for feed records and 32 MiB for the chart. The chart has its own cache key. Batch lengths and counts use unsigned base-128 integers with the low seven bits first. Each batch member includes its own tag. The fleet SDK decodes the whole batch before applying any change.

A gameplay value starts with one byte. Tags 0 through 2 mean null, false and true. Tags 3 and 4 carry an unsigned integer or a negative integer's magnitude. Tag 5 carries a little-endian finite f64. Tag 6 holds a UTF-8 byte count and text. Tags 7 and 8 hold counted objects and arrays. Tags 9 through 255 represent integers 0 through 246 directly. Object keys use a numeric field ID starting at 1. ID 0 introduces a length-prefixed UTF-8 key for dynamic names. Integers span signed i64 negatives and the full positive u64 range. The JavaScript decoder returns BigInt outside the safe integer range.

The server rejects malformed commands, excessive nesting, duplicate fields and trailing data. Text commands cannot enqueue work. The ordinary socket returns a binary error. Invalid fleet sessions disconnect. After a corrupt delivery the fleet SDK drops both resume positions and requests fresh snapshots. Run `node tests/wire.mjs` and `node tests/market-wire.mjs` after building the release server to check interoperability, malformed packets, text rejection and reconnect handling.
