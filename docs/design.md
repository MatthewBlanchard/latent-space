# Design notes

These working notes mix proposals, earlier milestones and engineering targets. For what you can play today, see the [player guide](guide.md) and [frontier mechanics](frontier.md).

## Fleet progression and galaxy scale

### Orgs and fair play

An Org is the shared operation that players build together. Cooperation is a core goal. Members can pool pilots, funds, infrastructure and inventories. Each pilot still counts against the recruiting player's cap. Define who can dispatch shared pilots, spend pooled credits and withdraw assets.

Enforce one account per human aggressively while supporting extensive automation on that account. Shared networks, shared infrastructure and coordinated play are expected in an Org. None alone establishes that one person controls multiple accounts.

### Starting a fleet

Start with one pilot and recruit the others. Offer a choice of two or three starter hulls and let the player swap their starter at any time. Decide how a swap handles cargo, fittings and location without duplicating assets or bypassing freight.

The current game gives each player one Org. The starter counts toward a first-day limit of five pilots. Each subsequent 24-hour period allows one successful hire, up to 100 pilots per player. Days start from the first accepted order on the game clock. Unused hires expire. At full pace the hundredth pilot joins on day 96.

### Skills

Each pilot develops skills from 0 to 99 by doing relevant work. Skip random traits, aptitudes and backgrounds. Specialization emerges from assignments.

