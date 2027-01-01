# Frontier gameplay

Run `./play frontier` with Node 24 and Rust. One submission mines ten ore, sells five into a standing NPC bid, collects the proceeds, refines the rest and loads two plates. The example uses a fresh disposable save. For a persistent game, start `AGENTIC_DB=galaxy.sqlite cargo run --release -- serve` and connect to its printed WebSocket URL.

## One client, one stream

Use [the JavaScript example](../examples/frontier.mjs) as a starting point. Subscribe before submitting so the SDK has the initial state. All commands below are ordinary queued actions wrapped in `Frontier`. You can combine them with existing flight, docking, gathering and fuel actions. A rejected action pauses the pilot. Inspect and edit its queue to recover. Use a different request ID for a new batch and reuse the same ID and actions for retries.

```js
import { connect } from "./examples/client.mjs";
const game = await connect("ws://127.0.0.1:4317/ws", event => {
  if (event.receipt) console.log(event.receipt.outcome);
});
await game.request("subscribe");
const next = game.galaxy.systems.get("New Sol").lanes[0];
const destination = await game.star(next);
console.log(destination.lanes, destination.markets.Port);
await game.queue(0, "haul-1", [
  "Undock", { Frontier: { Jump: next } }, "Dock"
]);
```

The subscription updates `game.pilot(id)`, `game.exchange(system, place)`, `game.rules()` and `game.frontier()` locally. A star lookup is an explicit request that also shows quotes for unvisited stations. After a fresh connection, subscribe without a cursor to rebuild the cache. The server supports event replay with `after` for consumers retaining their own baseline. The local development endpoint trusts its operator with all pilot IDs. The separate fleet performance fixture uses synthetic identities and a different feed.

## Markets and cargo

