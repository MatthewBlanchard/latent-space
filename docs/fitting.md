# Ship fitting proposal

A pilot planning a belt run should ask how often the hauler will arrive, how long help takes and what kind of ore is left. A different answer to any of those questions should change the fit.

Today [Frontier](frontier.md) has one fitting. Keep the tanker's best idea: fuel capacity costs real freight space. The following rules and numbers are proposed experiments.

## What to borrow

[SpaceMolt's module catalog](https://spacemolt.com/codex/modules) makes builds easy for software to compare. Modules list a slot type, CPU, power and effects. An Armor Plate I uses 1 CPU and zero power while an Adaptive Shield I uses 5 CPU and 10 power. The [Elimination](https://spacemolt.com/codex/ships/elimination) illustrates how hull slots and budgets constrain that choice. Its [mining guide](https://spacemolt.com/docs/guides/miner) gives small tools a lasting job: powerful arrays can struggle to finish depleted deposits. Give agents enough data to predict that outcome before departure.

[EVE fitting](https://wiki.eveuniversity.org/Fitting_ships) creates competition across roles. Shields usually take mid slots that could support propulsion or electronic warfare. Armor usually takes lows that could improve damage or agility. CPU and powergrid constrain installation. [Capacitor](https://wiki.eveuniversity.org/Ship) determines how long active systems can run. [Mining barges](https://wiki.eveuniversity.org/Mining_Barge) demonstrate the payoff: a Covetor favors extraction rate, a Retriever carries more ore and a Procurer survives more punishment.

## Fitting is defined in the world catalog

The [example catalog](fitting.example.json) is a design fixture, separate from the current game loader. Extend the existing ships and modules in the world catalog for production. Keep one authoritative definition per ID. Use existing item, facility and recipe references for manufacturing and services. Pin the validated definitions with the world and expose the same version through SDK rules.

A designer must be able to add a hull, equipment family, specialized hold, defense profile or refit service and rebalance every example here by editing data alone. Engine code implements bounded operations such as adding stats, granting capabilities, reserving volume and resolving damage. Only a new operation needs code. Never dispatch behavior by hull or module ID.

- **Architecture** belongs to the hull. Built-ins, hardpoint types, sizes and counts, base stats and restricted holds are fixed at construction. Define each hold by volume and accepted cargo tags. A turret cannot occupy an industrial socket even with spare power. No refit can change a slot definition.
- **Engineering** belongs to installed parts. Required sockets must be filled. Reactor, drive, cooling and structural changes use the slot's shipyard service. Factory fits obey the same rules. External gear uses cheaper dock services. Charge each changed socket once, including removals, and sum service times. A replacement cannot bypass an overhaul by splitting it into two commands. Reserve the ship, parts, fees and facility while work runs. Persist one completion and return displaced parts locally.
- **Balance** belongs to data. Sum base and supply, then subtract all draws, including heat against cooling. Reject any deficit. Apply stacking weights to positive bonuses in descending magnitude per group and stat, breaking ties by slot ID. Reject counts beyond the curve. Costs and penalties always apply in full. Use integer basis points (10,000 = 100%), round down once per group, then apply volume reservations to the resulting hold, rounding reserved volume down. Apply travel modifiers after deriving travel from fitted mass and drive stats.
- **Validation** runs before world creation. Reject unknown fields, operations, references and units, invalid factory fits, cyclic conversions, overflow and increasing stacking curves. Compile IDs and effects once. Preview and execution must agree on outputs and failure reasons. Test by renaming IDs and by introducing a new hull and module through data alone.

## First hull roster

The [draft definitions](fitting.example.json) extend [the five existing ships](../data/ships.json) by ID. Inherit their travel, gathering, hold and built-in resource equipment values. Foreman and Ward supply their own values. Restricted holds carve space out of total cargo before rack or tanker effects. The example yield numbers describe a normalized ore test only. Live item yields still vary by resource.

| Hull | Factory equipment beyond the reactor | What the hull commits you to |
| --- | --- | --- |
| Kestrel | Scanner | Fast survey courier. Firing a nose laser alongside the scanner uses all CPU. Only 10 m³ for samples. |
| Burrower | Precision head, scanner | Crystal prospecting from the start. Two 6 m³ crystals fill the hold. The small socket cannot take a bulk head. |
| Longhaul | Empty system and bay | Keep 30 m³ for freight or convert 15 m³ to fuel at a yard. Only this hull accepts a tanker. |
| Excavator | Precision head, scanner, plate | Work alone with 40 m³ for raw materials and 8 m³ for supplies. A single small head limits throughput. |
| Atlas | Shield | Carry 60 m³ of unrestricted freight. Choose a rack for another 10 m³ or plate for dangerous routes. No industrial mounts. |
| Foreman | Two bulk heads, scanner | Fill 20 m³ of ore in five 3-second cycles. A second pilot must collect frequently to sustain output. |
| Ward | Two lasers, shield | Escort a convoy. The factory fit uses every point of CPU and grid. Drop a gun to fit plate or trade the shield for pursuit speed. |

In the normalized test an Excavator fills all 48 m³ with ore in 108 seconds. With equal round-trip downtime the Foreman and Excavator tie at about 51.4 seconds per trip (20 / (15 + t) = 48 / (108 + t)). Below that the Foreman wins. Above it the Excavator wins. Test actual route times, pilot costs and ore yields before settling these numbers.

Run `python3 tools/check_fitting_examples.py` to check the draft factory fits and representative refits. This fixture only checks architecture and budgets. It does not simulate combat or hauling.

## Foreman fitting experiment

Three slot families. Each mount specifies which tools or weapons it accepts. Both Foreman mounts are industrial. Systems take scanners, shield emitters or propulsion. Bays take plating, cargo racks or tanker equipment. Defense competes with the mission in two different places. Keep the basic starter gun and basic gathering ability built in so an empty ship can still earn its way home.

Use grid and CPU alongside a heat limit. Grid prices heavy machinery and CPU prices precision and automation. Both must fit even when equipment is idle. Start with passive defenses. Add a separate runtime energy reserve only if trials show a useful decision about when to run active equipment.

Try a foreman's hull with two mounts, one system, one bay, 12 grid, 8 CPU and 20 m³. Costs below are grid / CPU. The second bulk head contributes half yield. A reference hit deals 10 damage.

- A bulk head (5 / 1) adds two units per cycle. A precision head (2 / 3) adds one and can recover the last few units of a seam at full efficiency.
- A scanner (1 / 4) enables targeted extraction. A shield (4 / 2) absorbs two reference hits and recharges after a quiet interval.
- Plate (0 / 1) absorbs three reference hits, needs dock repair and increases flight time by 20%. A rack (1 / 2) adds 10 m³. Try a tanker bay (2 / 1) with the existing half-hold reservation and fuel conversion.

Assume one base unit per cycle and ample ore. Compare these legal fits:

| Assignment | Mounts | System | Bay | Grid | CPU | Units/cycle | Hold |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: |
| Targeted mining | Two bulk | Scanner | Rack | 12 | 8 | 4 | 30 |
| Exposed belt | Bulk + precision | Shield | Plate | 11 | 7 | 4 | 20 |
| Repeated raids | Bulk + precision | Shield | Rack | 12 | 8 | 4 | 30 |

The hot core raises grid to 16 but leaves only seven cooling. It cannot sustain two bulk heads even without a shield. With the standard core, two bulk heads plus a shield exceed grid by two even with an empty bay. Bulk plus precision, scanner and rack exceed CPU by two despite three spare grid. Return both deficits in a fit preview. Test whether players actually choose plate: if a ship can always escape within two hits, plate buys too little.

## Separate balance experiment

Compare a tender-dependent cutter (5 units/cycle, 20 ore), an independent prospector (4, 40) and a reinforced recovery ship (4, 20 with enough protection to survive until escort arrival). Treat these as separate hull trials with fixed fits. Keep ore holds restricted so a prospector cannot replace an Atlas on the return freight leg.

For a full load, divide hold by rounded-up mining cycles plus travel and unloading time. With instant pickup the cutter wins 5 to 4. At two cycles of downtime they tie at 3.33. At six the prospector wins 2.5 to 2. Count the tender pilot and its fuel when comparing whole fleets. Measure ore delivered per pilot-hour after losses, including time to replace equipment. Vary escort response and attack frequency to find where the recovery ship earns its place.

## Acceptance checks

- Preview a complete loadout locally from versioned rules and subscribed ship state. Report collisions, budget deficits, effective cargo, fuel, extraction and survival against a specified volley. Validate again at the dock against the expected ship revision.
- Exchange all modules with local inventory atomically. Reject excess cargo or fuel, stale revisions and missing parts without changing anything. Test retries across restart, hull swaps, destruction and refitting damaged ships. Reinstalling a shield must never refill it.
- Apply damage to shield, plate and hull in order. Derive recharge from elapsed simulation time on access. Persist damage and timestamps. Cache derived fit stats on change and publish private changes after commit. Avoid per-module timers and fleet-wide refreshes.
- Compare identical release runs with empty and equivalent legacy-effect fits, then run specialist fleets separately. Follow the [benchmark protocol](benchmarks.md) at 10,000 pilots and 100 subscribed connections. Include simultaneous and paced dock refits, sustained mining, volleys, reconnect and replay. Measure preview and commit latency separately. Compare encoding per subscriber with reuse of authorized deltas, including zero subscribers. No capacity claim until the mixed 24-hour run.