Pilots train [specialties and skill decay](frontier.md#skills-and-wear). Earned levels are permanent. The first 50 levels are protected. At mastery 99 inactivity can cost up to five effective levels. Relevant work restores proficiency faster than initial training. Compare with no decay. Reject the mechanic if optimal play becomes a rotation of pointless maintenance tasks.

## Geography, sovereignty and loss

The design goal is a policed core surrounded by contested territory. Travel should make it costly to move fleets across the galaxy. The balance between jump time and the number of systems is still open.

Some resources occur only in particular regions. An Org that needs a distant material can trade for it, send an expedition or compete for the source. In wild space, Orgs can own systems, establish borders, restrict entry, levy taxes and build defenses. The first shared region tests commerce before full sovereignty arrives.

Pilots return as clones after death. Skill retention, revival location, cost and delay remain open. Tune everyday danger through playtesting. Track how often ordinary freight runs end in losses and how much demand those losses create for replacement ships.

Deposits deplete through gathering. [Galaxy-wide replenishment](frontier.md#galaxy-wide-replenishment) redistributes consumed raw materials after a delay. The limited surplus lets the economy expand. [Galactic equilibrium](economy.md#galactic-equilibrium) describes further design options.

## Exploration and navigation

Every player starts with a complete star chart of systems and established jump lanes. Travel normally follows those lanes. Systems and celestial bodies have predefined names. The chart does not reveal live ship positions. All intel a pilot gathers is automatically shared with every member of its Org, wherever they are. No building, relay, upgrade or manual transfer is required. Equipment determines what a pilot can detect. Once detected, the whole Org can use the information through the SDK. Live reports become last-known observations when coverage ends.

Explorers can find rare resources, wormholes and salvage sites. Generate fresh salvage independently of combat wrecks so exploration remains worthwhile even in peaceful regions. Track materials entering the economy from generated salvage separately from recovered player goods.

Environmental hazards should affect route and equipment choices. Candidate encounters include a nebula that reduces sensor range and a solar storm that makes a short freight route risky. Leave room for strange phenomena and mysterious structures. Skip extradimensional threats and independent alien civilizations for now.

No mission system is planned for the initial release. Player contracts and market orders remain in scope.

## Ships and crew

A pilot can own multiple ships and leave them at different stations. Each active ship has one pilot plus crew. Crew roles remain open. The [ship fitting proposal](fitting.md) explores module budgets, defenses and industrial hulls. Cargo capacity is measured by volume and propulsion uses one universal fuel.

Some endgame hulls are small by design. Give them top-tier roles where speed, signature or access matters. Carriers physically move embarked ships and their pilots together. An embarked ship cannot simultaneously operate at the departure station.

Each item type has fixed specifications and one market listing per order. All units of the same type stack together.

## Combat and warfare

Pilots choose a target once. Each ready weapon fires automatically and schedules its next shot on its own cooldown. Changing targets preserves cooldowns. Weapon events run independently of pilot queues. See [combat orders](frontier.md#combat-orders) for the current single-weapon implementation.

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

Refine ice locally and ship finished fuel to nearby systems. A Longhaul can move 15 ice in its hold or carry 22,008 fuel with a tanker fitted. In the [route test](../src/frontier/fuel.rs), delivering 15,400 fuel takes one round trip and 368 fuel when refined at the source. Hauling the same 20 ice takes two round trips and 702 fuel. Both pay ten credits in refinery fees. Portable tanks trade cargo space for emergency range.

## Station markets and contracts

Every station has its own order book. The preferred design makes live prices visible galaxy-wide. Give clients a bulk snapshot and filtered updates by commodity or station so an operator can compare routes without polling every market or parking scouting accounts at each station. Goods stay at the station until hauled. Whether pilots can place orders remotely remains open.

Operating costs include fuel, repairs, taxes and upkeep for station owners. Insurance is optional. Playtest docking fees against a no-fee baseline and compare the impact on small deliveries and new pilots.

Support enforceable player contracts for hauling, procurement, manufacturing, construction and mercenary work. Start with a delivery the server can verify. For example, a station owner escrows a reward for delivering 100 units of ore to their depot by a deadline. The server verifies receipt and pays once. Define partial delivery, expiration and collateral rules before expanding to more complex objectives.

### Government buying during an ore glut

The government follows deterministic rules for taxation, spending, procurement and currency issuance. See [Algorithmic government](economy.md) for precedents and proposed simulation tests.

The economy must pass the [ore balance test](economy.md#ore-balance-is-a-release-criterion). Inspect `ore_balance` in snapshots and results. Selling transfers ownership and leaves ore in circulation until the yard finishes work.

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
- **SDKs.** The client generates bindings from [api.json](../sdk/api.json) and action schemas from the Rust command types on first SDK export. After packaging, run `node tests/languages.mjs` with Node 24, Python 3 and Cargo with serde, serde_derive and serde_json cached. This checks the exported method names for every generated binding and exercises the core clients. Use `node tests/languages.mjs --all` to include Go 1.19+ and .NET 8. Run `node tests/conformance.mjs` with the [SDK toolchains](../viewer/sdk.md), pkg-config, GSON_JAR and CLOJURE_CP to exercise every declared method in every advertised language. Each controller gets a fresh sandbox and an Org session. The test checks typed reads, chart queries, queue retries, sensor coverage, update delivery and queue edits. Adding a method or language requires adding a matching scenario or probe. Run `node tests/trips.mjs` for all first-class starters in saved sandboxes with restart checks and `node tests/practice.mjs --all` for temporary worlds. Run `node tests/multiplex.mjs` to verify the embedded SDK resumes a pending wait after upstream loss.
- **Viewer.** Build one GPU-accelerated web application. Let a player follow a stalled convoy from the galaxy map to the failed order. Draw fleets in aggregate at galaxy scale and reveal individual ships on zoom.

### Steam release plan

[Steam sign-in and packaging](steam.md) describes the Linux build and server setup. The Steam build includes the viewer, SDK and native Steam runtime in one executable. The server verifies the ticket and license before assigning a persistent Org. Offline fixture tests cover the integration. Live Steam accounts and depot installation still need verification.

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

Players talk to agents to play and open the viewer to watch their operation unfold. Keep the viewer, SDK and game server open source. Support self-hosted universes with a configurable endpoint and a documented local startup path. See [Licensing](../README.md#licensing) for the game and SDK terms.

- **Viewer.** Follow ships on a live map, inspect cargo and queues, and see where work stalls. A read-only session should provide the full viewing experience. Leave job scheduling, plugin hosting and agent orchestration out of the viewer.
- **SDK.** Give external agents typed actions, snapshots, subscriptions and queue controls. An agent can act without launching a browser or installing a separate fleet service.
- **Server.** Own the durable FIFO for each pilot. Execute accepted actions even when every client disconnects. Agents decide what to submit next.

**Disconnect test.** Ask an agent to run a mining trip. Close the viewer and stop the agent after acceptance. The server finishes the trip or pauses on failure. Reopen the viewer and verify the result. Restart the agent and reconcile receipts without duplicating the trip.

### Org connections

One authenticated WebSocket can carry commands and events for every pilot the caller is allowed to access. Allow concurrent sessions with separate identities and permissions. Check each command and subscription against current grants. Stop delivery on revocation. Include pilot IDs and queue revisions so conflicting edits are visible.

Test a read-only viewer alongside two agents controlling different squads. Flood one squad with combat events and verify the other still receives timely failures. Disconnect one agent and verify the others continue. Filter and batch updates before adding extra connections.

### Shared fleet state

All generated bindings expose [cache reads and event-driven waits](../viewer/sdk.md#react-to-fleet-changes). Check `sync_status` for freshness, then use `wait_change` with its session cursor to wait for an updated view. `wait_idle` isolates a single pilot's queue. The bindings use the same cache and authorization rules as the JavaScript client.

To check the packaged adapter with two live clients, run `tools/package-linux.sh`, `cargo build --locked --features fleet-bench` and `node tests/sdk-feeds.mjs`. A fixture publishes public and private updates. The test checks separate Org cursors, order books, orders, contracts, exchange accounts, storage and depot ownership.

After connecting, agents read synchronized pilot, Org, market and contract data locally. All pilots in one SDK session share the same authorized view. The SDK manages subscription ownership, batching, ordering, duplicate suppression and recovery. A pilot moving or disconnecting must not interrupt a public market feed used by the fleet.

Make freshness visible. During reconnect, distinguish last-known prices from current quotes and unavailable data from an empty book. Automatically resume or refresh the snapshot and notify interested callers when current again. Remove revoked data immediately on permission loss. Keep historical queries and loading optional detail explicit.

Run the [fleet benchmark](benchmarks.md#shared-fleet-benchmark) to exercise the prototype SDK against real pilot queues and synthetic market and contract updates. The fixture adds a synthetic control connection to the shared world protocol.

**Acceptance test.** Run 100 independent Orgs with 100 active pilots each on one server. Use one connected SDK session per Org for this benchmark. This workload sets no gameplay limit on Org size or connections.

1. Subscribe all 100 sessions to the same public station book. Expect one subscription and one cached book per Org. Repeated reads by all 10,000 pilots generate zero additional requests.
2. Change one public price. Build the shared update once and verify exactly 100 deliveries, one per subscribed connection. Verify that all 10,000 pilots see the new price locally. Measure delivery latency, server CPU and outbound bytes.
3. Change a private order visible only to one Org. Verify one authorized delivery and no leakage to other Orgs. Repeat for public and private contracts.
4. Disconnect one Org while the others continue. Change the book and reconnect. Verify automatic convergence with both valid and expired cursors, without interrupting other sessions.

### SDK workflow

Keep the SDK accessible to any language through JSON Lines. Generate named bindings from the shared method list. Keep conversational play in an optional local MCP adapter over the generated SDK. Defer a dedicated gameplay CLI. Keep the local demo launcher for development.

A player should be able to choose a language, connect to a running server and complete the mining trip in about 20 lines. The SDK [prepares batches and edits with unique request IDs](../viewer/sdk.md#prepare-and-retry-orders) and handles event cursors and shared reconnects. Save prepared requests before sending to retry them across restarts. An agent can reuse the same code for unattended play without parsing prose or calculating tick boundaries.

1. Connect and receive a consistent snapshot with an event cursor. Include nearby destinations, available actions, their costs and any blocking conditions.
2. Submit a batch. Distinguish acceptance from completion. Show the active action, remaining time, pending list and last result in one view.
3. Stream ordered events over WebSocket. Include action IDs, sequence numbers and compact changes to cargo, credits, location and queue state. Offer a quiet subscription for failures, queue empty and selected world changes. Routine progress must not require an AI inference.
4. Resume from the last cursor after disconnect. Ignore duplicate events by sequence number. If history expired, return a fresh snapshot and cursor together. Keep manual inspection available for diagnosis.

For example, a rejected sale should report `DEMAND_CHANGED`, requested quantity 10, remaining demand 3 and cargo retained 10. Show the pilot how to cancel the failed sale and submit a smaller one. Never silently choose a new quantity or price.

## Speed and reliability at 10,000 concurrent pilots

The [shared-world navigation workers](benchmarks.md#shared-world-navigation-workers) handle simultaneous independent navigation on the live server. The server orders shared operations, writes one SQLite transaction per group and publishes committed results to Org feeds. Pilots can move between systems without moving their durable records.

The [per-system queue experiment](benchmarks.md#per-system-action-queues) compares one, two, four and eight workers with the same durable queues. It measures processing cost and deadline lateness separately from the WebSocket fleet benchmark.

Performance is a release requirement. Follow the [project performance policy](../AGENTS.md) for each major system and compare results against the [documented benchmarks](benchmarks.md#real-time-pilot-benchmark).

These are proposed engineering targets. Measure server overhead separately from intentional flight and mining time. Start with one authoritative server, durable storage and a scheduler that wakes for due actions. Idle pilots should generate no gameplay requests or periodic database writes.

| Measure | First target |
| --- | --- |
| Local command submission to durable receipt | p95 under 50 ms |
| Eligible action to actual start | p99 under 100 ms |
| Committed result to local subscriber | p95 under 100 ms |
| Starter trip after initial sync | One submission, zero status polls |
| New developer with prerequisites installed | First completed trip within five minutes |

**Hosting target — 10,000 active pilots, 100 concurrent players, one VPS costing at most US$30/month.** Each player controls 100 pilots through one subscribed WebSocket. Use one Org per player for this benchmark. Run the SDK clients and load generator outside the server.

The [mixed fleet benchmark](benchmarks.md#mixed-fleet-benchmark) runs mining, travel, trading, manufacturing and pirate combat together. Local 500- and 10,000-pilot waves passed the settlement and restart checks. The [live 100 versus 100 battle](benchmarks.md#live-fleet-battle-and-reconnect-surge) also ran with delayed observers and 100 reconnecting controllers. The [durable burst benchmark](benchmarks.md#durable-fleet-bursts-and-transport-overhead) measures synchronized admissions separately from action delivery and paced TLS traffic.

The [repeated mixed fleet benchmark](benchmarks.md#repeated-mixed-fleet-benchmark) keeps one world and all subscriptions open across waves, audits settlement after restart and reports retained SQLite pages. The [compact replay storage comparison](benchmarks.md#compact-replay-storage-and-paced-admission) covers write volume, checkpointing and receipt latency on populated queues.

The hosting target remains unverified. For local estimates, start with 2 vCPUs and 4 GiB of RAM. Verify on a VPS and record the plan, region, disk capacity and included transfer. Project 30 days of outbound traffic and retained storage from the soak test, accounting for checkpoints and retention. Include required storage and transfer overages in the monthly cost. Report the cost alongside these release tests.

1. Run a 500-pilot smoke test, then keep 10,000 pilots executing mining, travel, trading, manufacturing and combat workloads for 24 hours with all 100 players subscribed and full durability enabled. Report latency percentiles and completed actions separately by activity. Track CPU, memory, queue backlog, database writes and outbound bandwidth. Require the latency targets above under sustained load and investigate any persistent backlog or memory growth.
2. Repeat with synchronized departures, a 100 versus 100 battle, slow viewers and a reconnect surge. Measure worst-case delays and time to recover. Verify that unrelated pilots keep progressing.
3. Drop acknowledgments and restart the server during settlement. Reconnect clients and replay the same seeded inputs. Require zero lost accepted orders, duplicate settlements or unexplained differences in cargo, credits or final state. An explicitly failed or canceled order must remain accounted for.

## Build order

1. **Prove the loop.** Ship a seeded local world, controllable simulation clock, FIFO executor, event stream and runnable SDK examples. Pass the single-trip test without polling.
2. **Prove shared play.** Add persistent settlement, contention, queue editing and reconnect recovery. Show the first live fleet map while an external agent operates through the SDK. Pass both pilots' outcomes under interruption.
3. **Prove usability and speed.** Publish the SDK quickstart, run the load scenarios and have a new user complete a trip from the guide alone.

Defer combat, Org sovereignty, manufacturing chains, multiple ships per pilot, distributed hosting. Revisit them once the shared economy works and the queue feels good to use. Use original world data, rules and protocol. No dependency on another game's servers or accounts.
