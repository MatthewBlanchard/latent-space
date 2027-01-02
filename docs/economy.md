# Algorithmic government

The [current station model](station-economy.md) and [validation results](benchmarks.md#adaptive-station-tests) supersede the early experiments below.

The government runs on deterministic rules. Given the same transactions, world state and policy version, a replay must produce the same bids, budgets and public works. No language model makes policy decisions.

## What to borrow

- [European Commission public intervention](https://agriculture.ec.europa.eu/common-agricultural-policy/market-measures/market-measures-explained_en) shows how public agencies can purchase, store and later sell commodities. Our declining bid and productive use of reserves are game design choices.
- [Bank of Canada QPM](https://www.bankofcanada.ca/wp-content/uploads/2010/06/r944a.pdf) describes stock-flow consistency in its discussion of macroeconomic models. Reconcile opening balances, flows and closing balances for both credits and goods.
- [EVE Economic Council](https://www.eveonline.com/es/news/view/monthly-economic-report-october-2024) reports separate mineral and ship price indices alongside currency sources and sinks. Track these independently so a glut in one input cannot masquerade as economy-wide deflation.

## Proposed rules for the first simulation

**Procurement.** Each core depot posts a standing schedule of fractional bids below one credit per unit. Match higher private bids first. This works even if there are no private buyers and avoids using one tiny trade to trigger intervention. Quote the total proceeds before sale.

**Demand.** Size the reserve against ore actually used by local projects. For example, two depots holding 1,000 units each have very different needs if one consumes 500 per day and the other consumes 10. The first has two days of supply and should bid more than the second, which has 100 days. Lower the marginal bid as each delivery fills the reserve. A transfer to another warehouse does not count as consumption. With no usage history, allow a small initial allocation tied to funded projects.

**Public works.** Rank projects by observable needs such as freight delays, damaged infrastructure and patrol losses. Reserve funding and check materials before commissioning work. Post hauling contracts when inputs are elsewhere. A completed project uses inventory and changes the world. Avoid building useless stations solely to absorb excess ore.

**Treasury.** Record taxes and spending as transfers. Record credit issuance and retirement separately. Give each depot a spending allowance. Never automatically issue currency to cover ore sales. Compare a baseline with fixed issuance against a rule that adjusts net issuance slowly within bounds using a broad basket of traded goods. Hold policy steady when volume is too thin for a reliable signal. Publish the inputs, decisions and reasons.

**Open choice.** When funding or storage runs out, either pause buying or keep a small recurring purchase allowance at very low bids. Both policies limit spending. Only the second preserves regular access to a buyer.

## How to judge the rules

Replay identical seeded scenarios with no government purchases, a fixed bid and declining bids. Include a tenfold mining surge, disappearing private demand, a blocked freight route and recovery. Try splitting orders and trading between related accounts.

Require balanced ledgers, no gain from splitting identical consecutive sales and no spending beyond the authorized budget. Compare private trade share, unsold ore, reserve days, credit creation, project completions and time for private trading to recover. Reject a policy that merely moves ever-growing stockpiles onto the government's books.

## Ore balance is a release criterion

The economic goal is to avoid persistent growth in unsold ore per active producer after construction demand settles. Keep fractional credit prices so the order book can clear below one credit. A low price alone says little about balance. Watch quantities, private sales and profit after operating costs together.

### What counts

- Count ore when it enters a hold from a deposit. Count generated salvage separately. A recovered player wreck transfers existing material.
- Include player holds, warehouses, market escrow, NPC stores and government reserves in circulating stock. A buy order transfers ownership. It removes zero ore.
- Count a project when it actually consumes inputs. When recycling becomes possible, credit recovered material back to supply. Track refined equivalents separately so refining cannot conceal a growing surplus of metal.
- Reconcile opening inventory plus inflows less material used and destroyed against closing inventory. Audit by region with imports and exports, then globally with transfers canceled out.

Snapshots, action results and repair completions expose `ore_balance`. Circulating ore includes the New Sol buffer. Cumulative `delivered` equals New Sol stock plus consumption.

### Maintenance kit experiment

Run `cargo run --locked --example maintenance`. Forty starter miners each bring ten ore in successive waves over 1,300 simulated seconds. Separate ice suppliers deliver four ice every other wave in the last two runs. In the last run eligible miners use sale proceeds to haul one surplus kit to Proxima when its bid exceeds the ask by more than one credit. The simulation checks that pilots and managers still hold 5,000 credits in total and verifies the reopened save. It uses no refueling or other credit sinks.

- Ore alone leaves 380 of 400 ore unsold. Two plates fill the buffer, no kits are made and pilots collectively hold 35 credits.
- Adding ice leaves 160 ore unsold. Assembly makes 44 kits, New Sol uses 37 and pilots hold 533 credits.
- Adding hauling leaves 50 ore unsold. Assembly makes 66 kits. New Sol uses 37 and Proxima uses 16. Pilots hold 849 credits.

Every run has finite fields, funded jobs and wallets. Holdings include gross mining income and net trading proceeds. The scenarios use different numbers of pilots. This is a short pressure test, not evidence of long-run equilibrium. The raw `ore_balance.consumed` counter includes ore converted into plates. Count finished kits used for service separately from stock in plates, freight and station buffers before estimating replenishment.

### Repair yard experiment

This historical comparison uses the pre-market fixture. The first NPC facility models a backlog of 100 funded repair jobs. No individual damaged ships are simulated yet. The initial 2,000 credits cover 1,000 ore at a fixed two credits per unit. Sales reduce the remaining allocation immediately. Completing work only releases storage. Neither the budget nor the field replenishes.

Run `cargo run --locked --example economy`. Ten waves of fresh Kestrels use the real SQLite queue. The interval matches one starter trip plus refueling. After 325 simulated seconds the yard has completed nine repairs and the tenth is underway.

- One load per wave produces 100 ore. The yard consumes 90, holds ten and leaves zero unsold.
- Ten loads per wave produce 1,000 ore. The yard consumes 90, holds ten and leaves 900 aboard 90 paused ships. Both scenarios have spent 200 credits.
- With mining stopped, the example resumes one paused sale each time demand reopens. Consuming the final stock takes another 32.25 seconds at normal intake and 49 minutes 39.75 seconds after the surge.

One yard supports roughly one continuously working starter miner while funding lasts. A bigger warehouse would delay visible backlogs without increasing consumption. Measure surplus and recovery time as more facilities come online before tuning deposit replacement. The fixed bid and finite work orders are experimental inputs. Treasury renewal, variable bids and competing buyers remain open.

## Galactic equilibrium

The current [resource pool](frontier.md#galaxy-wide-replenishment) pays out after consumption or loss. The following proposals explore more adaptive distribution. A player can still corner a regional market, blockade a route or profit from hauling. Existing stockpiles and discovered deposits remain intact.

### How much to spawn

Maintain a rolling galaxy-wide budget per resource. Use verified consumption and unrecovered losses to estimate replacement demand. Allow for growth in active industry and subtract fresh supply from other sources such as generated salvage. Reduce replenishment when circulating stocks are high relative to use. Smooth adjustments over time so a temporary spike cannot cause a flood of new deposits.

Track accessible unmined deposits and scheduled arrivals separately from circulating material. Reserve the quantity when scheduling a deposit and move it from scheduled to accessible when it appears. Only gathering moves it into circulation. Deduct outstanding commitments before scheduling more. When demand collapses, allow new allocations to fall to zero. Check whether remote reserves are actually reachable before assuming they can supply a new player.

### Where and when

Small ore pockets replenish frequently near the galactic center and remain common for some distance beyond the policed core. Mid-sized pockets become common roughly halfway from the center to the rim. Let the size distributions overlap so miners encounter a gradual shift as they travel outward.

Farther from the nearest policed system, increase the odds of an exceptionally rich find. Small pockets, mid-sized deposits and rare bonanzas all draw from the same galaxy-wide ore budget.

1. Split each resource budget into varied deposit sizes. Occasional rich finds draw from the same budget.
2. Choose eligible locations using regional geology, belt size, distance from the core, rarity and existing deposit density. Preserve regional specialties and give exhausted sites a cooldown. Maintain eligible locations as they change to avoid scanning the galaxy for each spawn.
3. Spread arrivals across simulation time with seeded random delays. Use the tickless event queue. Avoid shared reset times and synchronized bursts at budget boundaries. A restart must preserve both pending arrivals and future random draws.
4. Let scouts discover current deposits. Keep future arrival times and locations private.

### Proposed deep surveys and fleet mining

As distance from lawful space increases, put more of each deposit's ore in deep veins that require higher scanner resolution. Basic equipment can still find and work exposed ore. A shallow scan might reveal signs of a deeper vein without disclosing its yield or giving miners a usable target. Tie resolution requirements to individual veins so nearby fields can differ.

A scout with sufficient resolution can map a vein for the whole Org. Share the extraction target through the SDK event stream. Miners can then work it with dedicated gathering equipment while the scout moves on. Tie the survey to that deposit until depletion. A new deposit needs a fresh survey. All crews extract from the same finite stock, and scanning never creates ore.

Make specialization pay through fitting tradeoffs and logistics. A miner that hands cargo to a hauler at the field can keep extracting. A generalist carrying its own ore back to market loses mining time on every trip. Tune deep deposits to sustain several loads so there is time to organize a pickup.

Compare a coordinated crew against the same number of independent generalists at equal equipment budgets. Measure net delivered value per pilot-hour after scanning, travel, fuel and equipment costs. Count scout and hauler time, including idle time. Aim for a clear advantage from coordination in deep space while keeping solo mining viable near the core.

### Acceptance tests

Replay identical fleets under fixed replenishment and the adaptive policy. If players extract 10,000 units daily and permanently use 6,000, storage grows by 28,000 units a week even if a government buys all the surplus. Test whether adaptive replenishment brings that growth toward zero after existing deposits run down. Measure the delay and the effect on new pilots.

Run a warm-up, a sustained extraction surge, a demand collapse, a blockade and a recovery. Track inventory per active producer, regional availability, private trade share and haul profitability. Reject persistent inventory growth during stable demand or dependence on government buying. Verify that the same seed reproduces arrivals after restart, scheduled quantities stay within budget, exhausted sites respect cooldowns and arrivals spread across eligible sites and time windows.

The budget formula, time windows, cooldowns and regional weights remain tuning decisions. Test them with recurring consumption before enabling regeneration in a persistent world.

## Historical local settlement experiment

Stations use [local procurement and projects](frontier.md#civilian-demand). The current experiment uses integer credits, independent deposit recovery and activity-triggered station reviews. Galaxy-wide adaptive spawning remains a design proposal.

Run `cargo test --lib paced_and_glut_peacetime -- --nocapture`. The fixture offers iron at one credit every 61 simulated seconds for 1,440 deliveries to system 50’s station. It supplies goods directly to isolate the demand side and drains all remaining jobs. Both cases reconcile treasury plus bid commitments to starting funds, taxes, sales, issuance and price improvements.

- At five units per delivery, crews also mined 40. All 7,240 units went into production. The station finished with 230 credits after issuing 28,540.
- At 50 units per delivery, stock in circulation rose from 17,040 halfway through to 33,185 at the end. Production took 38,815. The station issued 38,700 credits, returned 80,045 credits of bid savings to the treasury and finished with 225.

Oversupply creates unsold inventory. Neither case supplied fresh fuel, so both depleted the initial fuel stock. These controlled deliveries leave regional trade, fuel suppliers and long-term price stability open for playtesting.

### Mixed supply and recovery

Run `cargo test --lib mixed_supply -- --nocapture`. Three pilots from different Orgs start with scanners and 100 credits apiece at a policed station with a nearby ice belt. They use ordinary queued actions to extract, unload, trade, manufacture, refuel and service wear when parts are available. No deliveries are injected. One round starts every three simulated minutes. The private refiner buys five iron for 25 credits, pays one credit to refine, and sells two plates for 28 when both have buyers. Otherwise the miner offers iron directly. The third pilot also starts with a tanker module, gathers ice and supplies the station and the separate fuel depot.

| Six-hour phase | Private batches sold | Iron in circulation at end | Station fuel units at end |
|---|---:|---:|---:|
| Trading | 58 | 0 | 1,400 |
| Refinery offline | 0 | 0 | 1,400 |
| Refinery reopened | 60 | 0 | 1,000 |

The station protects four plates for repairs. With a procurement target of four it bought only the first two private batches and never resumed. When parts run low it now budgets for two additional plates, enough for one refining batch. Crews also skip extraction when spare plates can cover the shortage. The private refiner earned 236 credits. The iron and ice pilots earned 7,168.70 and 1,159.80 respectively. These are wallet changes after operating expenses, excluding initial ships and fittings. Idle time differs by role. The district issued 8,858 credits, so this run still depends heavily on civilian demand. It tests recovery in one market under a fixed workload.