Each station has one exchange. Outposts only offer storage and local handoffs. All command amounts are [integer hundredths of a credit](guide.md#credits-and-exact-amounts). Limit prices are per unit. NPCs seed finite bids for raw materials and asks for equipment and hulls. They can run out. Regional specialties sell for less at the source. New Sol and Proxima also run lot-based `Sell`, `Trade` and `Buy` counters.

- `{"Unload":{"item":"ore","units":10}}` moves cargo into this pilot's local exchange account. `Load` performs the reverse. Exchange materials, personal storage and Org storage have separate balances. Cargo and fabricated freight share ship volume.
- `{"Limit":{"item":"ore","buy":false,"units":5,"price":800}}` reserves goods. Set `buy` to true to reserve the full limit cost. Best price wins, then oldest order, at the resting price. Partial fills leave the remainder open. Own orders do not match. Books retain the last 128 executions with simulation time, quantity and price.
- `{"Cancel":7}` releases the unfilled balance at the originating station. `"Collect"` sweeps proceeds, refunds and price improvements into the pilot wallet. Purchases settle into the local exchange account. A fill never teleports goods to a ship.
- The event stream updates touched books and account balances. Check `book.accounts[pilot]`, `book.orders` and `book.history`. An absent account has no deposits or proceeds.

## Production and progression

[frontier.json](../data/frontier.json) pins the generator, facility capacity, freight volumes and recipes. A recipe specifies its facility, inputs, outputs, fee and duration. Every station starts with two slots per facility type. Jobs reserve inputs and credits when installed and use the first available slot. You can leave while manufacturing continues. Finished goods stay at that station. Jobs survive restarts and pilot queue cancellation.

- `{"Build":"refine"}` turns five ore and one credit into two plates. Combine plates with ice to make circuits. Use circuits for maintenance kits, modules, Atlas hulls or habitats. Kits also work in the home station supply chain.
- `"WaitForIndustry"` schedules one wake at the last outstanding completion for this pilot at the current station. Follow with a load, fit or further build in the same queue.
- `{"Fit":"laser"}` or `{"Fit":"scanner"}` consumes an account item and returns the old fitting. A scanner enables targeted extraction. A laser raises combat damage.
- `"Commission"` consumes an atlas_hull and replaces the starter with a 60-volume freighter. The Atlas cannot be obtained through free starter swaps. `"Insure"` costs five credits. It recovers the Atlas once after a fatal hit in wild space, keeping its wear and damage from immediately before that hit. The policy pays no cash and does not cover police action.
- `{"Recruit":"longhaul"}` costs 20 credits and adds a pilot at the same dock. Each Org starts with ten slots. `"Expand"` installs a habitat for ten more, capped at 100. Successful navigation, production, trading and combat train skills to 99. Navigation and industry shorten timers and combat increases damage. Trade skill is recorded for future balancing.

## Exploration and danger

The default seed generates 2,500 systems around a central black hole. The 100 policed systems form pockets along the inner edge and nearby spiral arms. Every system within two jumps of New Sol is policed. Gaps between arms can take you through wild space on the way to another policed system. No jump lane crosses the central void. Jump from an undocked Port along a listed lane. A jump burns the hull’s `jump_fuel` and takes three flights at base skill. Keep a fuel reserve to reach a fuel depot. Wild space starts without docks. The `Port` address in an empty system is a jump point. Fly there directly to leave. An undocked pilot there can queue `{"Frontier":"EstablishStation"}` to consume one habitat from ship freight and open a public station with an empty book. The first successful builder takes the only station slot.

### Regional belts

[Frontier rules](../data/frontier.json) set the galaxy seed and recovery rate. New Sol has a starter field and training counters alongside its exchange and surveyed deposits.

About three quarters of systems have a belt. Only belts allow mining. Each regional belt has iron (`ore`) and one specialty. Copper is more common in the west, titanium in the southeast and ice in the northeast. Prism requires a resonator or scanner. Miners compete for the same deposits. Each starts with half its units in iron (rounded up) and the rest in its specialty. Mining one material leaves the other untouched. Size and density come from the world seed.

| Belt | Starting units | Density |
|---|---:|---:|
| Regional core | 100–300 | 80–130% |
| Surveyed core | 200–600 | 95–145% |
| Wild | 300–900 | 95–145% |
| Rich wild | 1,500–4,500 | 95–145% |

At least 20 lane jumps from New Sol, roughly one in twenty wild deposits is rich. Distance uses the shortest lane route, excluding wormholes. Public belts and surveyed sites roll independently. The default galaxy has 242 rich deposits. Rich deposits hold five times as much as ordinary wild deposits with the same size roll. Richness leaves cycle time and units per cycle unchanged. At 120% density, a fresh Excavator mines five iron every 3.75 seconds in either belt. A 600-unit belt holds 300 iron (six full loads), while a 3,000-unit belt holds 1,500 iron (31 full loads).

The chart exposes starting units in `asteroidBelts[0].capacity` and mining density in `densityPercent`. Check `system.intelligence.stock` for the last observed amounts by material on a regional belt. At New Sol, `system.intelligence.remaining` contains the starter field amounts. A region can run dry or receive more than it started with.

Use `{"GatherTarget":"ore"}`, `copper`, `titanium` or `ice` in a suitable system. Copper and titanium need no special equipment. All iron stacks as `ore`. Mining skill adds one speed point every five levels. Strip miners add 80 speed points. Scanners let pilots survey and target materials. The Excavator has 48 cargo volume and a 4.5-second base cycle. Use the `excavator` recipe and `CommissionHull` with its exact output key. Full wear reduces mining speed by 25%.

Survey a system with a belt while undocked with a scanner to discover two additional deposits for your Org, including in New Sol. Read `system.asteroidBelts[0].deposits` and queue a deposit’s `select` action at the field. Each has independent stock and density. The observed `stock` array follows the order of `materials`. Use `{"Frontier":{"SelectDeposit":0}}` to return to the public field. Jumping clears the selection.

### Galaxy-wide replenishment

Mining moves resources into circulation. Selling, storing and hauling them earn no replacement. When a factory finishes processing raw materials, a district consumes them or a ship loses raw cargo on destruction, those units enter a delayed pool. Finished goods and salvage earn no second payout. Idle deposits stay depleted until a payout reaches them.

The default rules in [frontier.json](../data/frontier.json) group consumption into one-minute windows (`recovery_ms`). Each window pays one minute after it closes. The delay is 60–120 seconds of simulation time. Each material earns one extra unit per 20 consumed (`surplus_percent` is 5). Fractions carry between payouts. Across all time the bonus cannot exceed 10% of that material’s starting mineable supply (`growth_limit_percent`), including surveyed sites. Once the bonus runs out, one unit returns per unit consumed.

Processing 100 iron returns 105 while the bonus budget lasts. Each payout splits into at most 32 parcels per material. Each parcel goes to a deposit chosen in proportion to its starting stock of that material. This includes surveyed deposits and the New Sol starter field. No site has a reserved share or a local stock cap. In the default galaxy, the starter field accounts for 1,000 of 1,954,346 starting iron, about 0.051% of the draw weight.

Run `cargo test --locked --lib mining_economics -- --nocapture` for deposit counts and illustrative full-load earnings. The model assumes a constant local buyer at two credits per iron, no wear or skill bonuses and fuel at one cent per unit. It excludes refueling stops, construction, piracy and depletion. Wild stations open with empty order books, so check demand or arrange a buyer before moving a fleet.

### Manufacturing

Use `Build` with `electronics` for copper circuits, `alloy` for iron and titanium plates, `parts` for spare parts, or `fuel` for propellant. A strip miner costs one plate, one circuit and four credits.

Each recipe always produces the same goods. Skill shortens the production timer. For example, a laser made by a veteran stacks and trades with any other laser. Queue these actions at a dock with one plate and one circuit in the exchange account and three credits in the wallet.

```json
[
  {"Frontier":{"Build":"laser"}},
  {"Frontier":"WaitForIndustry"},
  {"Frontier":{"Fit":"laser"}}
]
```

### Public cargo in space

While undocked, queue `"Jettison"` to drop **all cargo and freight** at the ship’s current location. Installed fittings and fuel in the ship’s tank stay aboard. A destroyed ship drops its cargo and freight at the kill site, including portable tanks. Its installed fitting and internal fuel are lost. Hull salvage is separate.

Anyone undocked at that same place in that system can scoop items. Drops at the same place pool into two public containers, one for each source. They persist until emptied. The first successful pickup takes the requested units. If stock or hold space runs short, the whole pickup fails and the queue pauses.

```json
{"Scoop":{"source":"jettison","item":"ore","units":5}}
```

```json
{"Scoop":{"source":"wreck","item":"plate","units":1}}
```

Read `system.intelligence?.containers ?? []` for each container’s `place`, `source` and `items`. Check `system.intelligence.live` before relying on a sighting. The viewer lists public cargo under Places. A successful action reports quantities in `receipt.moved`.

If a loaded ship runs out of fuel, inspect its paused queue. To abandon the load and retry the route, replace the queue with `"Jettison"` followed by the remaining actions, using the current revision and a new request ID. The game never discards cargo automatically to enable movement.

### Regional service stock

Regional stations buy raw and manufactured goods on the local book. Opening iron bids cover 30 units at the industrial price, 20 at two credits and 40 at one. Unfilled quantities remain for sale. NPCs run the same timed fuel, refining and spare parts recipes on shared slots as players, retaining four plates before converting surplus to parts. New Sol uses the same exchange and service rules alongside the tutorial counters.

Frontier `RepairHull` uses one plate per 20 damage, `RepairWear` uses one spare part per 25 wear, both rounded up, and `Repair` does both. Repairs use your exchange stock first, then buy the shortfall from `stations[i].supplies`. A shortage leaves credits, condition and inventory unchanged. At default prices repair plates cost 14, and parts cost six. Service revenue funds replacement bids. Hull services alternate between importing finished stock and bidding for raw inputs in recipe-sized batches. Spare parts are bought directly.

### Fuel logistics

An empty ship without enough fuel automatically uses emergency propulsion. Local flights, lane jumps and surveyed wormhole crossings take ten times their normal duration and consume no fuel. Normal range, docking and survey rules still apply. Installed fittings may stay aboard. If fuel is short and you carry any cargo, including portable tanks or freight, the queue pauses with `Emergency propulsion needs an empty hold`. Check return fuel before gathering or loading cargo.

Flights and jumps burn the same fuel. A refinery turns two ice and one credit into 1,600 fuel. Recipes, station accounts, orders, ship tanks and transfers all count individual fuel units. At a station, `Load` and `Unload` with `item:"fuel"` move fuel between the local exchange account and the ship's built-in tank. A ship cannot carry loose fuel in freight.

- **Emergency reserves.** Build `empty_tank` to turn one plate and one credit into two reusable tanks. Load them as cargo. `{"Frontier":{"FillTanks":1}}` transfers 200 fuel from the ship into one portable tank. Each empty takes 1 m³, each filled `fuel_tank` takes 4 m³. `{"Frontier":{"EmptyTanks":1}}` returns all 200 units to the ship and leaves the empty in cargo. Both actions work in space. The argument counts containers. The entire batch must fit.
- **Bulk delivery.** Build `tanker` from four plates, one circuit and five credits. At the station, `{"Frontier":{"Fit":"tanker"}}` uses the fitting slot and reserves half the hold, rounded down. Each reserved m³ adds 1,200 usable fuel. A Longhaul keeps 15 m³ of freight space and carries 22,008 fuel including the original 4,008. Drain the excess before replacing the fitting or using `{"Frontier":"Unfit"}`. Remove the tanker before changing hulls.
- **Public pumps.** Each NPC depot starts with 3,200 units (3,000,000 at New Sol) and space to buy another 22,400. It buys and sells any quantity at 0.01 credits per unit. Each sale to a pilot reopens demand. A dry pump needs a delivery. Station industry has its own inventory.
- **Private reserves.** At any depot use `Deposit` or `Withdraw` with a single fuel line, for example `{"Deposit":{"storage":"org","items":[{"item":"fuel","quantity":10}]}}`. Use `personal` for a pilot's reserve. A fuel `Transfer` requires both pilots to be docked at the same depot in the same Org. Pump sales never draw from these reserves.

With a tanker fitted and 16,000 fuel units in the local exchange account, this queue delivers 15,400 units to a neighboring public depot and returns to New Sol. Substitute a connected policed system with enough demand for the destination.

```json
[
  {"Frontier":{"Load":{"item":"fuel","units":16000}}},
  "Undock", {"Frontier":{"Jump":1}}, {"Fly":"FuelDepot"}, "Dock",
  {"Frontier":{"SupplyFuel":{"units":15400,"min_price":1}}},
  "Undock", {"Fly":"Port"}, {"Frontier":{"Jump":0}}, "Dock"
]
```

Use `Refuel` for a full top-off or `{"Frontier":{"BuyFuel":{"units":50,"max_price":3}}}` for a fixed amount. Price limits are in hundredths per unit. At 0.03 credits each the buyer pays 1.50 credits for 50 units and the owner receives exactly 1.50. A shortage or failed price check leaves stock, fuel and credits unchanged. Read `system.fuelDepot` for the current stock, capacity, bid and price. The SDK updates these values on the existing system view.

**Player depots.** Assemble a `depot_kit` from eight plates, two circuits and 15 credits. Load the kit and use `{"Frontier":"EstablishDepot"}` while undocked at a wild system's jump point (`Port`). One depot per system, independent of any station. It starts empty with capacity for 1,000,000 fuel. Dock there to manage it. The owner's Org can supply at `min_price:0` and draw from the pump for free. Only the founding pilot can set a public price with `{"Frontier":{"SetFuelPrice":3}}`, close sales with `{"Frontier":{"SetFuelPrice":null}}` or claim proceeds with `{"Frontier":"CollectFuel"}`. The Org can read proceeds via `fleet.depotOwner(systemId)`. Visitors can dock and use their own storage even when sales are closed.

Run `cargo test --lib frontier::fuel` for the route comparison and three-system delivery. Run `node tests/fuel.mjs` after building the fleet server for ownership, payment, privacy, replay and recovery.

### Skills and wear

A pilot earns permanent mastery through work. Effective skill for specialized work is one quarter parent and three quarters specialty, rounded down. Someone who has mastered refining still has to learn assembly.

At normal difficulty a specialty takes 30 minutes of credited work to reach 10, 120 hours to reach 50 and 730 days to reach 99. Parent skills receive half credit. Challenging work can earn up to 125% credit. Trivial jobs eventually earn 5%. Overlapping manual builds cannot multiply practice time. Automated batches earn none.

Read mastery from `pilot.profile.skills`. Through level 50 this is also effective skill. Higher levels include `pilot.skill_status[name]` with effective level, mastery, work to the next level and the next decay time in simulation milliseconds. After seven inactive days, up to five levels at 99 can go rusty over 90 days. Relevant practice recovers lost time at 20 times credited effort. The viewer shows the last received values.

Flight, extraction and firing can wear a ship. Use `RepairWear` to restore performance.

### Owned workshops

Unload ten plates and two circuits. At the dock, queue `{"Frontier":{"OpenLine":{"facility":"refinery"}}}` with 50 credits. Each pilot can own one line per station. Each of five levels adds 15 speed points. `UpgradeLine` costs five plates times the current level. Each batch adds one wear point. At 100 the line stops. Use `ServiceLine` to clear wear for one part per 20 points, rounded up.

Use `{"Frontier":{"SetRent":2000}}` to list the line or set rent to null to make it private. Read `station.rentals` for prices and availability. A customer queues `{"Frontier":{"BuildAt":{"owner":0,"max_rent":2000,"recipe":"refine"}}}`. The renter supplies inputs and receives the output. The owner gets rent less 5% station tax. Owners can use their own line for free. Blueprint fees still apply.

For unattended production, fund the station account and set a batch limit. These are ordinary queued actions.

```json
[
  {"Frontier":{"FundLine":8000}},
  {"Frontier":{"Automate":{"recipe":"refine","target":4,"batches":2,"buy":{"ore":700},"sell":1000,"reserve":1}}}
]
```

This example buys missing iron at up to seven credits each, refines at most twice, keeps one plate and lists surplus plates at ten credits each. Sales include existing stock. The target limits unlisted inventory after a batch. Prices are optional. The policy uses only local account funds and stock. Collecting withdraws its working capital. A line wakes on local activity or completion and waits when blocked. `{"Frontier":{"Automate":null}}` stops new batches. Started jobs and resting orders remain. Check `client.account(0,"Port",0).line` in the fleet SDK. The policy stays private to the Org.

### Civilian demand

A station starts with 250 credits in addition to its opening orders. Blueprint and construction fees, rental tax and equipment sales fund procurement. Active stations review local needs at most once a minute. Residents consume fuel, parts and specialist goods. Service work accumulates across deliveries. A project requires six consumed parts per population tier and one plate above the two-plate reserve. At most one project waits for a plate. Every ten projects increases local consumption up to five times the initial rate. Each six parts consumed earns at most 20 new credits, limited to the shortfall below 250.

Each review bids 0.90 credits per finished part toward one review of demand, starting at six parts. Existing supplies and open station bids count toward the target. A higher private bid has priority. If affordable player offers of parts or plates remain after a review consumes parts or fills orders, the station schedules another review a minute later. The chain stops when progress stops or the eligible offers clear. Expensive listings alone cannot keep a station awake.

When fewer than six parts remain, the station tries to buy two plates above its four-plate repair reserve. Iron bids fall from three credits to two and then one as parts accumulate. New procurement reserves its full bid and returns price improvements to the treasury. When essential stock is low a crew first tries to move five units from an active station one jump away in ten seconds. If a belt exists and parts and iron are scarce, a mining trip can bring back five iron in 30 seconds. Both spend fuel and remove real stock. Activity drives reviews, so empty systems need no periodic simulation. Read `station.district` for cash (`treasury`), pending work (`project_progress`), completed projects, consumption and shipments. Procurement is measured in hundredths. The cumulative `procurement` amount equals funds currently held for civic orders (`reserved`), payments already made (`spent`) and returned price improvements (`savings`) added together. Opening bids and repair-funded orders use separate funding even when prices match.

Run the [regional workload](benchmarks.md#regional-economy) for a repeatable comparison. Prices and recovery are starting values. Finite opening orders can run out, and a single profitable trip does not establish long-run balance.

### Combat orders

- `{"Frontier":{"Target":1}}` selects pilot 1. Both ships must be undocked at the same location in the same system. The order takes 250 ms. A ready gun fires when its target lies within 10 km and inside the forward firing arc. The standard cannon covers 180°. Fitting a laser narrows the arc to 120° and adds 25 base damage. A shot starts a 3,000 ms cooldown. An obstructed firing angle or excessive distance holds fire and costs no cooldown or wear. Without a maneuver order the pilot turns or closes range to acquire a firing solution.
- `{"Frontier":{"Target":null}}` clears the target. Switching, clearing and reacquiring targets never shortens a cooldown. Changing location or docking clears your own lock. Range is checked again before every shot. Pilot orders resolve before shots at the same timestamp.
- `{"Frontier":{"Target":"Pirates"}}` locks a pirate outpost at the field. All hive targets use the same weapon timer and return fire on each exchange when armed.
- Firing continues while the pilot queue is empty, paused or busy. Use the target order to cease fire. The SDK exposes `profile.target` while locked and `profile.weapon_ready_ms` in simulation milliseconds. A `receipt.weapon` reports the target, damage and return damage. It has no queue action or action ID. A lost target produces a failed weapon receipt and clears the lock without pausing the pilot.
- Core police destroy the aggressor on firing. On death you lose all onboard fuel, fittings and cargo. You keep your credits, skills and station holdings. You wake up docked at New Sol with a starter or your recovered Atlas. Pending commands pause for review.
- `"Salvage"` recovers one plate from one wreck at a field. Wrecks are consumed once. Only uninsured Atlas and Excavator losses at wild fields leave player wrecks. Free hulls, police kills and recovered ships leave no scrap.

This is a local simulation. Order matching scans a bounded book. NPC opening quotes, combat, skill gains and prices are initial balance values. No public server authentication, multi-machine migration or automated regional logistics controller is included.

### Maneuvering

Select an undocked pilot and open **Tactical view**. Ships at the same place move on a local 2D plane. The shaded sector is the selected ship’s firing arc. The dotted vector projects two seconds of drift. The regular viewer remains read-only. Run `./play combat` and open [the drill](http://127.0.0.1:4318/drill) for hands-on controls and eight disposable pairs of pilots.

Gun and helm orders are independent. For example, pilot 0 can escort pilot 1 and fire at pilot 2. All three must be undocked at the same place. In policed space firing on a pilot is fatal to the attacker.

```js
await game.queueMany([{pilot: 0, request_id: requestId(), actions: [
  {Frontier: {Maneuver: {mode: "Escort", target: 1, distance: 1200}}},
  {Frontier: {Target: 2}}
]}]);
```

| Mode | Pilot behavior | Default distance |
|---|---|---:|
| Approach | Close to the requested distance and brake | 500 m |
| Maintain | Close or back off and match target velocity | 5,000 m |
| Orbit | Steer tangentially while correcting distance | 2,400 m |
| Escort | Follow behind a moving leader | 1,200 m |
| Withdraw | Accelerate directly away | Omit |
| Face | Turn toward the target without thrust | Omit |

Distances are in meters, from 200 to 20,000 inclusive. Use any weapon target, including a visible hive or scout. NPC targets occupy the local origin. A maneuver updates once per simulation second without blocking queued actions. A Kestrel turns up to 90° and gains up to 450 m/s per second, with a 900 m/s speed cap. Higher mass reduces turning and acceleration. Local thrust consumes no travel fuel. Coasting preserves velocity. Use `{"Frontier":{"Maneuver":null}}` to release the helm and `{"Frontier":{"Target":null}}` to cease fire. Leaving the location clears movement and targeting.

A movement-only receipt has `motion: true` and no action ID. Read `pilot.profile.flight` for the current course and body. Body coordinates are meters, velocities are m/s, and heading is clockwise in thousandths of a degree from positive x. Between updates project the last body at constant velocity from `at_ms`. A ship without a flight record starts at `arrivalBody(pilotId)` from the JavaScript galaxy module. Live intelligence includes `tracks[id]` as a body and damage pair for every moving or damaged contact. Orders and gun locks stay private.

### Wild hives

Each wild belt can host one hive. Clearing it permanently secures that site against recolonization. A neighboring pirate scout can still visit its Port. The core is safe from all three factions.

Check `system.intelligence.live` before relying on a sighting. The viewer shows threats in Places. The SDK exposes `hive` at home and `scout` at a threatened gate. Read `phase`, `hp`, the destination in `route` or source in `base`, and simulation timestamps `armedAt` and `deadline` in milliseconds. A zero deadline means no scheduled event. Check `receipt.encounter` on movement and mining for warnings, damage and stolen goods.

**Pirates.** A valuable arrival at a neighboring wild Port draws a scout for two minutes. The first ten seconds are safe. After that, the next qualifying arrival takes 15 damage plus three per laser and loses up to ten units from one stack. Pirates pick the most valuable haul at reference prices and ignore hauls under 5 cr. Target `"Scout"` at that Port to prevent the robbery or recover stolen goods during the 30-second return trip. Destroying a scout buys a minute before that outpost can send another.

On return the outpost receives 60% of the volume-weighted galactic price from the last 128 fills per station, capped at twice reference before the discount. Untraded items use reference prices. Each 35 cr buys a laser and 10 HP, up to eight lasers. Another 140 cr can establish an outpost in an adjacent vacant wild belt. Clearing the base drops half its lasers rounded up. Any cargo still in transit drops at the affected Port.

**Old bots.** Survey with a scanner to find a buried core early. All miners and veins in a belt share the count. At 5 units an anomaly appears, at 10 power returns, at 15 drones repair 5 HP per mining cycle, at 20 sentries activate and at 25 the network comes online. Stop mining to halt escalation. There is a ten-second grace period from the anomaly even if a fleet crosses several thresholds at once. Subsequent mining cycles take 12 damage from sentries or 30 from the online network. Online fields also deal 15 on entry. Destroy `"Bots"` at the field for two circuits.

**Devourers.** Arrival or mining awakens a dormant spore. It eats up to ten units of local ore per minute, including while unobserved. From 20 biomass it deals 18 damage per mining cycle. At 60 it can spend 40 to send one Seeder toward the highest-capacity adjacent vacant wild belt. Target `"Seeder"` at the **source Port** within one minute to stop it. A successful landing starts a new feeding cycle. Spread stops after three generations. Destroy `"Devourers"` at the field for two parts.

All three bases leave a salvageable field wreck and pay no cash bounty. The gun keeps firing after the target order finishes, so wait for a live report of the kill before salvaging. For example, with a pilot already at the field and the outpost in range, use the fleet SDK as follows.

```js
const site = game.galaxy.systems.get(systemId);
await game.queueMany([{pilot, request_id: attackId, actions: [
  {Frontier: {Target: "Pirates"}}
]}]);
await game.waitFor(() => site.intelligence?.live &&
  site.intelligence.hive?.phase === "cleared", 60000);
await game.queueMany([{pilot, request_id: salvageId, actions: [{Frontier: "Salvage"}]}]);
```

Use `{"Scoop":{"source":"wreck","item":"laser","units":1}}` for loose equipment if present. Anyone at the location can recover it.

## Shared Org feed

The [shared world server](guide.md#play-with-separate-orgs) and the fleet benchmark both publish real exchange activity. With [the fleet SDK](../examples/fleet.mjs), await `fleet.ready` and use `fleet.fresh` to detect a reconnect. Read `fleet.exchange(system, "Port")` for public orders and executions and `fleet.account(system, "Port", pilot)` for local goods, outstanding order IDs, proceeds and production readiness. These reads use the cache. An unseen exchange or an account outside the Org returns `undefined`. Public orders omit pilot identities. The server groups changes by durable commit, routes private changes by pilot ownership and supplies fresh snapshots when a restart invalidates replay positions. Fixture keys are for local tests only.

Ore reports track raw iron. Regional NPC purchases of iron remain in circulation until processing completes. Processed goods have their own inventory. Delayed replenishment increases available field stock without erasing historical consumption. Gathering that replacement counts as new extraction.

The fleet SDK keeps the same `exchange()` interface for snapshots and incremental updates. Deploy the server and SDK together. A public book baseline contains orders and the most recent 128 trades. Subsequent market frames carry ordered `changes` rows as `[id, item, buy, price, units, npc]` for additions or replacements and `[id]` for removals. The `trades` rows contain `[at, item, price, units]`. The SDK replays changes into a new local view, trims history to 128 and reconnects for a snapshot if the baseline is missing. Private balances remain on the Org feed.

### Market transport

The fleet SDK requests `account_groups: true` at login. On direct fleet sockets, a private snapshot can then contain `account_groups` keyed by station (for example, `0/Port`). Each value alternates a pilot ID gap and a complete account. Start at pilot zero for each station and add each gap to get that account's pilot ID. The SDK expands the groups into the usual `account/{station}/{pilot}` entries before delivering callbacks. Live changes, replay, desktop relay snapshots and clients that omit this option keep individual keys.

The [binary gameplay protocol](guide.md#binary-gameplay-v1) carries the chart, commands, replies, snapshots, settlements and deltas. Every connected Org receives every public book. Reading `exchange()` remains synchronous and local.

Market v1 uses unsigned base-128 integers, UTF-8 strings with byte lengths, and one dictionary per record. A record contains the baseline flag, public version, book key, counted order rows and counted trades. Order flags mark presence, buy side and NPC status. A removal carries just zero flags and the order ID. An item reference of zero adds a string to the dictionary. Later references start at one. Each record is independent, so a reconnect can resume inside a previous batch. The SDK rejects truncated messages before applying them and requests fresh binary snapshots on decoder failure.

The optional 25 ms server timer groups public changes without delaying private receipts or queue acknowledgments on purpose. Use the SDK's `onWire` hook to count actual WebSocket messages and bytes. `onFrame` receives individual decoded events, which can share one message.

The server encodes public records once per change. The [fleet SDK](guide.md) can reuse an earlier industry or sensor record for compression within one feed on one connection. The server keeps the complete record for reconnects, snapshots, the desktop relay and readers that omit `relative_v2`. Small edits to a record of the same length can travel as byte ranges. The server also shares one compressed public batch among readers at the same cursor when all its dictionary entries are available to them. It discards that batch on the next public update. The server groups private updates already waiting for one Org and compresses the group when it saves bytes. Credentials travel only in the uncompressed handshake.

## Chart and observations

Both JavaScript clients expose `galaxy`. After `connect()` or `fleet.ready`, a name or numeric ID resolves locally. Subscribe on the operator client for live state. A radius includes the origin and follows permanent lanes in breadth-first order. Every POI has a system-scoped ID and a ready-to-queue `fly` action for a ship already in that system.

```js
const systems = game.galaxy.systems;
const sol = systems.get("New Sol");
const yards = systems.withinJumps("New Sol", 10)
  .filter(s => s.hasFacility("shipyard"))
  .sort((a,b) => a.industry.utilization - b.industry.utilization);
console.log(sol.planets, sol.moons, sol.jumpLanes, yards[0].stations[0].market);
await game.queue(0, "lunar-trip", [
  "Undock", sol.moons[0].fly, sol.stations[0].fly, "Dock"
]);
```

[Geography data](../data/geography.json) supplies star types, generated and named systems, orbital layouts, station and belt labels and wormhole frequency. Layout zero describes home. Moon parents are zero-based planet indices in the same layout. New worlds pin the data with their catalog.

The world seed determines where stars are common or scarce across a broad disk. The chance of finding a star fades near the rim. The generator samples four winding bands with irregular edges and scattered stars between them. A placement must keep stars at least 115 map units apart and leave each star with at most eight neighbours within 280 units. The generator favors sites near the black hole and groups stations along existing jump lanes. On the default chart 41 of the innermost 100 systems are policed. The other 59 stations lie farther out. IDs group systems by security status. Check `system.core` for police coverage and use the chart for distance. The arms reach different distances into the core. Even the shortest bridge between disconnected regions has to clear the black hole. The viewer shows the black hole in both projections. It has no system ID or docking point. The server generates candidate lanes between nearby stars and bridges isolated regions across their shortest gaps. The seed marks about one system in seven as a potential junction. These junctions can connect across bends so a through route can skip nearby stars. The server builds local routes first, favoring junction spokes and shorter links with some variation. The inner fifth of the disk connects around the black hole without inter-arm penalties. Outside it, a lane between different arms is kept only if the existing route takes more than 24 jumps or the two sides are disconnected. Within an arm or around the core, it drops a redundant spoke only if a route of at most three jumps already exists. Other links allow up to five jumps. Chart coordinates are signed map units. Jump costs follow lanes, independent of their drawn length. The server builds the network once per world and uses it for both chart data and jump validation. Run `cargo test --lib topology -- --nocapture` to check spacing, repeatability, crossings, reciprocal links and connectivity.

Each entry in `system.pois` has an ID, position, optional `parentId`, `dockable` flag, services and a direct `fly` action. Use `system.structures` for independent docks. Parent links describe geography. A pilot can fly straight to an outpost without stopping at the belt. Planets and moons use `{"Fly":{"Orbit":0}}`. Use `system.travel(from, to, game.travel("kestrel"))` for time and fuel.

| Address | Dock | Services |
| --- | --- | --- |
| `Port` | Station | Market, general industry, storage, recruitment |
| `FuelDepot` | Fuel depot | Refueling, storage and deliveries |
| `Outpost` | Outpost near a belt | Personal and Org storage, cargo handoff |
| `Shipyard` | Shipyard | Shipyard recipes, commissioning and repairs |

Policed systems start with a station, fuel depot and shipyard. Those with a belt also have an outpost. The shipyard uses the station account and supply stock. The fuel depot keeps separate stock. Load and unload at the station. Fly to the shipyard to build a hull and commission it. The outpost has its own bins and no market. A station in a system without a belt opens with a 16-credit plate bid instead of 14.

Clients negotiate a versioned LZ4 chart on the existing socket. The SDK caches the most recent static asset in process memory and shares it across sessions. A browser reload or a fresh process downloads it again. Only the public chart is cached across unrelated sessions. Open station books replace seed quotes as updates arrive. Station production exposes slot deadlines by facility. The indicative `industry.manufacturingCost` is 0.01 plus 0.14 times squared slot utilization, using the last received simulation time. This is a comparison metric. The charged fee remains `industry.fee(recipe)`. Sovereignty currently shows NPC control or unclaimed wild space.

The Org is the default scope for all intel. Share every observation and discovery automatically through the Org stream, including future deep surveys. No building, proximity, relay, separate subscription or matching scanner is required to receive or use another pilot’s intel.

An undocked ship provides system-wide coverage for its Org. Read `system.intelligence` or `system.asteroidBelts[0].resources`. Before observation the value is undefined. Reports include remaining local extraction allowance (home shows stock by item), visible hives and scouts, wrecks, last combat when known, contact count and all undocked contacts in pilot ID order. Each contact contains pilot ID, place and hull. The fleet wire format can replace `contacts` with `contactRuns`, an array of `[firstId, lastId, place, hull]` with inclusive endpoints. The JavaScript SDK expands these into the same ordered `system.intelligence.contacts` rows on read. Reports update on relevant simulation events. Check `live`, `lastObserved` (simulation milliseconds) and `age` (milliseconds since receipt). The SDK keeps a stale reading after coverage ends. Passive readings are session-local. The operator endpoint sees every pilot and remains trusted. The keyed fleet endpoint isolates Org observations.

Queue `{Frontier:"Survey"}` while undocked with a fitted scanner. The discovery contains an anomaly, an orbit index and a possible wormhole destination. Surveys belong to the Org and survive restart. Queue `{Frontier:"Traverse"}` from an undocked Port after surveying a wormhole. Transit takes jump time and fuel. Survey the opposite end for the return. These first wormholes are stable. Anomaly descriptions have no gameplay effects yet.
