# Storage, recovery and benchmark history

[Backups](#backup) · [Pilot load](#real-time-pilot-benchmark) · [Shared fleets](#shared-fleet-benchmark) · [Regional economy](#regional-economy)

Each result applies to the build and workload described in its section. Earlier measurements include development revisions that predate the public repository.

The server uses one SQLite writer in WAL mode with synchronous FULL. Automatic checkpoints start at 4,096 WAL pages (about 16 MiB at the default page size). This reduces checkpoint frequency while increasing transient disk use. Every acknowledged write still waits for its durable commit. Set `AGENTIC_DB` to choose the save. Keep the database on local durable storage. Only one server should own a world.

Queue batches, retry receipts and event history use [binary gameplay records](guide.md#binary-gameplay-v1) in SQLite BLOBs. The server embeds committed bytes directly in replies and replay. A retry rebuilds the exact acceptance bytes from immutable actions and the original receipt fields. Edits retain the entire reply including the original pilot state. Pilot checkpoints, world definitions and industry state still use JSON on disk.

## What survives a restart

- The definitions table pins the world catalog. The clock stores the last committed simulation time, scheduling sequence and event cursor.
- Each pilot row holds its state, queue cursor, exclusive end position, deadline and tie breaker. Each accepted list creates one immutable row in `queue_batches`. Successful actions advance the cursor. A repeating gather holds its cursor across cycles and persists its last resource alongside the yield. Failure keeps it on the unsuccessful action. A transaction removes only batches fully behind the cursor. An active queue keeps its plan even when its acceptance receipt expires.
- Startup rebuilds the FIFO from remaining batch ranges, skipping the completed prefix of the first batch. It checks range continuity, references, tail position and deadline consistency before serving the world. Idle and paused pilots have no deadline.
- Nonempty storage bins have one row per station and owner. Inventory actions commit the acting pilot, the changed storage bin or receiving pilot, the queue cursor and the result together. Empty bins are deleted.
- Each material has its own field and depot balance. A sale commits the pilot, balances, clock and event together.
- An accepted batch gets a durable receipt keyed by pilot and request ID in the same transaction. For 15 minutes from request creation a retry returns that receipt even after its public event expires. Clients must keep the same request ID and actions through uncertain outcomes.
- The latest 100,000 events support reconnects. A stale client should subscribe without a cursor for a fresh snapshot. A connected reader that falls behind the window may be disconnected and must resubscribe. This log is not a full historical replay archive.

Up to 512 due actions commit together. Within a group, actions still resolve in simulation order and emit separate results. The server holds the store lock until commit. After a failed transaction it reloads committed rows before serving more requests. If recovery itself fails, stop and inspect the database. Downtime and elapsed time since the last commit do not advance the simulation.

## Backup

During development the game uses one current schema. Take an online backup to a new path from the project directory.

```sh
AGENTIC_DB=agentic.sqlite cargo run -- backup world-backup.sqlite
```

The command reads a consistent SQLite snapshot, runs an integrity check and loads the recovered world before publishing the backup. Existing destinations are rejected. Copy verified backups off the host for disk loss protection. To recover, stop the affected instance, preserve its files and start from a separate working copy of the verified backup.

```sh
test ! -e recovered-new.sqlite && cp world-backup.sqlite recovered-new.sqlite && AGENTIC_DB=recovered-new.sqlite cargo run -- serve
```

Use a fresh filename with no existing sidecars. A backup only contains commits through its reported cursor. Check that cursor and pilot balances before routing clients to the recovered server. No replication, automatic backup schedule or point-in-time restore is configured.

## Reproduce the storage test

```sh
TMPDIR="$PWD" cargo run --release --example persistence
TMPDIR="$PWD" cargo run --release --example persistence -- all grouped
```

The harness creates a 10,000-pilot test world, submits one undock per selected pilot, resolves the burst at one simulated second, and verifies the snapshot after reopening. The default selects 100 pilots. The second run selects all 10,000. Use the same filesystem for comparisons. WAL file length measures allocated file size at the end, not cumulative writes. This excludes network requests, full client fanout and long-duration simulation.

## Remaining limits

Ready submissions from distinct connections share a transaction, up to 1,024 pilot batches at once. Individual requests still accept at most 128 pilots. A request stays together across transaction boundaries. Each subscriber reads up to 32 events at a time and stops adding to the page after 64 KiB. Independently arriving requests can still each incur a disk sync. The server serializes reads and writes behind one lock. Each result includes shared material balances. Explicit snapshots and recovery still read the full remaining queue, which also occupies memory during play. Large queues and broad event fanout need separate load tests. Request receipts grow with submissions. Deleting them without a replacement would allow old retries to execute twice.

## Real-time pilot benchmark

On Linux with Node 24, run these sequentially on an otherwise idle host with room for 10,001 open sockets per process.

```sh
cargo build --release --locked
node tests/load.mjs 1
node tests/load.mjs 100
```

The [100-Org acceptance test](design.md#shared-fleet-state) requires 100 independent subscriptions and permission checks. The current harness tests command load with one shared observer only.

The first uses 10,000 separate command sockets. The second sends 100 batches per socket over 100 sockets. Both use one additional observer. Each pilot submits six actions that produce seven results, including two gathering cycles. The harness expands stock and demand to allow all pilots to sell. It checks every outcome, cursor, final balance and queue. The SQLite save is temporary under target on the project filesystem.

The trip interval starts before submission and ends when the observer receives the final receipt. Admission is part of that interval. Connection setup, idle time and final verification are measured separately or excluded. Server CPU is the sum of user and system seconds across all server threads sampled via Linux /proc. Divide by elapsed seconds for average logical cores used. The client, database seeding and agent inference are excluded. This measures one synchronized burst. It does not exercise sustained traffic or 10,000 individual event subscriptions.

### Initial measurements

On an i5-12600K Linux workstation using the project filesystem (Btrfs), a release build with FULL sync produced the following single-run measurements. These are observations, not capacity guarantees.

| Pilot workload | Elapsed seconds | Server CPU seconds | Peak RSS | p95 admission |
| --- | ---: | ---: | ---: | ---: |
| 10,000 individual command sockets | 33.186 | 4.46 | 187 MiB | 204 ms |
| 100 sockets with 100 pilots each | 33.061 | 3.85 | 88 MiB | 566 ms |

Both completed 70,000 actions and returned all 80,000 events to one observer. Both exceeded the 50 ms queue acknowledgment goal during the burst. The earlier 10,000-event window failed to deliver the full burst to the observer. The current 100,000-event window covered this run, but a persistently slow reader can still fall behind.

On the same filesystem the storage-only test with 100 active pilots out of 10,000 went from 585 ms for submissions and 664 ms for completions on the old format to 134 ms and 3 ms respectively with per-pilot storage and grouped completions. With all 10,000 active, sequential individual commits took 17.25 s to accept, compared with 0.16 s when pre-grouped in batches of up to 128. That comparison excludes WebSocket overhead.

### Checking acknowledgment latency

Run repeated trials against the same filesystem, with the server in release mode. Set `AGENTIC_BIN` to compare a saved server binary. Set `P95_MS` to make the harness exit unsuccessfully when p95 exceeds the budget. A burst and a paced run are separate workloads.

```sh
node tests/load.mjs 100 --admission-only
node tests/load.mjs 100 --admission-only --no-observer
P95_MS=50 node tests/load.mjs 100
P95_MS=50 SPREAD_MS=1000 node tests/load.mjs 100
```

Admission-only trials verify 10,000 persisted receipts, then stop before the trip completes. The comparison without a subscription still opens a viewer and reads the initial state. Timing begins when each command is sent. A spread delays submission in the test client only. The server accepts commands as soon as possible in both workloads.

With 100 sockets issuing 100 orders each, the median of three admission-only p95 measurements went from 443 to 155 ms with one observer, and from 471 to 149 ms without subscriptions. Observer removal alone did not solve the burst backlog. Both paths now share the writer queue and reuse prepared statements. These samples measure the combined change.

In the follow-up full trip with 100 sockets, synchronized submissions took 32.57 seconds end to end, including 1.84 server CPU seconds. Peak server RSS was 79 MiB and p95 admission was 186 ms. Spreading arrivals over one second took 33.25 seconds including 2.80 CPU seconds, with 66 MiB peak RSS and 16 ms p95. Both delivered 100,000 ore and streamed all 80,000 events. Only the paced run passed the latency target. These are individual runs with one observer and no long-duration load.

## Queue depth

Run `cargo run --release --locked --example queue_depth` on the project filesystem. Each depth receives the same 128 timed completions alternating undock and dock, with a separate durable commit per action. The test verifies the remaining suffix and state after reopening. Setup and the final snapshot are outside the timed interval.

| Initial depth | Result JSON bytes before | Result JSON bytes after | Median p95 before | Median p95 after |
| ---: | ---: | ---: | ---: | ---: |
| 128 | 125,611 | 68,236 | 1.89 ms | 1.29 ms |
| 1,024 | 1,043,120 | 68,508 | 2.29 ms | 1.42 ms |
| 8,192 | 8,383,185 | 68,645 | 3.80 ms | 1.71 ms |

Three alternating release runs per build on the same workstation. Across all three depths the median process CPU per invocation including setup and reopening fell from 377 to 137 ms. At depth 8,192 the WAL file allocation after the loop went from 4,185,952 to 1,730,432 bytes. Allocation is not cumulative disk traffic. Result JSON size excludes WebSocket framing. This test does not measure peak memory, socket traffic or long-running backlog. The cursor makes completion work independent of the remaining payload size, subject to SQLite index costs, batch cleanup and the cost of changed pilot state.

After the queue change, one synchronized 100-socket run completed 70,000 actions for 10,000 pilots in 32.53 seconds, using 1.43 server CPU seconds and 81 MiB peak RSS. The observer received all 80,000 events. Queue acknowledgment p95 was 148 ms, still above the 50 ms target.

## Shared fleet benchmark

Run on Linux with Node 24 in the project root.

```sh
cargo build --locked --release --features fleet-bench
node tests/fleet.mjs
SPREAD_MS=1000 node tests/fleet.mjs
```

The runner creates a temporary database, seeds 10,000 pilots and generates one credential per Org. Only the feature build with the fixture environment set replaces the normal WebSocket endpoint. One extra control socket injects test changes and receives no gameplay events. The 100 SDK sockets each submit 100 queues and subscribe to one public feed and one private feed. There is no global observer. SQLite durability and the scheduler are unchanged. The test checks the sequence of seven committed results per pilot, final balances, ore delivered and outstanding queue rows.

The prototype in `examples/fleet.mjs` caches a single price per station, order and contract fixtures, and the latest result per pilot. Public and private positions advance independently. A reconnect replays up to 16 public changes or replaces the public cache. The test deliberately crosses that boundary while checking that all 99 continuously connected clients see every change. Live readers have a separate 1,024-change buffer. Credential mapping and feeds are in-memory test infrastructure. Production accounts, permissions, full order books, matching, contract execution and restart recovery for these feeds remain open.

Time starts just before submission and ends on receipt of the last action result. CPU is server user plus system time from Linux procfs. Writes are process write_bytes. Growth includes the database and WAL. Outbound numbers count JSON payloads to SDK sockets, excluding protocol overhead and control traffic. Delivery measures the controller send through SDK receipt on loopback. It includes Node scheduling and excludes remote network costs. Price trials wait for all 100 clients before sending the next change. They measure latency at that cadence, not maximum throughput.

### Compact retry receipts

Adjacent accepted batches with equal actions in one transaction share an immutable `receipt_plans` row keyed by the first event cursor. The writer retains one previous encoding until commit. Each pilot keeps its request ID, revision, first action ID, cursor and acceptance time. Pending queues use the same plan reference. Queue replacement stores its new actions inline until completion. Receipt expiry follows the ID timestamp independently of event pruning and queue progress. Backups check foreign keys as well as SQLite integrity.

Run `RECEIPT_PLANS=shared node tests/fleet.mjs --admission-only` and repeat with `RECEIPT_PLANS=distinct`. Use the release fleet build below and set `AGENTIC_BIN` to compare saved binaries. Both workloads use timestamped IDs with 32-character labels, varying only the final cancellation target to control plan repetition. Each burst stops after 100 subscribed Orgs accept 10,000 batches with zero executed actions and 10,000 pending rows. These are medians of five interleaved trials per case on the local i5-12600K and Btrfs with FULL WAL. Payload counts SDK receive bytes through admission. Outbound requests, allocator activity and retention beyond the burst were unmeasured here.

| Plans and format | Wall ms | CPU s | Peak MiB | Writes B | DB + WAL growth B | Payload B | p50 / p95 / p99 / max ms | Receipt + plan B | Pending B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: | ---: |
| Shared, full | 82 | 0.09 | 42.83 | 8261632 | 7238872 | 234007 | 41.18 / 45.07 / 46.71 / 47.72 | 1953792 | 876544 |
| Shared, compact | 82 | 0.09 | 42.98 | 5931008 | 5009952 | 234032 | 36.74 / 44.95 / 45.22 / 45.56 | 602112 | 163840 |
| Distinct, full | 88 | 0.08 | 43.31 | 8409088 | 7288312 | 283297 | 40.61 / 50.82 / 51.36 / 51.68 | 1957888 | 876544 |
| Distinct, compact | 83 | 0.09 | 43.80 | 6848512 | 5800992 | 283120 | 35.12 / 47.06 / 48.33 / 48.47 | 1335296 | 163840 |

Receipt pages fell 69% with shared plans and 32% with distinct plans. Distinct orders require a plan insert each. CPU differences were within a single 10 ms accounting tick. The full distinct baseline missed the 50 ms median p95 target. The compact medians leave little headroom.

### Repeated mixed fleet benchmark

Use Linux, Node 24, and a release build with the fleet fixture. The driver starts the server in a separate process and runs all SDK sessions externally. It creates a temporary database and removes it after the restart audit. No game save is required. Use an isolated host, record its hardware, filesystem and storage limits, and keep the JSON lines report.

```sh
cargo build --locked --release --features fleet-bench --bin agentic-space
node tests/soak.mjs 500 >target/smoke.jsonl
node tests/soak.mjs 10000 >target/burst.jsonl
SPREAD_MS=1000 node tests/soak.mjs 10000 >target/paced.jsonl
node tests/soak-report.mjs target/paced.jsonl
```

The default is two waves. Set `WAVES` for a fixed count or `HOURS` for a minimum elapsed duration. For the day-long run on a candidate host, use the following commands. Check the candidate disk and transfer budget first. The test runs a local driver on the same machine, so separate process CPU accounting does not remove contention from the generator. A provider's network meter will not see loopback traffic.

```sh
HOURS=24 SPREAD_MS=1000 node tests/soak.mjs 10000 >target/day.jsonl
node tests/soak-report.mjs target/day.jsonl
```

The driver keeps the same world, connections, pilot IDs, clocks and queues throughout the timed run. It submits one batch per Org per wave, with 100 pilots per batch. Each wave uses fresh timestamped IDs. The shared workload reuses one ID across distinct pilots. The next wave starts once all pilots return and settlement checks pass. Faster pilots may be idle between waves. This synchronized pattern exposes stragglers. It does not measure continuously full queues. There are no resets or direct gameplay state writes after the opening fixture.

- Each miner makes two round trips and deposits 20 ore into Org storage, refuels at the depot and returns to port.
- At each station five pilots sell ore to five buyers from another Org. All ten submit four refinery jobs each. They wait for the actual factory slots and retain the plates in station accounts. The two-slot limit and blueprint duration come from normal game rules.
- Each patrol takes a real lane from a core system to a wild belt, fires once at a fortified pirate outpost, clears its lock, jumps back, uses repair plates at the shipyard and refuels. The current chart has 84 eligible wild belts next to policed systems. The earlier measurements below used 17. Compare role counts before comparing throughput. Patrols return to their original stations before the next wave.
- The opening fixture sizes credits, station accounts, field ore, fuel depots and repair plates for a finite run. Raw ore moved to trading accounts is accounted for separately from field stock. Player orders provide demand. This exercises ongoing work without depending on a self-sustaining NPC economy.

The client checks action IDs, result order, fuel purchases, damage, shots, account goods, outstanding orders, wallets and Org stock. Each wave must drain all queue rows. After the timed interval a server restart and fresh subscriptions must recover balances, queues and receipt counts. SQLite page usage is measured after restart. The driver checks every live cohort, permits one minute of physical deletion lag and reports retained and expired counts separately. Old linear storage projections below describe builds before receipt expiry. A separate accelerated correctness run with `AGENTIC_BENCH_RATE=100 WAVES=12 node tests/soak.mjs 500` reached the 100,000-event retention limit and recovered 6,000 receipts. The report tool rejects accelerated or truncated logs.

The JSON lines include one record per wave, with admission and scheduled-result to SDK p50, p95, p99 and maximum milliseconds by activity. Clock bounds follow the mixed fleet benchmark below. Queue peaks reflect observed pending work on the SDK connections. End-of-wave backlog comes from SQLite. The report shows the worst per-wave percentiles. CPU and Linux write counters cover the server. Payload excludes initial sync, client acknowledgments at the transport layer, framing and TLS. The 30-day estimate scales the measured payload and retained receipt pages at a constant request rate. It excludes other tables, WAL space, checkpoints outside the interval, backups and provider overhead. Process writes measure disk traffic and cannot be added to retained storage.

Local i5-12600K on Btrfs, release fleet server with FULL WAL. Each run used 100 subscribed Orgs, 8,983 miners, 500 sellers, 500 buyers and 17 patrols. Each wave delivered 200,932 results. After two waves each world restarted with 20,000 receipts, 359,320 ore in Org storage and 16,000 newly manufactured plates. All runs had zero queued batches at each wave boundary. Synchronized submissions missed 50 ms p95 twice. Pacing spread 100 requests over a second and passed in both samples, with the second close to the threshold.

| Schedule / wave | Wall s | CPU s | Peak MiB | Writes B | DB + WAL growth B | Client → server B | Server → client B | Admission p50 / p95 / p99 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Burst 1 | 80.62 | 6.50 | 94.23 | 684097536 | 82185800 | 2416392 | 76383181 | 81.51 / 89.60 / 91.04 / 93.21 |
| Burst 2 | 80.66 | 9.69 | 102.73 | 1073192960 | 5510784 | 2416392 | 81533534 | 69.73 / 85.73 / 87.97 / 88.96 |
| Paced 1 | 81.49 | 21.65 | 118.33 | 1215979520 | 81671112 | 2416392 | 112036305 | 6.82 / 17.25 / 25.83 / 41.51 |
| Paced 2 | 81.51 | 16.85 | 121.28 | 1597173760 | 4670088 | 2416392 | 113280100 | 9.06 / 48.50 / 60.94 / 70.74 |
| Compact paced 1 | 81.52 | 15.56 | 117.54 | 1198399488 | 76231456 | 2416392 | 111832651 | 6.14 / 24.76 / 45.47 / 52.98 |
| Compact paced 2 | 81.49 | 16.68 | 123.05 | 1572904960 | 1811152 | 2416392 | 118957014 | 5.59 / 11.36 / 17.67 / 20.13 |

Initial sync used 360,329 bytes per run with a warm chart. The burst run took 161.32 s and 16.19 server CPU seconds including the wave boundary. The paced run took 163.06 s and 38.51 server CPU seconds. Peak SDK-observed pending work in the paced run was 181,699 actions across 10,000 pilots. Peak queue and retained page instrumentation was added after the burst run. Each row below gives throughput over both waves and the higher of the two per-wave timing bounds for each percentile.

| Activity | Results per wave | Burst / s | Burst p95 / p99 / max bound ms | Paced / s | Paced p95 / p99 / max bound ms | Compact paced / s | Compact paced p95 / p99 / max bound ms |
| --- | ---: | ---: | --- | ---: | --- | ---: | --- |
| Build | 4000 | 49.59 | 60.07 / 88.46 / 132.34 | 49.06 | 20.63 / 41.4 / 90.08 | 49.06 | 15.09 / 30.19 / 103.11 |
| Deposit | 17966 | 222.74 | 42.01 / 54.42 / 54.86 | 220.36 | 41.75 / 59.73 / 60 | 220.33 | 13.95 / 26.27 / 32.12 |
| Dock | 35983 | 446.12 | 114.18 / 117.05 / 120.72 | 441.35 | 32.84 / 50.89 / 67.69 | 441.29 | 21.55 / 53.7 / 156.24 |
| Fly | 53983 | 669.28 | 116.7 / 123.61 / 127.25 | 662.14 | 32.44 / 45.54 / 54.65 | 662.04 | 23.36 / 38.45 / 52.92 |
| Gather | 35932 | 445.49 | 93.69 / 99.95 / 102.16 | 440.73 | 30.33 / 48.41 / 61.86 | 440.66 | 40.35 / 70.12 / 94.94 |
| Jump | 34 | 0.42 | 38.44 / 39.36 / 39.36 | 0.42 | 27.3 / 35.82 / 35.82 | 0.42 | 14.38 / 15.96 / 15.96 |
| Limit | 4000 | 49.59 | 48.76 / 71.76 / 85.75 | 49.06 | 20.85 / 43.33 / 82.31 | 49.06 | 14.83 / 28.75 / 92.28 |
| Refuel | 9000 | 111.58 | 107.44 / 115.06 / 115.55 | 110.39 | 25.46 / 32.69 / 42.17 | 110.37 | 35.6 / 51.82 / 53.58 |
| RepairHull | 17 | 0.21 | 9.11 / 9.11 / 9.11 | 0.21 | 12.33 / 12.33 / 12.33 | 0.21 | 6.3 / 6.3 / 6.3 |
| Target | 17 | 0.21 | 7.69 / 7.69 / 7.69 | 0.21 | 48.9 / 48.9 / 48.9 | 0.21 | 5.71 / 5.71 / 5.71 |
| Undock | 35983 | 446.12 | 58.92 / 62.98 / 68.04 | 441.35 | 23.05 / 37.1 / 63.51 | 441.29 | 20.76 / 33.62 / 43.66 |
| WaitForIndustry | 4000 | 49.59 | 23.43 / 46.6 / 54.02 | 49.06 | 22.31 / 51.39 / 92.66 | 49.06 | 14.48 / 50.95 / 174.7 |
| weapon | 17 | 0.21 | 7.7 / 7.7 / 7.7 | 0.21 | 48.91 / 48.91 / 48.91 | 0.21 | 5.73 / 5.73 / 5.73 |

In the original paced save, 100,000 retained events occupied 51,236,864 bytes of pages, while 20,000 receipts occupied 6,397,952 bytes. At the same throughput and page density, 30 days would produce about 3,582 GB of outbound gameplay payload, 102 GB of receipt pages and 44,720 GB of process writes (decimal GB). Treat these as short-run sensitivity estimates. The event window stops growing in row count, but receipts must outlive it to prevent duplicate orders. Measure actual receipt density and storage growth over the day before selecting a plan. High write volume also warrants a disk endurance and throughput check before a long run.

With compact receipts, the same paced workload took 163.08 s and 32.25 server CPU seconds. It peaked at 181,709 pending actions across 10,000 pilots and recovered the same balances, counts and empty queues. The 20,000 receipts used 602,112 bytes plus 188,416 bytes of plans, down 88% combined. At this density, 30 days projects to 12.56 GB of receipts and plans, 3,668 GB outbound and 44,052 GB of process writes. This fixture uses short wave keys and repeated orders. SDK-generated 32-character keys and diverse actions raise the storage requirement. Payload increased 2.4% and peak memory rose 1.77 MiB. Scheduling and update grouping vary between runs. A single pair cannot establish a CPU or latency improvement.

These samples do not verify sustained latency, 24-hour growth, exact action-start and post-commit latency, or the monthly VPS budget. Record the candidate plan, region, included disk, transfer allowances, backup requirements, overage rates and observed provider usage alongside the day report.

### Hive patrol comparison

Run `WAVES=1 AGENTIC_BENCH_RATE=5 node tests/soak.mjs 10000` with the release fleet build described above. Add `SPREAD_MS=1000` for paced traffic. Compared local commit `b5216fc` with hives on the same machine and filesystem. Each run used the default seed, 10,000 pilots, 100 Orgs and 100 subscribed connections. The 17 patrols still fire one shot each. Each now explicitly ceases fire and earns no cash. Only the opening fixture fortifies the bases so they survive repeated waves. The first burst ran baseline first, the repeat ran hives first.

| Run | Wall s | Server CPU s | Peak MiB | Written B | DB growth B | In B | Out B | Admission ms p50 / p95 / p99 / max |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| Base burst | 16.19 | 4.62 | 94.79 | 609,447,936 | 76,341,264 | 2,416,392 | 75,459,777 | 108.73 / 237.32 / 256.67 / 258.81 |
| Hives burst | 16.23 | 4.92 | 94.95 | 594,124,800 | 73,490,136 | 2,416,647 | 75,579,440 | 118.1 / 317.17 / 321.75 / 325.17 |
| Base repeat | 16.22 | 4.85 | 96.50 | 610,848,768 | 76,345,240 | 2,416,392 | 75,494,399 | 101.96 / 221.8 / 230.67 / 234.2 |
| Hives repeat | 16.20 | 4.76 | 94.13 | 599,064,576 | 73,514,976 | 2,416,647 | 75,808,002 | 109.76 / 263.64 / 274.95 / 275.52 |
| Base paced | 17.09 | 11.17 | 107.78 | 912,863,232 | 76,061,272 | 2,416,392 | 99,157,266 | 8.12 / 42.75 / 53.37 / 53.83 |
| Hives paced | 17.10 | 10.36 | 106.80 | 931,483,648 | 73,325,888 | 2,416,647 | 98,938,593 | 7.99 / 27.85 / 60.09 / 64.84 |

Results per second over each run. Grouped activities each have the listed rate.

| Activity | Base burst | Hives burst | Base repeat | Hives repeat | Base paced | Hives paced |
|---|---:|---:|---:|---:|---:|---:|
| Limit, Build, WaitForIndustry | 246.83 | 246.27 | 246.40 | 246.60 | 233.72 | 233.14 |
| Undock, Dock | 2220.44 | 2215.40 | 2216.56 | 2218.31 | 2102.49 | 2097.25 |
| Fly | 3331.19 | 3323.63 | 3325.36 | 3328.00 | 3154.23 | 3146.37 |
| Jump | 2.10 | 2.09 | 2.09 | 2.10 | 1.99 | 1.98 |
| Gather | 2217.29 | 2212.26 | 2213.42 | 2215.17 | 2099.51 | 2094.28 |
| Target | 1.05 | 2.09 | 1.05 | 2.10 | 0.99 | 1.98 |
| weapon, RepairHull | 1.05 | 1.05 | 1.05 | 1.05 | 0.99 | 0.99 |
| Deposit | 1108.65 | 1106.13 | 1106.71 | 1107.59 | 1049.75 | 1047.14 |
| Refuel | 555.37 | 554.11 | 554.40 | 554.84 | 525.87 | 524.56 |

All six runs drained the queue and passed restart verification. Synchronized admissions missed the 50 ms p95 goal. Paced p95 passed. Admission occurs before patrols reach the belts. These short accelerated samples cannot isolate the cause of burst variance or establish 24-hour capacity. They do not measure sustained wild mining, heavy raid traffic, allocation counts or VPS storage and transfer charges. For the bot and Devourer lifecycle with a subscribed client and restart, run `node tests/hives.mjs` against the fleet build.

### Mixed fleet benchmark

Run the 500-pilot smoke test before the full burst and paced waves. Each command creates and removes its own temporary world. Use Linux, Node 24 and a release server. `AGENTIC_BIN` overrides the executable.

```sh
cargo build --release --locked --features fleet-bench --bin agentic-space
node tests/mixed.mjs 500
node tests/mixed.mjs 10000
SPREAD_MS=1000 node tests/mixed.mjs 10000
node tests/mixed.mjs 500 --restart
node tests/mixed.mjs 10000 --restart
```

The fixture uses the bundled galaxy seed, real-time clock, SQLite WAL with FULL sync and one SDK subscription per Org. A separate client discovers wild belts during setup and disconnects before measurement. Each Org sends one 100-pilot batch. The paced runs spread departures across one second. A single external Node process runs the controllers on the same host as the server.

* 79 miners fly out, gather twice, return and deposit 790 ore in Org storage.
* Ten sellers unload five ore each. Ten buyers from another Org trade on that station, refine ten batches and load 20 plates. The fixture transfers opening ore from the field and seeds pilot credits. Recipe durations and station slot counts are unchanged.
* One patrol flies into a separate wild belt, finishes a damaged pirate outpost, takes damage and salvages one plate.

The driver checks the sequence and outcomes of pilot actions, weapon hits, final ship state, storage, trade history, account credits, receipts and empty queues. Normal runs require every expected private result over the wire. Time begins after initial sync and ends at the last result. CPU covers the server process. Peak RSS includes startup. Writes use Linux process counters and growth measures the database plus WAL. Network counts are binary payload bytes, excluding WebSocket framing and transport overhead. The already cached chart makes initial sync smaller than a cold launch.

Local i5-12600K, Btrfs, one run per pattern on 333e8e9. All ended with zero pending batches. The smoke test delivered 3,185 results and each full wave delivered 63,700.

| Pilots / Orgs / schedule | Wall s | CPU s | Peak MiB | Writes B | Growth B | Sync B | Client → server B | Server → client B | Admission p50 / p95 / p99 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 500 / 5 / burst | 32.26 | 0.11 | 17.91 | 10469376 | 6130592 | 12835 | 47181 | 142814 | 7.37 / 9.01 / 9.01 / 9.01 |
| 10000 / 100 / burst | 32.39 | 1.87 | 71.42 | 207171584 | 62065096 | 257580 | 953006 | 16747549 | 64.73 / 72.53 / 75.84 / 76.86 |
| 10000 / 100 / paced | 33.25 | 4.89 | 97.52 | 405012480 | 61354472 | 257580 | 953006 | 29281045 | 4.76 / 8.43 / 9.74 / 11.77 |

The 10,000-pilot burst missed the 50 ms p95 receipt target. A repeat with additional final balance checks also missed at 75.93 ms p95. Pacing reduced admission latency but increased CPU, writes and payload bytes. Results include the cost of matching trades and broadcasting book changes. No individual subsystem was isolated in this comparison.

The last columns bound elapsed time from the scheduled result to the SDK frame callback. Intersect the clock origin intervals from request send, server acceptance timestamp and response arrival, allowing for millisecond truncation. The full burst interval was 25.94 ms wide and the paced interval was 2.54 ms wide. These bounds include scheduler delay, durability and delivery. They do not independently measure action start or the exact post-commit delay. The JSON report includes p50, p95, p99 and maximum for each activity.

| Activity | Results per full wave | Burst / paced results per s | Burst p95 / p99 bound ms | Paced p95 / p99 bound ms |
| --- | ---: | --- | --- | --- |
| Build | 1000 | 30.88 / 30.08 | 64.7 / 84.87 | 7.37 / 9.2 |
| Deposit | 7900 | 243.92 / 237.63 | 53.31 / 54.6 | 10.89 / 19.98 |
| Dock | 8900 | 274.79 / 267.71 | 21.77 / 22.69 | 15.91 / 20.15 |
| Fly | 15900 | 490.92 / 478.26 | 75.71 / 80 | 17.1 / 26.67 |
| Gather | 15800 | 487.83 / 475.25 | 84.86 / 87.35 | 18.97 / 23.57 |
| Limit | 2000 | 61.75 / 60.16 | 51.07 / 69.08 | 8.66 / 16.23 |
| Load | 1000 | 30.88 / 30.08 | 15.04 / 24.03 | 10.16 / 30.71 |
| Salvage | 100 | 3.09 / 3.01 | 55.15 / 55.94 | 10.09 / 19.22 |
| Target | 100 | 3.09 / 3.01 | 11.08 / 12 | 9.04 / 17.3 |
| Undock | 8900 | 274.79 / 267.71 | 80.75 / 86.4 | 10.12 / 12.98 |
| Unload | 1000 | 30.88 / 30.08 | 13.3 / 14.03 | 7.29 / 9.13 |
| WaitForIndustry | 1000 | 30.88 / 30.08 | 44.39 / 56.72 | 13.8 / 33.14 |
| weapon | 100 | 3.09 / 3.01 | 11.09 / 12.02 | 9.05 / 17.3 |

In the separate `--restart` test, the driver hides one 100-pilot acceptance response from its SDK, waits for the first buyer's limit order result and sends SIGKILL to the server. It reopens the same SQLite world on the same port. The disconnected SDK retries the pending request and the driver compares the response with the withheld one. All Orgs resubmit their original orders and must get identical receipts. After reconnect a snapshot can replace intermediate notifications, so this test also verifies the entire durable event sequence and every pilot's action IDs in order.

Both crash tests passed. Time from initiating the kill through all sessions becoming fresh and recovering the lost acknowledgment was 119 ms for five Orgs and 291 ms for 100. Replaying all 10,000 requests left exactly 10,000 durable receipts, 63,700 verified action and weapon results, 79,000 ore in Org storage, 1,000 trades, 2,000 manufactured plates, 100 salvage plates and zero queued batches. Recovery times exclude the final full replay and audit.

These are short waves with finite opening inventories. Pilots finish at different times. See the [repeated mixed fleet run](#repeated-mixed-fleet-benchmark) for unattended resubmission and peak SDK queue measurements. Long-term retention, controller CPU, TLS overhead and the 24-hour VPS cost target remain unverified. Do not extrapolate WAL growth or monthly costs from a fresh database's first wave.

### Live fleet battle and reconnect surge

Use the mixed fleet release build and the same local setup above. The first two Orgs each field 100 Kestrels at one wild jump point. Each pilot targets a single opponent on the other side. The other 98 Orgs run the mixed plans, including pirate patrols. Both runs submit synchronously. For a smaller smoke test replace 10000 with 500.

```sh
node tests/mixed.mjs 10000 --battle
node tests/mixed.mjs 10000 --surge
```

In the second run two extra passive SDK sessions follow the combatants. Local TCP relays stop reading after initial sync. Just before the second volley all 100 controllers disconnect together. Their SDKs automatically reconnect using the previous feed cursors. The test requires replayed combat events before the connections become ready. It checks shot targets and damage, private victim updates, clone locations, survivors, balances, ship state and queues. Both observers must converge to the controllers’ final views.

One release sample per condition on the same i5-12600K and Btrfs filesystem. Both delivered 63,326 results with 700 player shots, 100 destroyed ships and zero queued batches left. During the nine seconds from first to last player shot, 22,148 results reached unrelated Orgs in each run. Admission exceeded 50 ms p95 in both runs, before the disconnect.

| Run | Wall s | CPU s | Peak MiB | Writes B | Growth B | Controller upload B | Controller download B | Admission p50 / p95 / p99 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Battle | 32.37 | 1.79 | 70.76 | 204177408 | 63109264 | 940348 | 16151299 | 45.10 / 58.50 / 61.17 / 61.48 |
| Surge | 32.38 | 1.92 | 71.78 | 204029952 | 63092736 | 950948 | 16098499 | 44.02 / 64.10 / 64.59 / 66.47 |

Controller traffic excludes 257,653 initial sync bytes each run. The two observers together added 152 upload and 275,220 download bytes including sync. Disconnect to ready took 157.76 / 163.27 / 163.33 / 163.34 ms at p50 / p95 / p99 / maximum. All 200 second-volley shots replayed. The relays held reads throughout the measured 10.02 s, with 109,075 and 107,622 bytes queued across Node and kernel receive buffers at release. No viewer frame arrived during the hold. The two sessions reached final battle state in 9.62 and 18.99 ms after resuming. This measures delayed SDK consumption. It does not establish saturation of server send buffers, indefinite slow-reader behavior or graphical rendering costs.

Scheduled-result to SDK callback bounds use the method above. Clock uncertainty was 17.49 ms in the battle and 8.12 ms during the surge. Replayed shots include the offline interval. Several activity bounds exceeded 100 ms, including gathering during the surge. These samples do not isolate a cause or prove the separate latency targets.

| Activity | Count | Battle / surge results per s | Battle p95 / p99 / max bound ms | Surge p95 / p99 / max bound ms |
| --- | ---: | --- | --- | --- |
| Build | 980 | 30.27 / 30.26 | 71.5 / 100 / 100 | 66.68 / 71.87 / 71.88 |
| Deposit | 7742 | 239.16 / 239.08 | 58.38 / 59.39 / 61.18 | 66.02 / 67.68 / 67.79 |
| Dock | 8722 | 269.43 / 269.34 | 52.22 / 53.11 / 53.83 | 45.95 / 49 / 49.45 |
| Fly | 15582 | 481.34 / 481.18 | 54.99 / 59.06 / 60.02 | 70.73 / 71.93 / 73.87 |
| Gather | 15484 | 478.32 / 478.16 | 68.88 / 73.71 / 74.12 | 123.49 / 127.94 / 130.28 |
| Limit | 1960 | 60.55 / 60.53 | 103.99 / 120.57 / 125.38 | 89.6 / 115.59 / 115.9 |
| Load | 980 | 30.27 / 30.26 | 13.13 / 16.84 / 17.95 | 12.03 / 12.94 / 13.26 |
| Salvage | 98 | 3.03 / 3.03 | 71.42 / 71.62 / 71.62 | 58.82 / 58.97 / 58.97 |
| Target | 298 | 9.21 / 9.2 | 13.15 / 13.19 / 13.2 | 91.81 / 91.84 / 91.84 |
| Undock | 8722 | 269.43 / 269.34 | 102.55 / 105.53 / 105.57 | 49.01 / 50.94 / 50.98 |
| Unload | 980 | 30.27 / 30.26 | 26.15 / 31.34 / 31.37 | 87.12 / 96.15 / 96.17 |
| WaitForIndustry | 980 | 30.27 / 30.26 | 48.21 / 56.21 / 56.83 | 35.04 / 39.25 / 49.05 |
| battleShot | 700 | 21.62 / 21.62 | 19.76 / 19.79 / 19.8 | 140.83 / 140.89 / 140.9 |
| weapon | 98 | 3.03 / 3.03 | 9.59 / 10.37 / 10.37 | 9.13 / 9.86 / 9.86 |

### Fleet submission and decoding

Compare release builds from 838f88a and the updated tree with the current `tests/fleet.mjs` harness and each build's own `examples/` SDK. Use the same Linux i5-12600K, Btrfs, default SQLite cache, WAL with FULL sync and 1,024-batch transaction cap. Set `AGENTIC_BIN` to each saved fleet release. Run five pairs, reversing order on even trials.

```sh
node tests/fleet.mjs --admission-only
node tests/fleet.mjs --admission-only --occupied
```

100 subscribed Orgs submit 100 pilots each at once. A separate fixture socket publishes updates. The second case gives every pilot distinct credits and appends to an existing seven-action trip before any action executes. It checks 20,000 durable receipts and queue batches plus the corresponding private notifications. Times include decoding in a single Node controller. Admission ends at the last response, before waiting for outstanding notifications. Medians below exclude initial sync and warmup. Peak memory is the server process high-water mark.

| Queue / build | Receipt p50 / p95 / p99 ms | Wall ms | Server CPU s | Peak MiB | Process writes B | DB + WAL growth B | SDK payload B |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Empty, before | 40.26 / 65.90 / 68.21 | 88.5 | 0.11 | 40.81 | 6742016 | 5842192 | 192620 |
| Empty, updated | 33.65 / 54.14 / 54.54 | 83.1 | 0.09 | 40.42 | 6598656 | 5792752 | 192412 |
| Occupied, before | 45.47 / 74.19 / 76.67 | 93.7 | 0.11 | 47.43 | 8740864 | 7959840 | 242718 |
| Occupied, updated | 42.95 / 69.87 / 70.62 | 93.0 | 0.13 | 47.50 | 8835072 | 7902160 | 242718 |

Only two of five updated empty bursts cleared the 50 ms p95 target. The worst reached 201.01 ms. No occupied burst cleared it. The occupied case spent 0.02 more server CPU seconds at the median. Distinct records still pay for comparison and encoding. In a separate five-pair check with the same updated server, changing only the SDK decoder reduced median p95 from 56.17 to 47.65 ms empty and 67.41 to 56.78 ms occupied. Results vary enough to preclude a tail latency guarantee.

An admission can reuse the previous different pilot's JSON within the same transaction when the complete record matches. Feed bytes also require matching pending count and head action. Each update still owns its payload copy. Time and catalog are fixed within the group. No additional encoding cache survives commit. The server skips receipt lookup only at queue high-water mark zero. The SDK decodes one-byte integers and short ASCII strings directly. Longer and non-ASCII strings retain strict UTF-8 decoding.

Full trips ran once per build in burst order before then updated, then with `SPREAD_MS=1000` in reverse order. Each completed 10,000 undocks, 20,000 flights, 20,000 gathering cycles, 10,000 docks and 10,000 sales, delivering 100,000 ore with zero backlog. The SDK verified privacy, replay and snapshot recovery.

| Pattern / build | Wall s | Server CPU s | Peak MiB | Process writes B | DB + WAL growth B | SDK payload B | Receipt p50 / p95 / p99 ms | Price delivery p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Burst, before | 32.44 | 1.15 | 66.20 | 111521792 | 46990880 | 5331225 | 50.68 / 56.87 / 58.15 | 2.10 / 3.10 |
| Burst, updated | 32.42 | 0.97 | 64.88 | 110030848 | 47048152 | 5161415 | 24.46 / 42.98 / 44.14 | 1.92 / 2.55 |
| Paced, before | 33.25 | 3.35 | 91.62 | 174211072 | 47313840 | 18494872 | 3.49 / 6.20 / 8.74 | 2.25 / 3.45 |
| Paced, updated | 33.25 | 3.32 | 91.60 | 175284224 | 47149472 | 18583055 | 3.24 / 6.00 / 7.13 | 2.26 / 2.95 |

Throughput across these runs was 300.8–308.4 actions/s each for undocking, docking and sales, and 601.5–616.9 each for flights and gathering. Payload excludes the initial 8,553,513-byte sync, publisher traffic and transport overhead. These samples do not isolate allocation counts, retained cache bytes, controller CPU, garbage collection or zero-subscriber costs. They do not establish 24-hour mixed workload capacity or VPS cost.

### SDK freshness and cache checks

The current binary fleet benchmark uses the commands above. It checks that the reconnecting Org exposes no current cursor, gets a fresh cursor after replay or snapshot replacement, and retains private data only for the authorized Org. Run `node tests/sdk-feeds.mjs` after packaging the desktop and building the debug fleet fixture to check the same privacy boundary through external JSON Lines tools. `node tests/multiplex.mjs` checks an outstanding change wait across a dropped upstream connection.

These release samples used the local i5-12600K and Btrfs, 100 Orgs with 100 pilots each, 100 subscribed SDK connections and a separate fixture publisher. Times cover submission through receipt of the final action. SDK payload bytes count inbound binary gameplay data during this interval, excluding transport overhead, the initial sync of 8,553,513 bytes and the publisher. Each run completed 10,000 undocks, 20,000 flights, 20,000 gathering results, 10,000 docks and 10,000 sales. Each delivered 100,000 ore with zero pending queue rows.

| Pattern | Wall s | Server CPU s | Peak MiB | Process writes B | DB + WAL growth B | SDK payload B | Receipt p50 / p95 / p99 ms | Price delivery p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |
| Burst | 32.43 | 1.10 | 64.42 | 110096384 | 46502472 | 5159746 | 51.27 / 79.34 / 80.58 | 1.87 / 2.32 |
| Spread over 1 s | 33.25 | 3.05 | 92.00 | 170426368 | 47404024 | 18396070 | 3.39 / 7.31 / 9.64 | 3.72 / 7.65 |
| Burst repeat | 32.47 | 1.25 | 65.36 | 109731840 | 46576464 | 5161161 | 40.83 / 59.40 / 61.57 | 2.01 / 3.03 |

Both bursts missed the 50 ms receipt p95 target. The repeat burst delivered 100 price changes to all 100 SDKs in 0.216 s using 0.06 server CPU seconds and 320,000 payload bytes. The paced price window overlapped pilot activity. These are short functional measurements. They do not measure controller allocations, peak backlog, sustained mixed activity, VPS capacity or monthly transfer and storage costs.

### Local results on the i5-12600K

Every successful run completed 10,000 undocks, 10,000 outbound flights, 20,000 gathers, 10,000 return flights, 10,000 docks and 10,000 sales. The 100,000 ore sold left each pilot with 20 credits, empty cargo and zero pending actions. One million local book reads added no requests. Each of the 100 price changes reached all 100 SDKs once. Only the authorized Org received its private order and contract. Both reconnect paths converged.

| Submission pattern | Elapsed s | CPU s | Peak MiB | Process writes bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 ms | Price delivery p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Burst | 32.88 | 4.37 | 157.1 | 187744256 | 48595720 | 29453540 | 431.0 | 3.22 / 6.30 |
| Spread over 1 s | 33.26 | 4.76 | 117.2 | 210849792 | 48848976 | 29454840 | 12.5 | 3.13 / 5.97 |
| Burst repeat, counting before SDK deduplication | 32.60 | 2.42 | 156.3 | 191086592 | 48900648 | 29453540 | 156.6 | 1.57 / 3.51 |

In the repeated burst, the 100 price changes alone took 0.22 seconds and 0.05 server CPU seconds for 10,000 deliveries and 698,400 JSON bytes. The paced price window overlapped pilot results, so its CPU cannot be attributed solely to prices. Both burst samples missed the 50 ms admission target. The spread run passed it. High run-to-run variation warrants repeated trials before making optimization claims. The workload does not measure sustained capacity, client resource use, commit-to-client pilot latency or peak internal backlog.

### Fleet optimization measurements

Run `node tests/fleet.mjs --admission-only` to isolate the synchronized queue burst. It checks that SQLite holds all 10,000 receipts and immutable batches after acknowledgment. Use `AGENTIC_BIN` to run a saved binary. The full runs below still execute and verify all seven actions per pilot. All runs use the same local i5-12600K and Btrfs filesystem.

Five alternating pairs of release builds compared commit `264ed1a` with the optimized server. The median of the per-run p95 acknowledgment times fell from 159.22 to 48.70 ms. Optimized samples ranged from 46.76 to 49.97 ms. Median server CPU during admission fell from 0.70 to 0.06 seconds, median peak RSS from 64.2 to 24.8 MiB and median process writes from 18,124,800 to 8,880,128 bytes. The full burst still missed the 50 ms goal at 54.34 ms, so the target remains open.

The writer reuses prepared statements throughout each transaction and encodes identical adjacent action plans once. The same acceptance bytes go to the event log and socket. Result serialization borrows pilot data. Committed private updates wake each affected Org once per transaction and flush together. Both scheduler and submission catch-up publish results after commit. A rollback publishes nothing. The larger WAL checkpoint interval shifts some writes beyond the admission window and increases temporary disk use. Thin LTO and one codegen unit increase release build time.

| Full trip | Elapsed s | Server CPU s | Peak MiB | Writes bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 ms | Price p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Baseline burst | 32.60 | 2.41 | 158.9 | 186376192 | 49100824 | 29453540 | 141.89 | 1.34 / 2.81 |
| Optimized burst | 32.39 | 0.83 | 67.8 | 135565312 | 62465952 | 29453540 | 54.34 | 2.43 / 6.44 |
| Optimized spread over 1 s | 33.25 | 2.29 | 64.4 | 198578176 | 61252024 | 29454440 | 7.42 | 4.24 / 6.91 |

All three full runs verified 70,000 ordered action results, 100,000 ore sold, zero pending work, one million local reads, private isolation and reconnects. The optimized burst used 66% less server CPU time and 57% less peak memory than the paired baseline. Price delivery was slower in this sample. The 100 public changes alone used 0.06 server CPU seconds and 698,400 payload bytes versus 0.05 seconds and the same bytes before. This short test does not establish sustained latency. Prices and contracts remain fixtures.

### Station inventory workload

Build both servers with `cargo build --locked` and `cargo build --locked --release --features fleet-bench`. Run `node tests/storage.mjs --fleet` to check mixed item lists, an Org handoff, direct transfer, restart snapshots, retry safety and visibility across Orgs. Run `node tests/fleet.mjs --storage` and `SPREAD_MS=1000 node tests/fleet.mjs --storage` for the shared inventory workload. Omit `--storage` to measure the original trip.

The extended trip adds 10,000 Org deposits and 10,000 Org withdrawals at Depot, each scheduled for 250 ms. Each pilot deposits all its ore and withdraws ten units before selling. Both runs checked every receipt and final cargo, 100,000 ore delivered, 20 credits per pilot, no remaining storage rows and no queued work. The base activity counts remain unchanged. Direct transfers and mixed item lists have correctness tests but no separate throughput measurements.

| Workload | Elapsed s | CPU s | Peak MiB | Writes bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 ms | Price p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Original burst on storage build | 32.40 | 0.82 | 69.2 | 138285056 | 62871888 | 30076460 | 55.52 | 3.32 / 6.74 |
| Storage burst | 32.89 | 1.03 | 89.2 | 202469376 | 85453784 | 43265520 | 55.86 | 4.32 / 9.28 |
| Storage spread over 1 s | 33.75 | 2.46 | 81.7 | 265940992 | 83879456 | 43266320 | 16.46 | 4.80 / 7.65 |

The extra results include moved quantities and the replacement bin balance. This increases durable history and network traffic. The burst still misses the 50 ms acknowledgment target. These short runs exercise one ore type per bin. Large inventories and sustained churn need separate measurements.

### Fixed hull propulsion

The standard fleet runs now verify that each of the 100 sessions reads its Kestrel quote without additional requests and all 10,000 pilots finish with two fuel units after flying empty and loaded. The shared travel table added 141 JSON bytes to each initial SDK snapshot for three hulls. Both runs completed the original seven-action workload (20,000 flights and 20,000 gathers, plus 10,000 each of undock, dock and sell) with zero backlog and 100,000 ore delivered.

| Workload | Elapsed s | CPU s | Peak MiB | Writes bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 ms | Price p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Burst | 32.39 | 0.71 | 70.8 | 140001280 | 63084856 | 30076702 | 46.81 | 2.77 / 6.88 |
| Spread over 1 s | 33.25 | 2.37 | 65.8 | 199753728 | 61772192 | 30077702 | 7.23 | 5.57 / 8.49 |

Both individual runs passed the 50 ms admission target. Prior burst measurements varied across runs. These results do not establish sustained latency or mixed-hull throughput.

### Queued refueling

Run `node tests/fleet.mjs --refuel` and `SPREAD_MS=1000 node tests/fleet.mjs --refuel` with the release fleet benchmark build. The standard seven-action trip remains unchanged. This variant adds one 250 ms top-off per pilot after selling. Both runs verified the original activity counts, 10,000 local quotes, 10,000 refuel receipts, 100,000 ore delivered, full tanks, 18 credits per pilot and zero pending actions. Refueling changes the wallet and tank in the same durable pilot row as queue advancement. The restart test retries the same request after settlement.

| Workload | Elapsed s | CPU s | Peak MiB | Writes bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 ms | Price p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Burst | 32.61 | 0.82 | 76.3 | 151404544 | 64711112 | 34283554 | 47.10 | 3.16 / 7.06 |
| Spread over 1 s | 33.50 | 2.50 | 72.5 | 226131968 | 71455328 | 34284654 | 8.29 | 3.12 / 5.69 |

Both admission samples passed the 50 ms target. The extra action produces an additional durable result and private update for each pilot. These runs exclude finite station fuel inventories and sustained multi-trip traffic.

### Live edits and repeating gathering

Action IDs are the pilot's absolute FIFO positions. Edits keep the original batch rows immutable, record cancelled ranges and prune rows behind the cursor. The pilot stores outstanding gaps, pause intent, failure and revision. A sorted deadline set supports removing an active action without scanning the fleet. Editing a pending entry can still walk that pilot's queue. Historical cancellation ranges and request receipts grow with edits. Retry an uncertain edit with the same request ID, revision and change.

Run `node tests/fleet.mjs --controls` and `SPREAD_MS=1000 node tests/fleet.mjs --controls` against the release fleet fixture. Each of 100 Orgs inspects one pilot, requests a pause and revokes it during flight. The harness verifies all 200 edit notifications. Each of 10,000 pilots queues a single gather that produces two five-ore cycles with the same action ID. Both runs completed 10,000 undocks, 20,000 flights, 20,000 extraction cycles, 10,000 docks and 10,000 sales. Each delivered 100,000 ore with zero backlog.

| Workload | Elapsed s | CPU s | Peak MiB | Writes bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 ms | Edit p95 / p99 ms | Price p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Burst | 32.36 | 0.89 | 70.8 | 151384064 | 61876824 | 33983650 | 51.33 | 42.07 / 42.53 | 2.73 / 4.89 |
| Spread over 1 s | 33.29 | 2.44 | 68.5 | 225288192 | 69792328 | 33984950 | 3.99 | 42.74 / 43.00 | 1.95 / 2.57 |

Ready edits share transactions of up to 128 commands. Before grouping, edit p95 was 179.77 ms and 113.54 ms respectively in single runs of the same scenario. Burst admission still exceeded 50 ms. These runs exclude long queues with many cancellations and sustained mixed-resource extraction.

### Depot repair yard

Version 5 stores the completed job count and next deadline in one row. The pinned recipe and stock determine remaining funding and cumulative consumption. Sales, credits, material balances, work deadlines and replay history commit atomically. Idle yards have no deadline. A due repair precedes sales at the same simulation time. On restart the simulation clock resumes from its persisted position. Time while the process was offline does not count.

Compared commit `161742c` and the yard on this machine with `cargo build --release --locked --features fleet-bench`, then `node tests/fleet.mjs` and `SPREAD_MS=1000 node tests/fleet.mjs`. Each run used 100 subscribed Org sockets plus a fixture control socket, 10,000 pilots, 100 synthetic price changes, 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales. All ended with 100,000 delivered and zero pilot backlog. The fixture scales storage and funded jobs to admit all cargo and checks final station stock on every Org.

| Build and arrivals | Wall s | Server CPU s | Peak MiB | Write bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 / p99 ms | Price delivery p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Previous burst | 32.35 | 0.73 | 70.6 | 149540864 | 63637552 | 33796774 | 56.73 / 57.32 | 2.26 / 6.21 |
| Yard burst | 32.38 | 0.78 | 69.9 | 151941120 | 63502792 | 34464644 | 45.76 / 45.95 | 3.21 / 5.39 |
| Previous spread over 1 s | 33.25 | 2.38 | 67.8 | 214056960 | 62706272 | 33797774 | 7.77 / 8.44 | 4.93 / 7.07 |
| Yard spread over 1 s | 33.26 | 2.42 | 67.8 | 229720064 | 72626784 | 36853444 | 6.91 / 7.21 | 1.71 / 4.86 |

Single runs. Previous burst admission exceeded the 50 ms target. Timing variation precludes claiming an admission improvement. Each sale carries station state in durable replay. Each changed commit broadcasts one public update across the 100 clients. Paced sales produced more updates, adding 9% SDK bytes and 7% server write bytes in this run. JSON excludes framing and transport overhead. The trip ends before the first repair. The economy example and socket test exercise completion separately. Sustained repair throughput, completion latency across Orgs and multiple yards remain unmeasured.

### Data-driven facilities

The server stores completed counts, ordered deadlines and Port inventory in one industry row. Depot inputs remain in materials. Immutable recipes and completed counts reconstruct intermediate stocks. Running jobs reserve one batch of each input. Load checks deadlines, available inputs, buffer bounds and funding. The server resumes at saved simulation time.

A commit records a full station view for the first sale and any facility completion, then recursive field changes for subsequent sales. The public feed retains a full snapshot and replays changes once per changed commit. SDKs combine the pinned definitions from startup with changing job state. A null deadline clears the old value. Stable keys follow from the pinned catalog.

Release runs use the same fleet commands and activity counts as the Depot repair yard test above. All 100 subscribed Org sockets saw 100,000 delivered ore across 10,000 pilots, with no pilot backlog. Baseline numbers are the prior yard runs. The fleet harness verifies recipe and status reads alongside final stock.

| Build and arrivals | Wall s | Server CPU s | Peak MiB | Write bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 / p99 ms | Price delivery p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Yard burst | 32.38 | 0.78 | 69.9 | 151941120 | 63502792 | 34464644 | 45.76 / 45.95 | 3.21 / 5.39 |
| Facilities burst | 32.44 | 0.75 | 71.7 | 150036480 | 64072304 | 34270419 | 40.85 / 41.13 | 2.73 / 6.28 |
| Yard spread over 1 s | 33.26 | 2.42 | 67.8 | 229720064 | 72626784 | 36853444 | 6.91 / 7.21 | 1.71 / 4.86 |
| Facilities spread over 1 s | 33.25 | 2.12 | 68.6 | 216879104 | 62849344 | 35955519 | 6.99 / 7.77 | 3.41 / 6.86 |

The initial full-view implementation sent 43,939,497 SDK bytes paced. Field changes reduced that to 35,955,519. Earlier burst runs recorded 58.04 and 59.08 ms p95 admission, missing the 50 ms target. The final result is one sample. Startup definitions, client CPU and transport overhead are outside trip measurements.

Run `cargo build --release --locked --example industry` then `TMPDIR="$PWD/target" target/release/examples/industry`. This separate accelerated SQLite run starts with 39,996 ice and a pending job. A pilot supplies four more. Processing completes 10,000 cycles and maintenance completes 10,000 cycles, with zero remaining stock or deadlines after reopening. On the project filesystem the simulation advance took 357 ms. The full process including setup and reopen took 390 ms wall, 327 ms CPU, 11.6 MiB peak RSS and 59,617,280 bytes of block writes, measured via Linux child resource usage. DB plus WAL reached 33,178,424 bytes. This groups due events into transactions of up to 512 with no subscribers. It excludes real-time individual commit latency, completion fanout and scaling to large catalogs.

### Managed markets and shared maintenance

The industry record includes station credit balances. Until its first trade a manager uses its pinned starting balance. Market fills, material stock, facility deadlines, pilot balances and receipts commit together. A new manufactured good uses the existing materials, cargo and warehouse records. At restore, cumulative production must equal use plus all station, cargo and warehouse inventory for each manufactured item. The check runs outside the live action path. The earlier economy and industry examples use the pre-market test fixture for reproducibility.

The same release fleet test as above still performs 10,000 undocks, 20,000 flights, 20,000 extraction cycles, 10,000 docks and 10,000 sales through 100 subscribed Org sockets plus the fixture control socket. The test scales the Depot target and budget to cover 100,000 ore at the initial bid. Every Org verified the empty manager wallet, Port kit quote and final ore stock. Both runs ended with no pilot backlog. These are single samples against the previous recorded baseline.

| Workload | Wall s | CPU s | Peak MiB | Write bytes | DB + WAL growth bytes | SDK JSON bytes | Admission p95 / p99 ms | Price delivery p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Managed burst | 32.54 | 0.90 | 77.0 | 170209280 | 76151552 | 35156354 | 47.25 / 47.78 | 3.62 / 5.49 |
| Managed spread over 1 s | 33.25 | 2.03 | 74.4 | 235012096 | 74101704 | 36863454 | 8.92 / 23.94 | 3.11 / 5.43 |

Against the prior burst the server used 0.15 more CPU seconds, 5.3 MiB more peak RSS and 12.1 MB more database plus WAL growth. Each action's material maps now include the kit item. Sales also persist a fill and the changed manager state for replay. The SDK receives only changed station fields after startup. The benchmark measures synthetic price delivery latency and admission. It does not measure sustained cross-station hauling, network framing, client CPU or production completion fanout. Run `node tests/market.mjs` after a debug build to exercise real kit trading and restart recovery. Use `cargo run --locked --example maintenance` for the supply and hauling comparison.

### Shared-world navigation workers

The normal server groups consecutive independent navigation orders at the same exact deadline. It keeps the global deadline index, single world clock, pilot IDs, Org inventories and one SQLite writer. A worker borrows the due pilots' queues and reads the galaxy. No worker owns a database or advances its own clock. This lets one busy system use several cores and lets a fleet spread across systems share one connection.

The server looks for at least 32 pilot deadlines at the same time before preparing a group. It stops at the transaction limit, the next timestamp, a target lock or the first action outside Undock, Fly and Dock. It sorts the work by system, then uses up to four threads for groups of 192 or more. Small groups run inline. Queue ordinals, per-pilot events and new deadlines are assigned in the original order. Jumps, combat, extraction, facilities and transfers still resolve on the writer. No time dilation or simulated time is added.

One event prefix and one observation per system and survey visibility are encoded per group. Each pilot has a separate private projection. A 16-slot transaction cache uses system ID to select a candidate and full pilot record equality to reuse JSON. Admission also checks the queue head and length before sharing a private view. Slots expire at commit. An Org receives all its sensor frames in order with one wake per group. Every notification follows a successful FULL WAL commit. Tests compare private frames, sensors, replay bytes and reopened state after an injected write failure and a retry.

#### Isolated replay

Use a fresh process for each Linux run. Zero selects the original ordered action path with the same writer and record cache. One runs the grouped path inline. Two and four cap the thread pool in benchmark builds.

```sh
for n in 0 1 2 4; do
  AGENTIC_BENCH_WORKERS=$n cargo test --release --locked --lib --features fleet-bench durable_navigation -- --ignored --nocapture
done
```

The fixture assigns each of 100 Orgs 100 pilots split across eight systems. Each pilot undocks, flies to the fuel depot, returns to port and docks. The timer covers the 40,000 completions including persistence. It excludes admission, simulated waits and verification. There are zero sockets, subscribers and network bytes. Process CPU uses 100 ticks per second on this host. For comparison the test hashes the 50,000 durable events and reopened state. The five runs per configuration rotate execution order. All 20 digests matched. Values are medians.

| Workers | Wall ms | CPU s | Peak MiB | Written B | Growth B | Undock and Dock each/s | Fly/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Ordered | 388.82 | 0.28 | 24.97 | 87,961,600 | 29,952,104 | 25719 | 51438 |
| 1 | 343.63 | 0.25 | 25.44 | 87,928,832 | 29,952,104 | 29101 | 58203 |
| 2 | 354.46 | 0.27 | 25.73 | 87,928,832 | 29,952,104 | 28212 | 56423 |
| 4 | 322.37 | 0.26 | 25.85 | 88,076,288 | 29,952,104 | 31020 | 62041 |

Grouping alone reduced median time by 11.6%. Four workers saved another 6.2% over grouping inline, or 17.1% overall. Two workers took longer than one in these samples. Individual runs overlapped. Keep the small-group inline path and cap the pool at the lesser of four and available CPU parallelism. The thread pool starts on demand, and pool creation failure falls back to the inline path.

#### Live SDK comparison

Build both revisions with `cargo build --locked --release --features fleet-bench`. Use the same JS driver with `AGENTIC_BIN` pointing to each release executable. Main is `fd1e5fb`. The comparison uses one Linux host and filesystem, the same catalog and inputs, 10,000 pilots, 100 Orgs, 100 WebSockets and 100 subscribed SDK clients. Pacing spreads submissions over one second. Network counts cover gameplay payloads after sync. Growth includes the allocated database and WAL. Timing from scheduled completion to SDK receipt includes clock uncertainty, the server wake interval, persistence and delivery.

```sh
node tests/mixed.mjs 10000 --transit
SPREAD_MS=1000 node tests/mixed.mjs 10000 --transit
node tests/mixed.mjs 10000
SPREAD_MS=1000 node tests/mixed.mjs 10000
```

The transit workload runs the same four orders as isolated replay. Each Org observes all eight systems. The tables give medians of three runs per setting, reversing the build order on the middle pass. Each activity cell gives completions per second followed by p95 and p99 upper bounds in milliseconds.

| Run | Wall s | CPU s | Peak MiB | Written B | Growth B | In B | Out B | Admission p50 / p95 / p99 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Main burst | 4.71 | 1.09 | 98.07 | 84,168,704 | 35,677,848 | 560,106 | 16,909,451 | 54.06 / 68.73 / 69.52 / 69.86 |
| Workers burst | 4.71 | 0.69 | 102.12 | 84,111,360 | 35,574,872 | 560,106 | 11,198,327 | 44.62 / 59.12 / 60.67 / 61.04 |
| Main paced | 5.52 | 3.4 | 123.03 | 115,970,048 | 39,793,536 | 560,106 | 38,115,790 | 7.05 / 12.99 / 14.21 / 15.08 |
| Workers paced | 5.52 | 1.75 | 127.19 | 116,301,824 | 39,810,232 | 560,106 | 24,451,693 | 6.59 / 8.85 / 10.53 / 12.81 |

| Activity | Main burst | Workers burst | Main paced | Workers paced |
| --- | ---: | ---: | ---: | ---: |
| Undock | 2123.51 / 167.74 / 168.91 | 2123.79 / 149.43 / 150.85 | 1811.93 / 86.61 / 106.01 | 1810.85 / 75.6 / 89.12 |
| Fly | 4247.03 / 246.14 / 260.06 | 4247.59 / 210.36 / 216.83 | 3623.86 / 105.93 / 137.62 | 3621.7 / 72.2 / 89.54 |
| Dock | 2123.51 / 141.98 / 152.01 | 2123.79 / 127.63 / 150.59 | 1811.93 / 96.06 / 112.91 | 1810.85 / 74.64 / 102.24 |

All twelve transit runs drained their queues. Median server CPU fell 37% for bursts and 49% for paced departures. Payload sent fell 34% and 36% respectively. Fewer socket wakes allow more updates per frame. Peak RSS rose about 4 MiB in both cases. Travel time is set by the game clock, so elapsed time barely changed. These comparisons combine grouping, the worker pool, cache reuse and sensor delivery changes. The isolated test above separates the incremental effect of dispatching work to other cores.

The mixed workload includes industry, trade, extraction and combat. Each configuration is a single sample. The same activity columns apply.

| Run | Wall s | CPU s | Peak MiB | Written B | Growth B | In B | Out B | Admission p50 / p95 / p99 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Main burst | 32.4 | 1.81 | 75.87 | 179,798,016 | 57,042,280 | 953,006 | 16,777,616 | 100 / 121.3 / 122.92 / 123.16 |
| Workers burst | 32.36 | 1.56 | 80.48 | 179,134,464 | 56,609,656 | 953,006 | 16,464,269 | 33.11 / 50.77 / 52.49 / 52.85 |
| Main paced | 33.32 | 5.03 | 86.93 | 274,341,888 | 59,323,192 | 953,006 | 21,594,220 | 7.86 / 31.64 / 43.07 / 44.57 |
| Workers paced | 33.29 | 4.7 | 86.7 | 261,206,016 | 61,384,656 | 953,006 | 20,690,470 | 8.23 / 35.03 / 39.49 / 51.81 |

| Activity | Main burst | Workers burst | Main paced | Workers paced |
| --- | ---: | ---: | ---: | ---: |
| Unload | 30.86 / 102.96 / 115.36 | 30.9 / 69.31 / 72.72 | 30.02 / 54.84 / 72.47 | 30.04 / 61 / 75.2 |
| Limit | 61.73 / 78.03 / 103.92 | 61.8 / 94.11 / 97.47 | 60.03 / 77.01 / 113.22 | 60.08 / 68.04 / 88.61 |
| Undock | 274.69 / 94.76 / 95.66 | 275 / 79.23 / 81.76 | 267.13 / 60.27 / 64.28 | 267.34 / 63.02 / 70.59 |
| Dock | 274.69 / 32.24 / 60.04 | 275 / 54.66 / 55.93 | 267.13 / 53.22 / 78.47 | 267.34 / 73.62 / 96.73 |
| Build | 30.86 / 51.28 / 69.71 | 30.9 / 77.17 / 83.6 | 30.02 / 81.97 / 113.85 | 30.04 / 69.98 / 104.01 |
| Fly | 490.74 / 122.21 / 123.51 | 491.29 / 103.09 / 106.97 | 477.24 / 60.65 / 67.98 | 477.61 / 78.26 / 117.33 |
| Target | 3.09 / 50.3 / 52.32 | 3.09 / 50.64 / 51.01 | 3 / 51.27 / 69.3 | 3 / 53.06 / 61.01 |
| weapon | 3.09 / 50.3 / 52.33 | 3.09 / 50.65 / 51.02 | 3 / 51.31 / 69.3 | 3 / 53.08 / 61.02 |
| Salvage | 3.09 / 56.56 / 57.93 | 3.09 / 17.54 / 18.06 | 3 / 54.47 / 68.29 | 3 / 53.78 / 66.48 |
| WaitForIndustry | 30.86 / 57.94 / 66.33 | 30.9 / 36.38 / 59.58 | 30.02 / 52.24 / 67.53 | 30.04 / 53.1 / 61.62 |
| Load | 30.86 / 66.03 / 81.77 | 30.9 / 60.67 / 72.92 | 30.02 / 46.85 / 66.08 | 30.04 / 48.99 / 56.7 |
| Gather | 487.65 / 54.1 / 57.89 | 488.2 / 68.04 / 70.03 | 474.24 / 53.56 / 66.46 | 474.61 / 57.42 / 66.39 |
| Deposit | 243.82 / 30.62 / 32.47 | 244.1 / 56.81 / 59.54 | 237.12 / 49.84 / 67.12 | 237.31 / 62.93 / 96.19 |

All four mixed runs drained 63,700 results and left zero queue batches per run. Burst admission exceeded the 50 ms p95 goal on both workloads. The worker path reduced the mixed burst's server CPU from 1.81 to 1.56 seconds. With pacing, CPU fell from 5.03 to 4.70 seconds while admission p95 increased from 31.64 to 35.03 ms. Individual activities varied. For example, mixed burst Gather p95 rose from 54 to 68 ms and Build rose from 51 to 77 ms. Paced flight p95 also rose from 61 to 78 ms, despite falling in the dedicated transit runs. Gather and Build still execute in order. A single pair of samples cannot separate the effect of scheduling from variation in commit timing and the 50 ms wake cadence. The delivery figures start at the due timestamp. They cannot independently establish post-commit latency or action-start latency.

A restart during settlement replayed all 500 submissions and drained 3,185 results. Twelve accelerated 500-pilot waves reopened with all 6,000 receipts and the 100,000-event retention limit reached. These local samples leave allocation counts, memory-copy costs, sustained 24-hour throughput, TLS overhead and monthly VPS storage and transfer costs unverified.

### Shared-field mining results

A mining completion changes the remaining stock seen by the next pilot. The writer still allocates ore in deadline and queue order. For consecutive starter-system extractions at one timestamp, it keeps the public observation and replaces each changed quantity before encoding the next event. A surveyed Org gets its own view. The cache also reuses the previous encoded pilot state only when a different pilot has an identical full record (including Org), pending count and queue head. Each action has its own receipt. A different deadline, a gap in event cursors or a new transaction ends reuse. Regional discoveries, skills and reserves continue through the original path.

The first trial reserved stock in order, then handed the awards to workers to finish cargo changes and encode results. On this workload the handoff added CPU cost. The server keeps mining on the writer and avoids re-encoding. Navigation retains its worker pool.

```sh
for n in 0 4; do
  AGENTIC_BENCH_WORKERS=$n cargo test --release --locked --lib --features fleet-bench durable_mining -- --ignored --nocapture
done
```

Each fresh process starts 10,000 pilots from 100 Orgs on the same field with 100,000 ore. The timed interval covers 20,000 extraction cycles and FULL WAL commits. Admission, simulated waits and verification are excluded. There are zero connections, subscribers or network bytes. Zero selects the ordered reference. In the discarded trial, one runs staged awards inline and four enables worker dispatch. In the final comparison, four selects the normal server configuration, which uses the cache for mining. Each trial rotated execution order. Medians use a 100 Hz CPU clock. Every sample produced the same digest of all 30,000 events and reopened state.

| Trial | Setting | Runs | Wall ms | CPU s | Peak MiB | Written B | Growth B | Gather/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Staging experiment | 0 | 6 | 185.9 | 0.14 | 20.59 | 32,391,168 | 11,553,376 | 107583 |
| Staging experiment | 1 | 6 | 173.49 | 0.12 | 21.04 | 32,407,552 | 11,553,376 | 115280 |
| Staging experiment | 4 | 6 | 180.93 | 0.15 | 21.49 | 32,382,976 | 11,553,376 | 110540 |
| Final | 0 | 8 | 196.02 | 0.14 | 20.56 | 32,169,984 | 11,553,376 | 102028 |
| Final | 4 | 8 | 156.29 | 0.1 | 20.54 | 32,178,176 | 11,553,376 | 127966 |

In the final comparison, caching cut median elapsed time by 20% and CPU by about 29%. The server still writes the complete intermediate view to every durable event. Database growth was identical and the difference in block writes was below 0.1%. The CPU samples have 10 ms resolution. Compare settings within each trial because the two trials ran at different times. The staging experiment is recorded here for context. The command above exercises the retained implementation.

For the live comparison, run the mixed fleet commands above with `AGENTIC_BIN` pointing to release builds of `243abef` and this change. Both use the same worker pool for navigation. The 10,000 pilots, 100 subscribed connections, seed, durability and filesystem match. The 24-hour run of the earlier build remained active on this machine. Each measurement is one sample. The activity table gives completions per second and scheduled-to-SDK upper bounds in milliseconds at p95 and p99.

| Run | Wall s | CPU s | Peak MiB | Written B | Growth B | In B | Out B | Admission p50 / p95 / p99 / max ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Prior burst | 32.46 | 1.76 | 79.87 | 177,471,488 | 56,920,592 | 953,006 | 16,544,305 | 46.42 / 75.69 / 77.2 / 77.85 |
| Cached burst | 32.38 | 1.67 | 86.56 | 178,991,104 | 56,481,072 | 953,006 | 16,530,453 | 41.62 / 59.02 / 60.19 / 61.86 |
| Prior paced | 33.28 | 4.12 | 85.92 | 257,105,920 | 61,101,144 | 953,006 | 20,702,809 | 7.01 / 24.86 / 39.35 / 39.43 |
| Cached paced | 33.27 | 4.17 | 86.38 | 262,668,288 | 61,347,624 | 953,006 | 20,181,813 | 9.86 / 37.11 / 46.88 / 47.7 |

| Activity | Prior burst | Cached burst | Prior paced | Cached paced |
| --- | ---: | ---: | ---: | ---: |
| Unload | 30.81 / 97.46 / 106.51 | 30.88 / 140.83 / 143.2 | 30.05 / 53.09 / 72.49 | 30.06 / 58.88 / 78.46 |
| Limit | 61.61 / 177.98 / 191.02 | 61.76 / 142.45 / 165.44 | 60.1 / 66.91 / 75.59 | 60.11 / 61.92 / 76.62 |
| Undock | 274.18 / 140.83 / 141.47 | 274.84 / 117.31 / 118.08 | 267.46 / 60.52 / 67.34 | 267.51 / 57.97 / 65.33 |
| Dock | 274.18 / 121.45 / 122.31 | 274.84 / 56.6 / 62.06 | 267.46 / 56.31 / 66.17 | 267.51 / 54.14 / 61.61 |
| Build | 30.81 / 126.63 / 130.36 | 30.88 / 115.53 / 126.23 | 30.05 / 65.7 / 86.82 | 30.06 / 63.3 / 72.08 |
| Fly | 489.82 / 113.9 / 115.41 | 491 / 280.75 / 290.97 | 477.82 / 59.82 / 67.18 | 477.91 / 60.39 / 68.75 |
| Target | 3.08 / 47.59 / 47.96 | 3.09 / 55.49 / 56.87 | 3.01 / 52.06 / 58.81 | 3.01 / 55.69 / 64.12 |
| weapon | 3.08 / 47.59 / 47.96 | 3.09 / 55.49 / 56.88 | 3.01 / 52.06 / 58.83 | 3.01 / 55.74 / 64.12 |
| Salvage | 3.08 / 50.44 / 51.62 | 3.09 / 37.98 / 39.8 | 3.01 / 56.18 / 64.86 | 3.01 / 54.58 / 77.18 |
| WaitForIndustry | 30.81 / 92.09 / 111.72 | 30.88 / 88.01 / 110.13 | 30.05 / 52.84 / 66.82 | 30.06 / 51.5 / 60.08 |
| Load | 30.81 / 60.47 / 66.21 | 30.88 / 72.16 / 76.57 | 30.05 / 51.03 / 68.08 | 30.06 / 50.33 / 66.3 |
| Gather | 486.74 / 176.92 / 181.74 | 487.92 / 85.73 / 86.9 | 474.82 / 65.94 / 75.65 | 474.9 / 65.27 / 71.91 |
| Deposit | 243.37 / 131.38 / 133.21 | 243.96 / 64.88 / 66.26 | 237.41 / 51.66 / 63.34 | 237.45 / 50.19 / 58.27 |

All four runs drained 63,700 results each. The burst sample improved Gather p95 but Fly p95 rose from 114 to 281 ms despite similar clock uncertainty (7.5 and 7.7 ms). Paced Fly and Gather p95 stayed within 1 ms of the previous build. Paced CPU increased by 0.05 seconds, and paced admission rose from 25 to 37 ms. Both paced samples passed the 50 ms admission goal. Both burst samples missed it.

Reversing the burst order gave Fly p95 of 172 ms on the prior build and 101 ms with caching. Gather p95 was 92 and 86 ms, server CPU 1.68 and 1.49 seconds and admission p95 55 and 63 ms respectively. Both repeats completed all 63,700 results with zero backlog. The flight regression did not recur. The two pairs show substantial variability under concurrent load and do not establish a general latency improvement.

The focused rollback test puts 400 pilots in reverse queue order against 997 ore, injects a failure when material rows are written, and verifies the same pilot gets the final two units after retry. Histories, private projections, survey visibility and reopened state match the ordered reference. A separate regional test verifies skill and reserve changes. These samples do not measure allocations or copying directly and cannot establish VPS costs or day-long capacity for the new build.

### Per-system action queues

This experiment leaves the server unchanged. Run on Linux from the project root.

```sh
cargo build --release --locked --example systems
python3 tests/systems.py --repeats 3
python3 tests/systems.py --clock live --layouts even --traffic burst --workers 1 4
cargo test --locked --example systems
```

Each system owns a real Store, queue deadlines, clock, local pilot IDs, station balances and SQLite WAL with synchronous FULL. Static round-robin placement gives each worker exclusive ownership of its systems. A worker merges their next deadlines in time order. It does not scan idle pilots. The single-system reference has all 100 Orgs together. The eight-system comparison assigns either 12–13 Orgs to each system or 65 Orgs to one hub and five to each remaining system. Each Org stays in one system. The one-worker row **within each layout** controls for the database and market split.

All runs submit 100 groups of 100 pilots. One group commits per admission. Burst arrivals share timestamp zero. Paced arrivals start every 10 ms over 990 ms. Fast mode skips scheduled sleeps while preserving every simulation timestamp. Live mode waits for each deadline. The timed interval starts before spawning workers and ends after the last pilot sale. It includes scheduling, request construction, execution, serialization and durable commits. Seeding and verification are outside the interval. Peak RSS includes startup. CPU uses process user plus system ticks at 100 Hz. Write bytes come from Linux process I/O. Growth counts DB and allocated WAL lengths before closing connections.

Each run completed 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales. All 10,000 queues drained and 100,000 ore sold for 200,000 credits. One later facility deadline remained per system by design. Verification reopens every save, checks pilot and station outcomes, retries 100 accepted requests per system and compares persisted history and state against the serial reference within the same layout. The independent restart test reuses local IDs in two systems with offset deadlines. No subscribers, connections or network bytes. Cross-system jumps, global IDs, shared Org inventory across systems, worker migration and many idle systems remain untested.

Fast replay on a Core i5-12600K, medians of three runs with worker order reversed on the middle pass. Admission measures service time per group and advance measures one system's due batch, excluding waiting for a worker. Batch sizes differ across layouts and traffic patterns. Percentiles are medians of per-run percentiles.

| Layout | Traffic | Workers | Wall s | CPU s | Peak MiB | Write bytes | Growth bytes | Admission p95 / p99 ms | Advance p95 / p99 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| single | burst | 1 | 0.836 | 0.55 | 18.7 | 180830208 | 72350704 | 2.52 / 3.00 | 260.87 / 260.87 |
| single | paced | 1 | 1.532 | 0.81 | 18.8 | 240033792 | 74511856 | 2.63 / 2.94 | 3.76 / 8.35 |
| even | burst | 1 | 0.819 | 0.54 | 35.4 | 114397184 | 91303576 | 2.12 / 2.43 | 33.49 / 34.34 |
| even | burst | 2 | 0.429 | 0.54 | 35.7 | 114233344 | 91303576 | 3.01 / 8.37 | 33.09 / 37.25 |
| even | burst | 4 | 0.254 | 0.63 | 39.5 | 111284224 | 91303576 | 3.03 / 3.71 | 33.45 / 38.23 |
| even | burst | 8 | 0.264 | 1.42 | 40.2 | 110907392 | 91303576 | 10.66 / 11.84 | 49.74 / 57.41 |
| even | paced | 1 | 1.538 | 0.79 | 35.4 | 168349696 | 104883096 | 4.10 / 4.73 | 3.45 / 4.21 |
| even | paced | 2 | 0.754 | 0.71 | 36.3 | 168038400 | 104883096 | 2.95 / 3.56 | 3.42 / 3.58 |
| even | paced | 4 | 0.483 | 0.85 | 37.3 | 159617024 | 104883096 | 3.57 / 4.18 | 3.76 / 4.57 |
| even | paced | 8 | 0.510 | 2.13 | 40.6 | 153292800 | 104883096 | 10.45 / 11.53 | 9.13 / 12.45 |
| hot | burst | 1 | 0.868 | 0.59 | 34.6 | 149315584 | 81451608 | 3.35 / 3.73 | 46.07 / 172.17 |
| hot | burst | 2 | 0.709 | 0.60 | 34.8 | 150462464 | 81451608 | 3.91 / 6.16 | 41.96 / 171.04 |
| hot | burst | 4 | 0.582 | 0.57 | 35.0 | 148840448 | 81451608 | 3.72 / 4.32 | 46.23 / 171.62 |
| hot | burst | 8 | 0.628 | 1.26 | 36.9 | 149233664 | 81451608 | 11.09 / 12.29 | 48.41 / 168.57 |
| hot | paced | 1 | 1.545 | 0.79 | 34.3 | 214802432 | 90970000 | 2.72 / 3.81 | 3.77 / 5.18 |
| hot | paced | 2 | 1.224 | 0.74 | 34.8 | 213426176 | 90970000 | 2.89 / 3.85 | 3.75 / 6.04 |
| hot | paced | 4 | 1.059 | 0.85 | 35.4 | 208216064 | 90970000 | 5.84 / 6.94 | 3.73 / 5.14 |
| hot | paced | 8 | 1.079 | 1.35 | 37.4 | 204791808 | 90970000 | 8.90 / 9.46 | 6.90 / 10.47 |

Real-time synchronized burst, one run per configuration. Each worker waited for its scheduled deadlines. Lateness is measured when a system's entire due batch returns from durable processing, including any wait behind other systems on the same worker. There are 56 system batches per run. This is distinct from individual action latency or client delivery latency.

| Layout | Traffic | Workers | Wall s | CPU s | Peak MiB | Write bytes | Growth bytes | Admission p95 / p99 ms | Advance p95 / p99 ms | Lateness p95 / p99 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| even | burst | 1 | 32.534 | 0.77 | 35.4 | 110546944 | 91303576 | 4.24 / 4.75 | 39.36 / 54.09 | 221.43 / 284.27 |
| even | burst | 4 | 32.343 | 1.23 | 38.7 | 106536960 | 91303576 | 11.26 / 11.88 | 78.91 / 90.71 | 126.31 / 152.35 |

Four workers reduced fast replay wall time by 3.22× for an even burst and 1.49× for a busy hub relative to one worker on the same eight saves. Eight workers increased CPU time and failed to improve median wall time in any layout tested. The hot system still serializes 65% of pilots. Moving independent systems off that worker cannot split the hub itself.

The live four-worker run reduced p95 batch lateness by 43% but increased CPU time by 60%. Individual batch service time rose under concurrent writes. The test does not isolate whether CPU scheduling, allocation or storage contention dominates. Neither live run kept p95 batch lateness under 50 ms. The next useful comparison is a shared commit writer with independent simulation workers, including actual Org fanout and a recoverable cross-system transfer.

### Pilot deadline indexes

Normal builds retain the original BTreeSet. The scheduler-bench feature enables a test-only selector and the deadlines example. Run from the project root on Linux.

```sh
cargo run --locked --release --features scheduler-bench --example deadlines
python3 -B tests/schedulers.py
for backend in tree heap wheel; do
  AGENTIC_SCHEDULER="$backend" cargo test --locked --all-features
done
```

The tree removes keys directly. The binary heap and timing wheel mark canceled sequence numbers, prune stale heads and compact when over half the entries are stale. The wheel uses 256 slots of 250 ms, each a min-heap with full timestamps and sequence numbers. A small tree indexes the earliest occupied interval per slot across revolutions. No timer is rounded to the bucket boundary. The first prototype scanned all slot heads on interval changes, taking 229.5 ns for the small varied queues. The occupied index cuts that to 114.2 ns.

Core i5-12600K, release, medians of six rotated passes of 500,000 completions. Each includes a peek, pop and insertion. Burst deadlines start together and repeat every second. Varied deadlines use deterministic delays of 1–90,000 ms. Edit runs also cancel and replace one live deadline per five completions. Verification compares every popped key and drains every surviving key against the tree outside the timer. Small queues are advanced round-robin without simulating inter-system routing.

| Queues × pilots | Pattern | Tree ns | Heap ns | Wheel ns |
| --- | --- | ---: | ---: | ---: |
| 1 × 10,000 | Burst | 30.9 | 49.1 | 57.2 |
| 1 × 10,000 | Varied | 90.8 | 59.7 | 52.1 |
| 1 × 10,000 | Varied with edits | 117.5 | 95.5 | 76.4 |
| 1,000 × 10 | Burst | 16.8 | 21.8 | 43.3 |
| 1,000 × 10 | Varied | 28.4 | 33.5 | 114.2 |
| 1,000 × 10 | Varied with edits | 37.7 | 54.8 | 186.1 |

The durable comparison uses the single-system, single-worker accelerated workload above with 100 Orgs of 100 pilots, FULL WAL and zero sockets, subscribers or network bytes. Each backend ran three times per pattern in rotated order. The 18 runs all matched the corresponding tree history and committed state, passed reopen and retry checks, and drained all pilot queues. Each completed 10,000 undocks, 20,000 flights, 20,000 extraction cycles, 10,000 docks and 10,000 sales. This trip has no queue edits. Measurements exclude idle waits and verification. Advance latency is per due batch, with just seven batches per burst run.

| Pattern | Index | Wall s | CPU s | Peak KiB | Writes B | Growth B | Admit p95 / p99 ms | Advance p95 / p99 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Burst | Tree | 0.811 | 0.54 | 19192 | 181239808 | 72350704 | 2.55 / 3.11 | 256.45 / 256.45 |
| Burst | Heap | 0.838 | 0.56 | 18888 | 182386688 | 72350704 | 2.26 / 2.65 | 259.20 / 259.20 |
| Burst | Wheel | 0.845 | 0.57 | 20432 | 182747136 | 72350704 | 2.59 / 2.88 | 247.73 / 247.73 |
| Paced | Tree | 1.404 | 0.72 | 19284 | 239312896 | 74511856 | 3.58 / 4.19 | 3.68 / 5.00 |
| Paced | Heap | 1.513 | 0.81 | 19060 | 239525888 | 74511856 | 1.87 / 3.07 | 3.87 / 8.88 |
| Paced | Wheel | 1.487 | 0.77 | 20912 | 237461504 | 74511856 | 2.87 / 3.67 | 3.76 / 8.41 |

Keep the tree. The wheel helped a single large varied queue in isolation. Neither alternative established an end-to-end advantage in the measured trips. Three samples with disk I/O cannot attribute small differences to the index alone. Revisit if large systems with widely dispersed deadlines become a measured bottleneck.

### One pilot deadline tree per system or per worker?

```sh
python3 -B tests/placement.py
cargo run --locked --release --example placement
```

The first command compares the eight-system fast replay above on four workers with identical ownership and FULL WAL commits. Each worker either merges two local BTreeSets through a heap of system heads or keeps one BTreeSet ordered by deadline, system, local sequence and pilot. The shared tree is a benchmark-only adapter for fresh stores. All admissions finish before undocking and all sales finish before facility work. This adapter does not handle interleaved facility wakes, snapshots during execution or rollback recovery.

Core i5-12600K, four release runs per row, alternating which variant goes first. Values are medians. Wall time skips simulated waits. CPU seconds sum across threads. Admission and advance show p95/p99 service milliseconds per Org and per system batch respectively. These exclude waiting and network delivery. Each run has zero connections, subscribers and network bytes.

| Layout | Traffic | Tree per | Wall ms | CPU s | Peak MiB | Writes MiB | Growth MiB | Admit ms | Advance ms |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| even | burst | system | 267.6 | 0.675 | 40.0 | 105.3 | 87.1 | 3.31/3.95 | 34.03/38.02 |
| even | burst | worker | 272.7 | 0.695 | 39.0 | 105.6 | 87.1 | 4.23/5.01 | 33.98/37.33 |
| even | paced | system | 479.1 | 0.845 | 37.8 | 148.4 | 100.0 | 3.04/3.63 | 3.74/4.68 |
| even | paced | worker | 481.8 | 0.815 | 38.5 | 149.2 | 100.0 | 3.65/4.24 | 3.68/4.79 |
| hot | burst | system | 582.1 | 0.550 | 35.1 | 142.7 | 77.7 | 3.19/3.93 | 46.90/168.84 |
| hot | burst | worker | 579.8 | 0.560 | 35.2 | 141.7 | 77.7 | 3.51/4.13 | 44.35/162.16 |
| hot | paced | system | 1113.6 | 0.815 | 35.4 | 201.1 | 86.8 | 3.11/3.92 | 3.83/5.70 |
| hot | paced | worker | 1119.4 | 0.805 | 35.6 | 199.1 | 86.8 | 3.23/3.76 | 3.71/5.77 |

All 32 runs drained the pilot queues, passed reopen and retry checks and matched the first system-tree run for each scenario across all six compared tables. Each run completed 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales. Median wall differences were under 2% with no consistent winner. The 65% hub more than doubled elapsed time for both variants. This comparison keeps the worker count fixed and cannot establish the gain from parallelism.

The second command isolates one worker with 2,500 active pilots. Each measurement replaces 250,000 due actions, with a fresh timer per completion. System trees update the outer heap once per system timestamp. The shared tree pops directly. Ten alternating passes per variant, median wall nanoseconds per completion. An untimed pass compares every emitted key and all remaining timers. No edits, persistence, gameplay or threads competing for workers.

| Active systems per worker | Delay | Per system ns | Per worker ns |
|---:|---|---:|---:|
| 2 | synchronized 1 s | 19.8 | 23.1 |
| 2 | varied 1–90,000 ms | 75.2 | 68.8 |
| 250 | synchronized 1 s | 11.1 | 22.4 |
| 250 | varied 1–90,000 ms | 41.4 | 65.7 |

Keep per-system timers in the multi-system experiment. The smaller trees helped at ten pilots per system even including the merge. That result covers only timer maintenance. A durable 1,000-system run with live subscriptions and inter-system travel remains unmeasured.

### Dedicated worker for a busy system

```sh
cargo build --locked --release --example systems
python3 -B tests/systems.py --hub --repeats 4
python3 -B tests/systems.py --hub --clock live --traffic burst
```

The hot layout has 6,500 pilots in system 0 and 500 in each of seven other systems. Round-robin assigns workers 7,000 / 1,000 / 1,000 / 1,000 pilots. Dedicating worker zero to the hub changes this to 6,500 / 1,500 / 1,000 / 1,000. System 4 moves off the hub worker. Its seven synchronized batches show how much delay a smaller system inherits from sharing a worker. Each policy retains four workers, eight independent FULL WAL stores, per-system timers and identical pilot inputs. No worker migration occurs during play.

The accelerated comparison alternates order over four passes on the i5-12600K. The live comparison runs once per policy with real deadline waits, round-robin first. Service times exclude queueing. Lateness includes waiting for the worker and the entire durable batch. The 56 batches per live run give only seven observations each for the hub and system 4, so their p95 and p99 both equal their maximum. No sockets, subscribers or network bytes.

| Replay | Policy | Wall s | CPU s | Peak MiB | Writes MiB | Growth MiB | Admit p95/p99 ms | Advance p95/p99 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| fast burst | round | 0.577 | 0.570 | 35.0 | 142.0 | 77.7 | 3.68/4.21 | 42.28/170.47 |
| fast burst | dedicated | 0.565 | 0.585 | 36.9 | 141.2 | 77.7 | 3.84/4.72 | 47.57/177.93 |
| fast paced | round | 1.008 | 0.750 | 35.4 | 197.8 | 86.8 | 3.66/5.27 | 3.74/7.22 |
| fast paced | dedicated | 1.068 | 0.855 | 37.6 | 198.1 | 86.8 | 3.81/5.67 | 3.86/6.93 |
| live burst | round | 32.444 | 0.850 | 37.3 | 139.3 | 77.7 | 6.99/8.57 | 65.19/182.53 |
| live burst | dedicated | 32.425 | 0.880 | 37.4 | 138.1 | 77.7 | 4.13/4.39 | 69.36/174.54 |

| Live policy | All p95/p99 ms | Hub median/max ms | System 4 median/max ms |
|---|---:|---:|---:|
| round | 74.02/194.12 | 61.59/182.68 | 65.14/194.12 |
| dedicated | 69.50/174.68 | 68.66/174.68 | 17.30/31.43 |

Both policies drained all pilot queues, passed reopen and retry checks and produced identical event histories and state across all eight databases for each workload. Each replay completed 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales.

Dedicating a worker shortened accelerated burst time by 2% but increased paced time by 6% and paced CPU by 14%. The busiest worker still runs all 6,500 hub pilots serially. Use this placement to protect nearby workloads when delays warrant it. The experiment establishes no general throughput gain.

### Station updates after market fills

Save the release systems executable from 2caadf7 as /tmp/systems-before, then run in the updated checkout.

```sh
cargo build --release --locked --example systems
python3 -B tests/systems.py --baseline /tmp/systems-before --layouts hot even --workers 4 --repeats 6
```

After the first fill in a transaction, refresh only the station where the trade settled. Dispatch is local. A facility completion resets the baseline. Move the facilities and market objects into the station view to avoid serializing them into a second JSON tree. The first snapshot, subsequent deltas and commit boundaries remain unchanged.

Fast replay on the i5-12600K, six alternating pairs per scenario. Each of 48 runs completed 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales. Every pilot queue drained. Each scenario matched its baseline across all six database tables checked by the harness and passed retry and reopen checks. Zero connections, subscribers and network bytes. Timing excludes waits and verification. Medians below use per-Org admission and per-system batch service times.

| Layout | Traffic | Build | Wall s | CPU s | Peak MiB | Writes MiB | Growth MiB | Admit p95/p99 ms | Advance p95/p99 ms |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| hot | burst | before | 0.616 | 0.615 | 35.0 | 141.7 | 77.7 | 4.39/4.99 | 46.46/170.46 |
| hot | burst | after | 0.526 | 0.490 | 35.0 | 142.8 | 77.7 | 3.47/4.08 | 45.31/117.22 |
| hot | paced | before | 1.096 | 0.800 | 35.3 | 196.7 | 86.8 | 3.67/5.39 | 3.85/5.47 |
| hot | paced | after | 1.020 | 0.740 | 35.4 | 197.7 | 86.8 | 4.84/5.65 | 3.31/5.34 |
| even | burst | before | 0.304 | 0.710 | 38.9 | 105.3 | 87.1 | 5.88/7.06 | 36.73/44.12 |
| even | burst | after | 0.330 | 0.740 | 39.7 | 105.8 | 87.1 | 6.59/9.18 | 27.07/30.36 |
| even | paced | before | 0.491 | 0.915 | 37.2 | 149.5 | 100.0 | 3.37/3.65 | 3.64/4.66 |
| even | paced | after | 0.481 | 0.815 | 37.3 | 150.6 | 100.0 | 3.21/3.89 | 3.41/4.19 |

The even burst initially took 9% longer despite a 31% reduction in p99 batch service time. Six more alternating pairs gave 264 vs 251 ms wall, 0.66 vs 0.62 CPU seconds and 37.37 vs 28.30 ms p99 batch time. The wall and CPU direction was unstable. Admission p95 also rose in the repeat (3.32 to 3.91 ms). Admission precedes all fills in this trace and the admission code is unchanged. The strongest evidence is lower burst batch latency. No claim about live SDK latency follows from these measurements.

### Direct fill deltas

Use the station update comparison above with the systems executable from a9025be and four alternating pairs per scenario. As before, each 10,000-pilot replay runs eight systems on four workers, with FULL WAL commits and no sockets, subscribers or network bytes. This isolates durable execution from SDK delivery. Each trip includes 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales.

The first fill still emits a full snapshot. Subsequent fills in the transaction check mutable fields against that snapshot and write only changed leaves into the patch and baseline. All local quotes and facility statuses are evaluated because purchases can affect other bids and dispatch can reserve inputs. Completions reset the baseline. Compare against the complete projection whenever a new type of trade changes production counters or other previously fixed fields.

A separate experiment tracked durable batch ends per pilot to skip empty SQLite deletes. In three paired hub runs the burst median moved from 0.560 to 0.571 s wall and 0.56 to 0.57 s CPU. Paced replay went from 1.059 to 1.031 s wall and 0.77 to 0.70 s CPU. Peak RSS increased in both. We dropped the extra index given the mixed results and added state for cancellations, migrations and restarts.

| Layout | Traffic | Build | Wall s | CPU s | Peak MiB | Writes MiB | Growth MiB | Admit p95/p99 ms | Advance p95/p99 ms |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| hot | burst | before | 0.542 | 0.480 | 35.0 | 141.4 | 77.7 | 3.12/4.44 | 47.80/120.54 |
| hot | burst | after | 0.514 | 0.445 | 34.9 | 141.0 | 77.7 | 3.39/6.41 | 43.00/94.04 |
| hot | paced | before | 1.026 | 0.715 | 35.5 | 197.9 | 86.8 | 3.71/4.65 | 3.30/5.03 |
| hot | paced | after | 0.995 | 0.665 | 35.5 | 199.2 | 86.8 | 3.94/4.89 | 2.79/4.58 |
| even | burst | before | 0.251 | 0.580 | 39.5 | 104.7 | 87.1 | 3.45/3.86 | 23.44/26.33 |
| even | burst | after | 0.254 | 0.605 | 39.0 | 105.4 | 87.1 | 4.30/5.70 | 19.21/21.75 |
| even | paced | before | 0.496 | 0.875 | 37.2 | 149.1 | 100.0 | 4.34/4.89 | 3.65/5.08 |
| even | paced | after | 0.476 | 0.765 | 37.9 | 148.6 | 100.0 | 3.16/3.66 | 3.14/4.40 |

All 32 runs drained their pilot queues, passed reopen and retry checks and matched the baseline event history and persisted state in the six compared tables. P99 batch service time fell across the four workloads. Even burst CPU increased 4% and admission p99 rose for both burst cases. All admissions precede market fills in this trace, so these increases cannot be attributed to executing the new projection during admission. The small sample does not establish a universal throughput gain.

A separate real-time check with `cargo build --locked --release --features fleet-bench` and `node tests/fleet.mjs` used 100 subscribed Org WebSockets and one control socket. The same activity counts delivered 100,000 ore with zero backlog. All Orgs saw the final station state. Isolation, replay and snapshot checks passed. Including admission and feed, wall time was 32.432 s, server CPU 0.84 s, peak RSS 76.42 MiB, writes 171,151,360 bytes, growth 76,364,688 bytes and JSON traffic 35,156,354 bytes. The 100 synthetic price changes had p95/p99 delivery of 2.37/7.11 ms. This single validation run does not measure a before/after WebSocket speedup.

## Frontier markets and industry

SQLite stores `exchanges` keyed by station and `production_jobs` keyed by simulation deadline. The writer commits changed books, changed job buckets, small aggregate counters, pilot records, queue cursors and event history atomically. Restart rehydrates the FIFO within each deadline and verifies ownership, recipe references, slot counts and manufactured goods accounting.

```sh
cargo build --locked --release --features fleet-bench --example frontier_load --bin agentic-space
target/release/examples/frontier_load
target/release/examples/frontier_load paced
node tests/frontier.mjs
node tests/fleet.mjs
```

The release store workload seeds one galaxy with 100 Port exchanges, 100 Orgs, 5,000 sellers holding five ore each and 5,000 buyers with 51 credits each. Every station has pilots from two Orgs. The 100 submissions each contain 100 pilots. Burst sends at time zero, paced staggers submissions by 2 ms. Actions include 5,000 unloads, 10,000 limit orders, 5,000 claims, 5,000 installation requests, 5,000 waits and 5,000 freight loads. Each run had 5,000 player fills, 5,000 refinery completions and 5,000 resource returns. On reopen, every seller had 50 credits, every buyer carried two plates and all 25,000 ore had returned. Zero pending work or paused pilots.

The timer includes durable commits with FULL WAL, ends before restart validation, and skips sleeps. It advances each timestamp through 101 s, then catches up remaining replenishment jobs to 230 s in one call. Admission and advance p95/p99 are milliseconds per submission and per deadline respectively. Advance percentiles exclude the final catch-up. Zero sockets, subscribers or network bytes. These are single runs on a Core i5-12600K. The intermediate variants measured storage and event costs during implementation. No durability setting changed.

| Implementation | Traffic | Wall s | CPU s | Peak MiB | Written MiB | Growth MiB | Admit ms | Advance ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| One aggregate row | burst | 7.052 | 5.490 | 32.9 | 1386.6 | 192.4 | 3.42/4.24 | 9.62/27.88 |
| One aggregate row | paced | 31.275 | 20.640 | 33.2 | 8049.4 | 193.5 | 7.46/8.10 | 10.12/13.36 |
| Station and deadline rows | burst | 4.621 | 3.730 | 30.6 | 562.5 | 177.7 | 2.47/3.65 | 6.27/27.03 |
| Station and deadline rows | paced | 14.161 | 7.220 | 30.7 | 1157.9 | 177.7 | 2.07/3.31 | 2.89/3.84 |
| Rows and incremental events | burst | 1.621 | 0.810 | 29.2 | 341.6 | 71.2 | 2.63/3.75 | 5.97/14.42 |
| Rows and incremental events | paced | 10.279 | 3.630 | 29.4 | 933.3 | 70.3 | 2.89/3.95 | 2.39/2.96 |

The last variant sends order mutations, new executions and changed account balances and avoids allocating entries for untouched deposits. Paced processing still writes nearly a gigabyte. Sparse deadlines cause more durable transactions. Each touched book is still rewritten as one row. A highly concentrated exchange and sustained multi-Org network delivery of these trades remain unmeasured.

The separate live starter regression used 100 subscribed Orgs and one control connection. All 10,000 pilots completed 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales. It delivered 100,000 ore in 32.438 s wall, 0.79 s server CPU, 78.26 MiB peak, 171,368,448 bytes written, 76,282,216 bytes growth and 35,156,306 JSON bytes. Admission p95/p99 was 45.93/46.09 ms. The synthetic price feed delivered at 2.18/6.67 ms p95/p99 with zero pilot backlog.

The single-socket Frontier regression submits one batch, verifies two gather cycles, a local sale, credit collection, refinery completion, an automatic wait and zero pilot backlog. It restarts and retries with the original request ID. A live run took 37.006 s with 8.07 MiB peak RSS, 827,392 write bytes, 234,840 bytes of growth and 10,057 decoded event bytes across 13 events. This excludes WebSocket framing, snapshot and acknowledgment bytes. CPU registered one 10 ms tick, too coarse for a precise estimate. One batch does not establish tail latency.

### Live exchange and private settlement regression

After the release build above, run each test separately on Linux with Node 24.

```sh
node tests/exchange.mjs
node tests/exchange.mjs paced
node tests/frontier_fleet.mjs
```

The exchange fixture uses 100 subscribed Org sockets, 100 pilots each and 100 Port books. Each book has 50 sellers and 50 buyers in different Orgs. Seeded sellers unload five ore each. Buyers start with 51 credits, pay 50 for five ore and one for refining. The fixture shortens the refinery recipe to 60 ms. Each run verified 5,000 unloads, 10,000 limit orders, 5,000 fills, 5,000 builds, 5,000 waits and 5,000 loads. All 10,000 plates arrived in holds. No pilots remained queued or paused. Delayed returns of 25,000 ore were still scheduled. The test disconnects one seller Org before buying and verifies restored history and private proceeds after restart.

| Submission pattern | Wall s | Server CPU s | Peak MiB | Write bytes | DB + WAL growth bytes | Received JSON bytes | Admission p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| Burst | 3.146 | 1.62 | 81.89 | 277164032 | 68029680 | 102050108 | 107.34 / 107.62 |
| 10 ms between Orgs in each phase | 3.804 | 1.95 | 80.48 | 367845376 | 68354640 | 97826708 | 42.10 / 49.82 |

One release run per pattern, measured from first submission through final delivery, excluding initial subscription and restart. Admission is the round trip for a 100-pilot batch across 100 submissions. The burst missed the 50 ms p95 goal. Both phases concentrate 50 simultaneous batches in the burst. Each changed public book goes to every Org, totaling 31,400 burst and 29,900 paced book frames. JSON excludes requests and transport overhead. These finite runs do not isolate commit-to-delivery latency, sustained load or a single hot station. The two-Org combat test separately checks recruitment, destruction during a jump, ownership isolation, salvage and durable queue pause.

### Incremental public order books

The same live exchange fixture above ran on the same machine with full durability before and after the feed change. Each row covers 5,000 fills and 5,000 completed builds with zero pilot backlog. The baseline used cf5b140. The new SDK applies compact order mutations and executions from each commit. Every Org still receives every active book. The server retains a full current projection for snapshots and serializes each replay frame once.

| Feed | Pattern | Wall s | Server CPU s | Peak MiB | Write bytes | DB + WAL growth bytes | Received JSON bytes | Admission p95 / p99 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Full | Burst | 3.116 | 1.52 | 83.72 | 290930688 | 69660128 | 101392408 | 106.11 / 106.84 |
| Incremental | Burst | 3.058 | 1.36 | 83.75 | 287383552 | 69437288 | 59148308 | 56.56 / 57.71 |
| Full | Paced | 3.784 | 1.95 | 80.52 | 366780416 | 68791360 | 97826708 | 41.95 / 44.73 |
| Incremental | Paced | 3.814 | 1.85 | 80.38 | 386854912 | 67125000 | 59026508 | 42.18 / 49.97 |

The burst missed the 50 ms p95 target. Each row is one observation. Timing affects how changes group into commits. Paced writes rose 5.5% in this run, then measured 367767552 bytes on repeat. No storage format or write policy changed. Repeat burst and paced admission p95 were 60.83 and 44.50 ms. These timings include client scheduling and cannot isolate server latency. The final test also verifies a partial plate fill and cancellation on all 100 clients outside the measurement, then checks the reconstructed book against a fresh restart snapshot.

### Binary market transport and 25 ms batching

This historical comparison predates the binary-only protocol. The current release fleet build supports the following commands. Append `paced` to stagger exchange submissions.

```sh
node tests/exchange.mjs
AGENTIC_BATCH_BOOKS=1 node tests/exchange.mjs
node tests/market-wire.mjs
```

One run per configuration on the same machine. All eight verified 10,000 pilots across 100 subscribed Org sockets, 5,000 player fills, 5,000 completed refinery jobs, 10,000 loaded plates and zero pilot backlog. After measurement, a separate connection resumed across three changes and the SDK compared all 100 reconstructed books to a fresh restart snapshot. Payload includes received JSON and binary WebSocket data, excluding transport framing, initial connections, requests and post-run checks. Admission measures a 100-pilot acknowledgment. Market delivery lag and client CPU are unmeasured.

| Mode | Pattern | Wall s | Server CPU s | Peak MiB | Write bytes | Growth bytes | Payload bytes | Messages | Admission p95 / p99 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| json | burst | 3.140 | 1.59 | 85.07 | 278937600 | 68320160 | 59123708 | 96301 | 115.84 / 116.73 |
| json | paced | 3.799 | 1.85 | 81.61 | 369590272 | 68278112 | 59026308 | 95101 | 42.24 / 48.25 |
| batch | burst | 3.054 | 1.27 | 84.95 | 281485312 | 67835704 | 59181008 | 66301 | 83.75 / 84.34 |
| batch | paced | 3.792 | 1.84 | 81.31 | 369434624 | 68022888 | 59051307 | 68900 | 26.68 / 53.25 |
| binary | burst | 3.036 | 1.44 | 84.57 | 277303296 | 68139720 | 33416808 | 96501 | 71.14 / 72.22 |
| binary | paced | 3.773 | 1.99 | 81.93 | 382177280 | 67698800 | 33390208 | 95001 | 30.97 / 42.56 |
| combined | burst | 3.022 | 1.36 | 84.77 | 284139520 | 69802624 | 33414708 | 66301 | 72.40 / 74.42 |
| combined | paced | 3.792 | 1.95 | 81.56 | 374378496 | 67833224 | 33390108 | 68894 | 18.95 / 26.78 |

Here json and binary send updates immediately. Batch uses JSON grouping and combined uses binary grouping. Binary reduced total payload by about 43%, including unchanged private traffic. That build retained JSON for older clients and encoded market records once per update. Compacting the replay log's retained strings brought peak RSS from 105 MiB in an exploratory binary burst to 85 MiB. Paced binary CPU was 0.14 s above JSON. This includes converting public JSON into binary and the measurement cannot attribute the full difference to encoding.

Batching saved messages but had little effect on bytes. The default stays immediate to avoid holding sparse market activity for 25 ms. Every burst missed the 50 ms admission p95 goal. Admission varies between runs and these samples do not establish a reliable latency speedup.

### Independent LZ4 blocks and grouped exchange publication

Compared 422a13f with the same release exchange fixture, default binary settings, 100 subscribed Org sockets and 10,000 pilots. Reproduce with the locked release fleet build above and `node tests/exchange.mjs`, then `node tests/exchange.mjs paced`. Use `node tests/market-wire.mjs` to check the decoder and fallback. Each run verified 5,000 unloads, 10,000 limits, 5,000 fills, 5,000 builds, 5,000 waits, 5,000 loads, 10,000 delivered plates and zero paused or pending pilots. The restart check compared 100 books. A separate reconnect recovered three missed changes.

| Build | Pattern | Wall s | Server CPU s | Peak MiB | Write bytes | Growth bytes | Received bytes | Messages | Admission p95 / p99 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 422a13f | Burst | 3.039 | 1.52 | 85.07 | 277983232 | 68069392 | 33416908 | 96501 | 71.77 / 72.04 |
| Grouped + LZ4 | Burst | 3.105 | 1.35 | 82.14 | 285442048 | 69369544 | 8030316 | 35682 | 57.93 / 58.26 |
| Grouped + LZ4 | Burst repeat | 3.025 | 1.37 | 82.53 | 277446656 | 68655456 | 8023125 | 35964 | 59.59 / 60.40 |
| 422a13f | Paced | 3.751 | 1.94 | 81.59 | 385576960 | 67205840 | 33390308 | 95001 | 22.34 / 42.62 |
| Grouped + LZ4 | Paced | 3.753 | 1.99 | 78.63 | 373305344 | 68354808 | 8064868 | 34416 | 29.08 / 51.84 |

Payload covers received WebSocket messages between submission and delivery, excluding handshakes, requests and framing. No client CPU or packet count measurements. Market records are compressed once for all subscribers. Each exchange commit wakes the public feed and each affected private feed once. Private frames already available share an independent compression block. No batching delay was added. TCP_NODELAY is enabled. The burst still exceeds 50 ms at p95. Paced p95 and CPU rose in this comparison. Timing varies, and the individual effect of TCP_NODELAY was not isolated.

An intermediate compression run before grouping exchange publications used 10.06 MB burst and 9.77 MB paced. A grouped trial with 4,096 submissions per transaction recorded 58.29 ms burst p95. The final build retains the 1,024 limit and FULL synchronous WAL durability.

### Chart, observations and public production capacity

Build with the locked release fleet command above. Run `node tests/geography.mjs` to check both clients, local queries, inter-Org visibility, wormhole travel, stale observations and restart. It uses a forced wormhole and faster test flights. The 2,500 systems and 24,937 POIs required one 75,320-byte chart across sequential connections. A simultaneous cold launch of 100 SDK sessions transferred 7,804,796 bytes including initial feeds in 0.132 s using 0.08 s server CPU. The chart lives in the JS process cache. Independent processes each download a copy.

The same Linux release fixture as the preceding table ran with 100 subscribed Org connections and 10,000 pilots. One observation each. Exchange rows used `node tests/exchange.mjs` and its paced variant. Both verified 5,000 unloads, 10,000 orders, 5,000 fills, 5,000 builds, 5,000 waits and 5,000 loads. The starter trip used `node tests/fleet.mjs` with one additional control connection and verified 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales. All passed with zero pilot backlog.

| Scenario | Wall s | Server CPU s | Peak MiB | Write bytes | Growth bytes | Received bytes | Admission p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| Exchange burst | 3.049 | 1.43 | 93.70 | 266682368 | 69479376 | 10212541 | 77.86 / 78.55 |
| Exchange paced | 3.799 | 2.09 | 88.17 | 374198272 | 68112424 | 10255467 | 27.23 / 51.72 |
| Starter burst | 32.461 | 1.19 | 96.10 | 184389632 | 79109440 | 6794828 | 61.20 / 62.26 |

The two burst runs missed 50 ms p95. Production deadlines and slot releases fan out to all 100 Orgs and added about 2.2 MB to exchange traffic compared with the preceding build. The starter workload puts all 10,000 pilots in one system. Private local contact reports and resource observations increased traffic from 2.80 MB to 6.79 MB and CPU from 0.86 to 1.19 s. Reports summarize crowded systems with a total count and at most 32 individual contacts. Synthetic price delivery measured 3.79/5.78 ms p95/p99. Sensor delivery latency, client memory and sustained combat remain unmeasured. Payloads exclude cold startup, framing and requests.

### Live maneuver benchmark

Build with `cargo build --release --locked --features fleet-bench`. Run `node tests/mixed.mjs 10000 --battle` for guns alone and `node tests/mixed.mjs 10000 --maneuvers` for the same fight with Face orders. Add `SPREAD_MS=1000` to pace the 100 submissions over a second. The two combat Orgs each field 100 Kestrels. The other 98 run their usual mixed plans. Each Org has one subscribed SDK connection. For the baseline, run the same battle driver with `AGENTIC_BIN` pointing to the release binary from `f136e91`. The driver checks that destroyed ships respawn with empty tanks.

These local samples used the same filesystem, hardware, seed and durability settings. All seven ended with zero queued batches, 100 losses and 700 PvP shots. The helm adds 200 orders and 1,900 steering results, including the last check for a lost target. It exercises the live clock, turn calculations, persistence and sensor feed. It keeps ships in range to make outcomes comparable. Moving targets, exit from range and changing orders are exercised separately in the flight tests and `node tests/maneuvers.mjs`.

| Run | Wall s | Server CPU s | Peak MiB | Written B | DB growth B | In B | Out B | Admission ms p50 / p95 / p99 / max | Shot to SDK upper bound ms p50 / p95 / p99 / max |
|---|---:|---:|---:|---:|---:|---:|---:|---|---|
| Base burst | 32.36 | 1.59 | 71.17 | 174,280,704 | 51,915,616 | 940,348 | 16,094,599 | 35.35 / 67.39 / 68.66 / 68.74 | 10.15 / 29.99 / 30.01 / 30.02 |
| Guns burst | 32.34 | 1.68 | 68.64 | 172,679,168 | 52,165,016 | 940,348 | 16,044,532 | 33.73 / 50.53 / 51.98 / 52.11 | 15.88 / 16.82 / 16.83 / 16.84 |
| Helm burst | 32.38 | 1.80 | 72.02 | 181,755,904 | 52,124,272 | 946,948 | 16,234,872 | 40.69 / 53.22 / 54.77 / 55.11 | 21.97 / 134.41 / 134.42 / 134.43 |
| Helm repeat | 32.34 | 1.83 | 71.99 | 182,837,248 | 51,495,904 | 946,948 | 16,361,458 | 36.02 / 55.55 / 57.56 / 58 | 19.54 / 102 / 102.01 / 102.01 |
| Base paced | 33.27 | 5.63 | 93.09 | 361,218,048 | 53,887,896 | 940,348 | 27,267,057 | 5.95 / 28.49 / 35.43 / 35.5 | 14.57 / 25.31 / 25.32 / 25.33 |
| Guns paced | 33.24 | 5.41 | 92.11 | 369,758,208 | 53,220,368 | 940,348 | 26,750,404 | 7.81 / 26.08 / 33.26 / 54.95 | 12.41 / 18.09 / 18.21 / 18.32 |
| Helm paced | 33.24 | 3.44 | 95.50 | 361,058,304 | 54,165,800 | 946,948 | 28,257,851 | 4.7 / 9.74 / 13.83 / 17.25 | 8.33 / 12.76 / 12.79 / 12.79 |

Results per second by activity. Each grouped activity has the listed rate.

| Activity | Base burst | Guns burst | Helm burst | Helm repeat | Base paced | Guns paced | Helm paced |
|---|---:|---:|---:|---:|---:|---:|---:|
| Maneuver | — | — | 6.18 | 6.18 | — | — | 6.02 |
| steer | — | — | 58.68 | 58.75 | — | — | 57.15 |
| Target | 9.21 | 9.21 | 9.2 | 9.21 | 8.96 | 8.96 | 8.96 |
| battleShot | 21.63 | 21.64 | 21.62 | 21.64 | 21.04 | 21.06 | 21.06 |
| weapon, Salvage | 3.03 | 3.03 | 3.03 | 3.03 | 2.95 | 2.95 | 2.95 |
| Undock, Dock | 269.51 | 269.67 | 269.37 | 269.69 | 262.15 | 262.36 | 262.36 |
| Fly | 481.48 | 481.78 | 481.24 | 481.81 | 468.34 | 468.71 | 468.71 |
| Gather | 478.45 | 478.75 | 478.21 | 478.78 | 465.39 | 465.76 | 465.76 |
| Deposit | 239.23 | 239.37 | 239.1 | 239.39 | 232.7 | 232.88 | 232.88 |
| Limit | 60.56 | 60.6 | 60.53 | 60.6 | 58.91 | 58.96 | 58.96 |
| Unload, Build, WaitForIndustry, Load | 30.28 | 30.3 | 30.27 | 30.3 | 29.46 | 29.48 | 29.48 |

Synchronized admission missed the 50 ms p95 goal on every build. With steering, shot delivery also reached 102–134 ms p95 in the two bursts. Target orders in those runs reached nearly identical upper bounds. To check whether the extra queued order alone explains this, run `node tests/mixed.mjs 10000 --delay-lock`. This prepends 200 clear-target orders in place of Face. One such run completed 700 shots and 100 losses with zero backlog in 32.35 s, 1.53 server CPU seconds, 69.16 MiB peak, 175,194,112 bytes written, 51,976,792 bytes of growth and 943,348 / 16,106,403 bytes in / out. Admission p95 was 53.65 ms and shot delivery p95 was 29.63 ms. Timing alone did not reproduce the slowdown in this sample. Profiling the steering and publication work during synchronized target acquisition remains open.

Pacing brought helm admission and shot delivery below 13 ms p95. These short samples cannot establish sustained capacity or monthly VPS, storage and transfer costs. The 24-hour workload, allocation and copying costs, browser rendering and larger moving engagements remain unmeasured.

### POI tactical movement experiment

Run on Linux with `cargo test --locked --release --lib poi_bench -- --ignored --nocapture`. This test-only driver uses World target orders, independent weapon clocks, damage, destruction and cloning. A POI wakes on its first valid target order. Only active POIs schedule motion updates. Undocked residents coast or accelerate toward an orbit around their chosen target. No battle IDs, team membership or automatic retaliation. The field sleeps when the last lock disappears. Roster setup is outside the timer and arrivals during combat are not modeled.

On a Core i5-12600K, five runs per case with the same 10,000 pilots in 100 Orgs. The small case has 200 combatants with 200 neutral bystanders at one POI and 9,600 pilots elsewhere. The larger cases use 5,000 independent duels, either spread across 50 POIs or sharing one. Orders arrive together or over three simulated seconds. CPU is median thread CPU time. Wall time is the median elapsed time from order submission through draining deadlines. Simulation duration ends at the last shot. Window costs are pooled wall times for nonempty 100 ms simulation windows, not network latencies.

| Active sites × residents | Orders | Movement | Sim s | CPU ms | Wall ms | Window p50/p95/p99/max ms |
|---|---|---|---:|---:|---:|---|
| 200 + 200 neutral | burst | 10 Hz | 9.25 | 0.421 | 0.421 | 0.003/0.016/0.032/0.046 |
| 50 × 200 | burst | 10 Hz | 9.25 | 25.597 | 25.663 | 0.156/0.761/2.977/4.103 |
| 50 × 200 | paced | 10 Hz | 12.249 | 22.112 | 22.164 | 0.211/0.246/0.266/0.289 |
| 1 × 10,000 | burst | cooldowns only | 9.25 | 9.972 | 9.999 | 2.004/3.586/3.796/3.863 |
| 1 × 10,000 | burst | 5 Hz | 9.25 | 17.375 | 17.419 | 0.165/2.208/3.566/3.817 |
| 1 × 10,000 | burst | 10 Hz | 9.25 | 25.331 | 25.390 | 0.166/0.780/2.736/3.969 |
| 1 × 10,000 | burst | approach, retry timers | 14.35 | 86.318 | 86.524 | 0.262/1.580/1.657/3.250 |
| 1 × 10,000 | burst | approach, range checks | 14.35 | 39.101 | 39.190 | 0.260/0.375/0.812/2.255 |
| 1 × 10,000 | paced | 10 Hz | 12.249 | 25.602 | 25.661 | 0.218/0.273/0.281/0.298 |
| 1 × 10,000 | paced | approach, range checks | 17.338 | 37.950 | 38.116 | 0.228/0.286/0.307/0.321 |

The 10 Hz close burst updated 900,000 positions, handled 10,000 target orders, resolved 35,000 shots and destroyed 5,000 ships. Close starts check the shot sequence fingerprint, shot count, losses and final shot time against the cooldown-only control. Approach starts outside 10 km and checks the same outcomes between retrying off-range fire timers and holding guns until movement brings the target into range. In the latter case the original timer phase is preserved. The small case issued 200 orders, fired 700 shots and produced 100 losses. The test process peaked at 20,800 KiB RSS across all cases. All deadlines drained.

There are zero sockets, subscribers, network bytes, DB writes and DB growth in this in-memory experiment. It does not measure persistence, recovery, visibility fan-out, collision detection, automatic target acquisition, client rendering or real-time backlog. Positions are sampled and only designated targets get distance checks. A crowded POI will need a separate cost model for nearby contacts. No production timers or durability settings changed.

## Convoy ambush and shared sensors (prototype)

Run on Linux from the repository root. Open `target/convoy.html` to compare four orders at the same instant in one recorded encounter. Replay samples are half a second apart and shot lines summarize that interval. The last sample is at 29.5 s.

```sh
cargo test --locked --release --lib convoy_bench -- --ignored --nocapture
node tests/convoy-replay.mjs
```

Each 200-ship encounter has 20 freighters crossing 12 km, 24 escorts, four scouts, 32 raiders and 120 civilian sensor participants. Only paired Orgs are hostile. Each uses 100 pilots. Motion runs at 10 Hz for 30 s, with synchronized sensor sweeps and target selection at 2 Hz. Pilot targets and weapon cooldowns use the in-memory World. The fixture scripts roles, movement, range gates, hostility and extraction. A crossing counts as a delivery without an inventory transaction.

| Orders across 50 encounters | Delivered / 1,000 | Escorts lost / 1,200 | Raiders destroyed / 1,600 | Damaging shots |
|---|---:|---:|---:|---:|
| Hold formation | 572 | 189 | 855 | 7,086 |
| Pursue nearest | 541 | 230 | 847 | 6,994 |
| Scouts 5.2 km ahead, pursue nearest | 533 | 213 | 768 | 6,556 |
| Scouts ahead, prioritize damaged targets and reserve volley damage | 565 | 225 | 942 | 6,965 |

The same 50 deterministic formations were used for each order. The seven-delivery difference between guarding and coordinating is small. More layouts and varying force ratios are needed before drawing balance conclusions.

Sensor control checks every live local pair. Grid examines intersecting 4 km cells and checks exact distance (9 km for scouts, 4 km otherwise). Shared also skips contacts and complete cells already seen by the same Org during this sweep. The fixture uses a 128-bit visibility mask per pilot, sufficient for these 100 Orgs. Every timed trial verifies outcomes, counts and a contact and shot fingerprint against the control.

Release on i5-12600K, one thread, coordinated orders. CPU and elapsed milliseconds from the median elapsed trial of three. Frame elapsed percentiles in ms pool all 900 steps, including movement-only frames.

| POIs × pilots | Sensors | CPU ms | Wall ms | p50 / p95 / p99 / max ms | Distance checks |
|---|---|---:|---:|---|---:|
| 50 × 200 | Pairs | 193.60 | 193.95 | 0.067 / 3.154 / 3.607 / 3.783 | 98,203,135 |
| 50 × 200 | Grid | 160.88 | 161.52 | 0.063 / 2.608 / 2.995 / 3.149 | 16,691,034 |
| 50 × 200 | Shared | 120.50 | 122.07 | 0.064 / 1.885 / 2.089 / 2.380 | 2,455,369 |
| 1 × 1,000 | Pairs | 59.58 | 60.12 | 0.005 / 1.116 / 1.191 / 1.258 | 48,911,207 |
| 1 × 1,000 | Grid | 22.54 | 22.76 | 0.005 / 0.415 / 0.455 / 0.518 | 4,265,662 |
| 1 × 1,000 | Shared | 15.31 | 15.45 | 0.005 / 0.260 / 0.300 / 0.315 | 1,312,394 |
| 1 × 10,000 | Pairs | 5619.57 | 5628.95 | 0.067 / 97.391 / 100.175 / 112.773 | 4,909,765,707 |
| 1 × 10,000 | Grid | 477.35 | 478.90 | 0.066 / 8.947 / 9.473 / 10.577 | 125,511,350 |
| 1 × 10,000 | Shared | 285.02 | 285.69 | 0.065 / 4.994 / 5.733 / 6.053 | 42,320,822 |

With all 10,000 ships at one POI the 50 ambush origins are spaced 8.5 km apart. Sensor ranges overlap and generate 294,193 contact changes compared with 13,274 at separate POIs. Hostility remains pairwise. Neither a single tightly packed melee nor unrestricted target choice was measured.

Peak test process RSS was 15,664 KiB. Setup and replay export are outside the timed comparisons. Zero sockets, subscribers, network bytes, database writes or database growth. The experiment runs as fast as possible and does not measure paced arrivals, live backlog, recovery, client latency or the cost of distributing movement and contact changes. No production scheduling or durability changes.

## Regional economy

Run on Linux with Node 24. Both release fixtures use SQLite with full synchronous commits. The regional workload advances simulation time between waves. The exchange test uses 100 live SDK connections, each subscribed to one Org and all public orders.

```sh
cargo build --release --features fleet-bench
node tests/regional.mjs
node tests/geography.mjs
node tests/exchange.mjs
node tests/exchange.mjs paced
cargo run --release --example regional
cargo run --release --example regional -- paced
```

### Consumption and replenishment benchmark

The commands above compare the release before galaxy-wide replenishment (`de52254`) with the new rules. These are per-metric medians of three runs per configuration on the same i5-12600K and filesystem, with seed 314159, full durability, 10,000 pilots and 100 Orgs. MB is decimal. Writes are process I/O counters and growth includes SQLite and its WAL. Some trials overlapped other local tests, so small timing differences are inconclusive.

The regional workload uses 8,000 systems and no connections or subscribers. It verifies 4,000 mining trips, 4,000 builds, 2,000 hauls, unchanged profits and zero backlog after restart. In the new build 40,000 iron leaves the ground, 20,000 is processed and 21,000 returns. The test sums every modified deposit and checks the specialty stocks independently. Recovery time advances through the payout.

The exchange uses 2,500 systems, 100 subscribed SDK connections and one reconnect. It verifies 5,000 fills, 5,000 builds and 10,000 loaded plates with zero backlog. This measures scheduling and delivery of trades before payouts mature. Payload is received SDK data excluding transport overhead. Rates below follow the three activities for each workload in the order listed.

| Workload | Rules | Wall s | CPU s | Peak MiB | Writes MB | Growth MB | Payload MB | Admission p95 / p99 ms | Activities per s |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Regional burst | Before | 3.963 | 2.69 | 48.6 | 1017.5 | 115.8 | — | 2.1 / 5.0 | 1009 / 1009 / 505 |
| Regional burst | After | 3.639 | 2.65 | 48.1 | 1010.9 | 113.1 | — | 3.6 / 5.8 | 1099 / 1099 / 550 |
| Regional paced | Before | 3.777 | 2.72 | 48.9 | 1038.6 | 115.0 | — | 4.3 / 6.6 | 1059 / 1059 / 530 |
| Regional paced | After | 3.519 | 2.57 | 48.4 | 1010.5 | 112.0 | — | 3.6 / 7.8 | 1137 / 1137 / 568 |
| Exchange burst | Before | 3.093 | 1.57 | 79.4 | 236.5 | 48.1 | 16.33 | 36.6 / 44.8 | 1617 / 1617 / 3234 |
| Exchange burst | After | 3.057 | 1.38 | 77.4 | 228.5 | 47.2 | 16.32 | 31.4 / 32.2 | 1636 / 1636 / 3271 |
| Exchange paced | Before | 3.768 | 1.98 | 77.5 | 284.1 | 47.2 | 16.02 | 53.3 / 89.0 | 1327 / 1327 / 2654 |
| Exchange paced | After | 3.756 | 1.95 | 76.3 | 302.5 | 47.7 | 16.05 | 28.1 / 62.1 | 1331 / 1331 / 2663 |

The new paced exchange p95 samples were 20.7–55.6 ms, with one of three above the 50 ms target. Two baseline paced runs also missed it. Median paced exchange writes increased about 6%, while median regional writes fell in both modes. These short runs do not measure 24-hour costs, peak traffic during mass payouts or VPS capacity. The payout path coalesces consumption by time window, updates at most 32 regional sites per material, and checkpoints only changed deposits. See [the rules](frontier.md#galaxy-wide-replenishment).

### Earlier measurements

Local reference run on Btrfs, seed 314159, 10,000 active pilots in 100 Orgs. Exchange baseline is commit 7553cde on the same machine and filesystem. Both releases delivered 5,000 player fills, 5,000 builds and 10,000 loaded plates with no pending queues. Each exchange run includes a reconnect, and verifies restart after the timed interval. MB is decimal. Memory is peak process RSS in MiB. Admission measures batch round trips for the exchange and synchronous grouped submissions for regional. Storage writes come from the server process I/O counters. Growth includes the database and WAL.

| Workload | Wall s | CPU s | MiB | Writes MB | Growth MB | SDK inbound MB | Admission p95 / p99 ms | Fills / builds per s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Exchange baseline burst | 3.05 | 1.35 | 98.9 | 278 | 68.3 | 10.31 | 78 / 80 | 1638 / 1638 |
| Exchange regional burst | 3.12 | 1.44 | 102.9 | 294 | 76.2 | 12.48 | 76 / 77 | 1605 / 1605 |
| Exchange baseline paced | 3.76 | 2.13 | 95.4 | 374 | 68.5 | 10.28 | 29 / 58 | 1329 / 1329 |
| Exchange regional paced | 3.78 | 2.06 | 100.0 | 346 | 73.3 | 12.30 | 59 / 90 | 1324 / 1324 |

Opening orders grew from 6 to 17 per regional station. At 100 subscribers the binary portion alone grew from 5.36 to 6.59 MB in the burst. Sharing initial service quantities through the chart removed about 9,900 redundant messages. The expanded item list and station books still cost about 20% extra inbound payload. Paced p99 rose in this pair. Another regional run measured 48 ms, so the tail remains variable. These numbers omit transport framing, client sends, startup chart distribution and end-to-end action start latency.

The historical regional fixture below had zero sockets and subscribers. See [the single-stack runs](#single-stack-economy) for current results. Ten pilots per system use 1,000 systems. Each group of four scanner miners sold 24 iron across two markets. Four manufacturers turned 20 iron into eight plates. Two haulers deliver four of those plates to Depot. It includes refueling, wear repairs, restart and checks every pilot for positive net cash and zero backlog.

| Regional | Wall s | CPU s | MiB | Writes MB | Growth MB | Admission p95 / p99 ms | Trips / builds / hauls per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| Burst | 3.60 | 1.96 | 40.9 | 915 | 186.7 | 7.8 / 12.3 | 1111 / 1111 / 556 |
| Paced | 2.77 | 1.71 | 40.8 | 914 | 185.1 | 1.8 / 3.0 | 1442 / 1442 / 721 |

Both runs produced 40,000 iron split into stacks of 36,000 and 4,000. Refining used 20,000 units. Miners retained 16,000. Per-pilot net credits were 27 for mining, two for production and three for hauling. This excludes the purchase cost of seeded scanners, initial working capital and any valuation of remaining inventory. The longest accelerated advance took 1.14 s in burst and 0.97 s paced. This fixture supplies starting orders and measures one trip. It does not establish sustainable prices, long-run inventory balance or capacity for continuous fleet traffic. The separate service test clears all opening orders and runs 100 resupply cycles with finite inputs, matching 3,200 credits of fuel spending to supplier income.

### Settlement gameplay

Use the regional and exchange commands above with the bundled settlement catalog. The previous regional rows and “Exchange regional” rows are the 72e95ba reference on the same local Linux machine and Btrfs filesystem. These are single observations with the same seed, inputs, durability, pilots and subscriptions.

| Workload | Wall s | CPU s | MiB | Writes MB | Growth MB | SDK inbound MB | Admission p95 / p99 ms | Activity per s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Regional burst | 4.06 | 2.96 | 51.3 | 1254 | 232.8 | 0 | 4.2 / 13.6 | 985 trips, 985 builds, 492 hauls |
| Regional paced | 4.24 | 3.07 | 51.4 | 1253 | 229.9 | 0 | 5.0 / 17.3 | 943 trips, 943 builds, 472 hauls |
| Exchange burst | 3.29 | 1.75 | 109.5 | 325 | 87.0 | 19.11 | 110 / 112 | 1521 fills, 1521 builds |
| Exchange paced | 3.77 | 2.38 | 105.4 | 382 | 84.7 | 18.94 | 62 / 90 | 1325 fills, 1325 builds |

The 10,000 regional pilots with zero subscribers mined 40,000 iron split into stacks of 34,394 and 5,606 in both runs. They used 20,000 units in production. Cash gains stayed at 27, two and three per miner, manufacturer and hauler. The longest accelerated advances were 1.24 and 1.32 seconds. The exchange runs with 10,000 pilots and 100 subscribed Org connections completed the same 5,000 player fills, 5,000 builds and 10,000 plates as the reference. All four ended with zero queued pilot actions. Future station reviews can remain scheduled.

Practice dates, wear, funding and production history add persistence and delivery costs. Omitting duplicate effective levels for protected skills reduced regional burst database growth from 294 to 233 MB in development. It barely changed exchange inbound payload (19.32 to 19.11 MB). Binary order updates were still 6.58 MB in the burst. The remaining growth includes pilot and public industry updates. Burst admission p99 rose from 77 to 112 ms. These short runs omit transport overhead, any sustained population of automated lines, broad civilian review bursts, long-term storage, VPS costs and actual action-start latency.

Run `node tests/workshops.mjs` against the release fleet fixture to exercise two connected Orgs sharing a rented line. It checks private accounts, idempotent retries, active jobs across restart, funded trading and service. Run `cargo test --all-features failed_automated_completion` for rollback during the transition between two batches. The [civilian demand fixture](economy.md#local-settlement-experiment) isolates stock pressure.

### Single-stack economy

These release runs used the same local Btrfs filesystem, seed 314159 and 10,000 pilots. The exchange fixture compares dcd8d56 and the simplified catalog with the same player orders and 100 subscribed Org connections. Regional books open with 13 orders instead of 17. Both versions cleared 5,000 player trades and 5,000 builds, loaded 10,000 plates and passed reconnect and restart checks with no pilot backlog.

| Workload | Wall s | CPU s | Peak MiB | Writes MB | Growth MB | SDK inbound MB | Admission p95 / p99 ms | Activity per s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Exchange reference burst | 3.14 | 1.64 | 110.5 | 320 | 85.1 | 19.18 | 71 / 72 | 1593 fills, 1593 builds |
| Exchange current burst | 3.13 | 1.79 | 109.6 | 305 | 83.5 | 18.47 | 75 / 75 | 1596 fills, 1596 builds |
| Exchange reference paced | 3.79 | 2.16 | 106.4 | 408 | 85.7 | 19.05 | 23 / 44 | 1318 fills, 1318 builds |
| Exchange current paced | 3.83 | 2.16 | 105.3 | 356 | 80.6 | 18.50 | 114 / 141 | 1306 fills, 1306 builds |
| Regional current burst | 3.58 | 2.65 | 45.9 | 1055 | 196.8 | 0 | 3.9 / 4.9 | 1118 trips, 1118 builds, 559 hauls |
| Regional current paced | 3.97 | 2.49 | 46.8 | 1062 | 197.5 | 0 | 2.9 / 5.0 | 1009 trips, 1009 builds, 504 hauls |

Paced admission varied. A repeat pair measured p99 of 114 ms for the reference and 123 ms for the current build. One additional current run measured 148 ms. Smaller books reduce delivery volume, but the admission tail still needs investigation. These measurements exclude transport framing and action-start latency.

The accelerated regional fixture has zero sockets. Miners sell five iron per trip and retain five. Both runs gathered 40,000 iron, consumed 20,000 in production and ended with 20,000 in circulation. Every pilot finished with an empty queue. Net cash per miner fell from 27 to 17 credits because the separate sale was removed. Manufacturers earned two and haulers earned three each. The changed sale count prevents a direct performance comparison with the earlier regional fixture.

## Dockable structures and local flight costs

Local release runs used the same machine, Btrfs filesystem, seed 314159, durable SQLite settings and 10,000 pilots across 100 Orgs. Run the [regional commands](#regional-economy) above. For the storage handoff run `AGENTIC_BIN=target/release/agentic-space node tests/storage.mjs --fleet --outpost`. It covers a direct flight, private storage, an Org pickup, a ship transfer, retry and restart.

The exchange workload used 100 subscribed SDK connections. Each run completed 5,000 fills, 5,000 builds and 10,000 loaded plates with no pilot backlog. The reference uses b96b390. The new chart sends positions once per layout. The geography test transferred 101,098 bytes once across two clients and a restart.

| Run | Wall s | CPU s | Peak MiB | Written MB | DB + WAL growth MB | Inbound MB | Admission p95 / p99 ms | Fills / builds per s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Reference burst | 3.13 | 1.79 | 109.6 | 305 | 83.5 | 18.47 | 75 / 75 | 1596 / 1596 |
| Current burst | 3.10 | 1.52 | 108.3 | 314 | 81.7 | 18.59 | 66 / 68 | 1615 / 1615 |
| Reference paced | 3.83 | 2.16 | 105.3 | 356 | 80.6 | 18.50 | 114 / 141 | 1306 / 1306 |
| Current paced | 3.75 | 2.26 | 104.8 | 412 | 81.5 | 18.40 | 39 / 63 | 1332 / 1332 |

Burst p95 exceeded 50 ms in both current trials. The other trial measured 104 / 105 ms burst and 35 / 93 ms paced. Paced writes were 396–412 MB, up from 356 MB in the reference, despite similar final database growth and payload. Commit grouping varies with delivery timing. The measurements do not isolate a cause. Transport framing, client sends, action-start latency and sustained VPS costs remain unmeasured.

The regional fixture expands the core to 7,999 of 8,000 systems to find 1,000 independent mining routes to adjacent beltless stations. It uses zero connections and subscribers. Service visits and jumps add real commands, so timing is specific to this route. Both runs verified 4,000 mining trips, 4,000 builds, 2,000 inter-system hauls, 40,000 ore gathered, 20,000 consumed and zero backlog after restart.

| Regional | Wall s | CPU s | Peak MiB | Written MB | Growth MB | Admission p95 / p99 ms | Trips / builds / hauls per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| Burst | 4.44 | 3.36 | 49.0 | 1397 | 197.1 | 3.4 / 7.2 | 902 / 902 / 451 |
| Paced | 4.92 | 3.50 | 49.4 | 1419 | 196.8 | 4.3 / 27.5 | 813 / 813 / 407 |

`node tests/fleet.mjs --storage --refuel` completed 10,000 starter trips with 100 subscribed connections, 10,000 deposits, 10,000 withdrawals, 10,000 sales and 10,000 separate fuel stops in 36.52 s with zero backlog. That is 274 of each activity per second, 821 flights and 548 gather cycles per second. Server CPU was 2.47 s, peak RSS 129.6 MiB, writes 416.3 MB, growth 127.4 MB, inbound payload 13.56 MB and admission p95 / p99 85 / 85 ms.

### Independent fuel depots

Local release comparison against `06149a3` on the same machine and filesystem. Build with `cargo build --locked --release --features fleet-bench --bin agentic-space --example regional`. Run `node tests/fleet.mjs --storage --refuel` with `SPREAD_MS=0` or `SPREAD_MS=1000`. Each trial uses the bundled seed, 10,000 active pilots, 100 subscribed player connections (one per Org) and a separate fixture controller. Times include queue admission and feed traffic. The paced harness checks that concurrent sensor changes are Org-only and counts synthetic market messages separately.

| Trial | Wall s | Server CPU s | Peak MiB | Written MB | Growth MB | Received MB | Admission p95 / p99 ms | Trips/s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Prior burst | 36.52 | 2.47 | 129.6 | 416.3 | 127.4 | 13.56 | 85 / 85 | 274 |
| Independent burst | 36.43 | 2.51 | 129.8 | 426.2 | 132.8 | 10.68 | 82 / 83 | 275 |
| Prior paced | 37.25 | 6.95 | 140.2 | 512.1 | 126.6 | 39.50 | 11 / 12 | 268 |
| Independent paced | 37.26 | 6.16 | 141.2 | 531.9 | 131.7 | 35.38 | 11 / 15 | 268 |

Each trip completed one deposit, withdrawal, sale and refuel, two mining cycles and three flights. The new burst sustained 549 mining cycles and 824 flights per second, paced 537 and 805. Each trial ended with 100,000 ore sold and zero backlog. All 100 subscribers saw the new depot drain from 30,000 to zero. Burst admission still missed the 50 ms p95 target. The independent stock ledger adds a durable row per active depot and publishes the latest balance per changed system per commit. Writes increased 2–4% and growth about 5 MB. Timing changes commit grouping, so these single trials cannot attribute the whole difference to the ledger.

The same regional fixture as above ran with no connections, subscribers or network traffic. Burst / paced elapsed was 4.46 / 5.02 s, CPU 3.40 / 3.69 s, peak RSS 48.6 / 48.8 MiB, writes 1,417 / 1,421 MB and growth 204.1 / 203.5 MB. Admission p95 and p99 were 4.3 and 21.3 ms burst, 5.6 and 19.9 ms paced. Trips, builds and hauls per second were 897, 897 and 449 burst, 797, 797 and 398 paced. Output, profit and zero backlog matched the prior fixture after restart.

The route and restart tests in [fuel logistics](frontier.md#fuel-logistics) cover player ownership and multi-system sales. The 10,000-pilot fixture measures a shared public pump. Sustained player-run distribution, client uploads, wire framing, action-start latency and 24-hour VPS costs remain unmeasured.

### Longer ranges and decimal fuel prices

Repeated the independent depot commands above on the same local release setup, seed, filesystem and hardware. The reference is the independent depot run before changing ranges. Each fleet trial used 10,000 active pilots with 100 player subscriptions over 100 connections and one fixture controller. Every pilot completed three flights, two gathering cycles and one each of deposit, withdrawal, sale and refuel. Each bought 50 units for one credit. All subscribers observed 2,500,000 units left in New Sol, 100,000 ore sold and zero backlog.

| Fleet | Wall s | Server CPU s | Peak MiB | Written MB | Growth MB | Received MB | Admission p95 / p99 ms | Trips/s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Burst | 36.45 | 2.60 | 131.4 | 424.6 | 132.2 | 10.71 | 83 / 84 | 274 |
| Paced | 37.25 | 6.99 | 141.0 | 523.0 | 132.0 | 34.54 | 17 / 29 | 268 |

Burst and paced rates were 823 and 805 flights/s, 549 and 537 cycles/s. Burst p95 remains above 50 ms. Paced CPU rose from 6.16 to 6.99 seconds, close to the earlier 6.95-second trial. The larger difference occurs during paced traffic, where admission p95 also rose from 11 to 17 ms before refueling began. Received bytes and writes fell slightly. These single runs cannot separate scheduling variation from the cost of the change. Fuel pricing adds integer arithmetic per purchase and decimal conversion at serialization boundaries without adding idle work or database rows.

The regional fixture with zero sockets or subscribers finished with zero backlog and the same ore totals. Burst / paced wall times were 4.67 / 4.84 s, CPU 3.52 / 3.64 s, peak RSS 48.7 / 48.8 MiB, writes 1,387 / 1,399 MB, growth 203.4 / 203.7 MB and admission p95 and p99 of 3.5 and 14.6 / 4.4 and 12.4 ms. Trips, builds and hauls per second were 857, 857 and 428 burst and 827, 827 and 413 paced. Lower local flight costs raised aggregate miner profit from 64,000 to 72,000 credits. Builder and hauler profits held at 8,000 and 4,000. The network and sustained capacity gaps above still apply.

## Dense coalition battle experiment

Run `cargo test --locked --release --lib melee_bench -- --ignored --nocapture` on Linux. Use `cargo test --locked --lib melee` for tracking, rollback, restart and subscriber reconnect checks.

This test-only ruleset puts two overlapping 5,000-ship coalitions at one POI. Each of 100 Orgs brings 56 fighters, 24 heavy ships, 10 tracking disruptors and 10 repair ships. Weapons use angular velocity, target signature, optimal range and falloff. A disruptor reduces tracking for one decision window. Logistics ships reserve repairs within their Org. Damage resolves simultaneously after repairs. Motion runs at 10 Hz and decisions at 2 Hz. A ship can retain its lock and samples up to 24 live opposing ships per decision, filtered by shared sensor coverage. This bounds work but can miss the best available target.

The per-Org doctrine controls wounded target priority, support hunting and the HP threshold for withdrawal. One side hunts support and withdraws at 35 HP, the other prefers nearby targets and fights to destruction. Withdrawal turns immediately outward and remains vulnerable until crossing 6 km. These orders are fixture inputs. The prototype has independent cooldowns and damage rules, with no live pilot settlement or SDK commands.

Each trial accelerates 30 seconds into 60 steps. Burst starts every weapon ready. Staggered starts spread initial cooldowns over 2.5 seconds. Every step replaces a full restart snapshot in SQLite WAL with synchronous FULL before publication. Offline has no subscribers. Full and compact each use 100 loopback WebSockets and verify 6,000 private messages. Full reuses the Org slice of the snapshot. Compact sends rounded meter positions, HP, status and target IDs, omitting velocity and cooldowns. Recovery always uses full precision. All three modes must reopen to identical final state for each start pattern.

Thread CPU excludes client reads and verification. Elapsed time includes both. Frame p50/p95/max includes motion, sensors, decisions, storage and delivery. No backlog at completion because each frame waits for all reads. The bench excludes setup, handshake, reconnect, live traffic pacing, TLS, external network latency, enemy contact feeds and SDK processing. Payload counts exclude framing. Disk counts include SQLite side files before close. Linux write accounting measures bytes charged to the test thread. Allocation counts and sustained growth remain unmeasured.

One release run per configuration on an i5-12600K. Peak process RSS including clients was 12264 KiB. The database and side files occupied 4,644,944 bytes in each case.

| Start | Feed | CPU ms | Wall ms | Frame p50/p95/max ms | Write bytes | Payload bytes |
|---|---|---:|---:|---:|---:|---:|
| Burst | Offline | 1274.87 | 1348.82 | 22.67/31.39/37.53 | 29,556,736 | 0 |
| Burst | Full | 1345.24 | 1450.38 | 25.60/31.68/39.58 | 30,425,088 | 22,830,000 |
| Burst | Compact | 1425.93 | 1593.38 | 27.02/40.62/59.94 | 29,868,032 | 4,830,000 |
| Staggered | Offline | 1300.29 | 1370.62 | 22.55/33.33/35.98 | 29,949,952 | 0 |
| Staggered | Full | 1276.65 | 1377.01 | 21.58/34.02/42.33 | 29,917,184 | 22,830,000 |
| Staggered | Compact | 1229.62 | 1341.22 | 21.97/31.37/34.64 | 30,490,624 | 4,830,000 |

Burst resolved 84,675 damaging shots, 15,165 disruptions and 157,897 HP repaired. The hunting side lost 585 ships and evacuated 2,252, leaving 2,163 on the field against 2,574. Staggered resolved 79,407 damaging shots, 14,060 disruptions and 148,191 HP repaired. The hunting side lost 465 and evacuated 2,001, leaving 2,534 against 2,067. Multiple orders change together, so these results cannot isolate the effect of retreat. Other builds ran concurrently on this desktop. Treat timing differences between feeds as noisy.

### Credit precision and shared snapshots

The server stores and transmits monetary amounts as integer hundredths. The market codec continues to use variable-length integers. The larger price values and wallet amounts slightly increase packet size. A public feed retains one shared snapshot on demand, with compressed bytes when compression saves space. Publication invalidates that snapshot. Reconnecting clients use replay when possible. Private snapshots are encoded directly from the Org's current values without keeping a second persistent copy.

Release comparison on the same local filesystem and hardware against `be6dc53`. Run `node tests/exchange.mjs` and add `paced` for staggered arrivals. Both versions used identical seeded resources, pilot counts, economic values in credits, 10,000 active pilots, 100 connections and 100 subscribers, including a reconnect. Each completed 5,000 trades and 5,000 builds, with no queued actions left. The harness also checks price improvement, cancellation, privacy and recovery.

| Exchange | Wall s | CPU s | Peak MiB | Written MB | Growth MB | Received MB | Admission p95 / p99 ms | Trades and builds per s, each |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Prior burst | 3.13 | 1.53 | 107.5 | 315.8 | 81.3 | 18.64 | 83 / 84 | 1,599 |
| Current burst | 3.15 | 1.39 | 105.1 | 330.4 | 83.8 | 18.94 | 70 / 71 | 1,590 |
| Prior paced | 3.78 | 2.13 | 105.6 | 408.2 | 82.5 | 18.39 | 33 / 46 | 1,324 |
| Current paced | 3.77 | 1.69 | 100.6 | 415.1 | 81.9 | 18.70 | 16 / 41 | 1,325 |

The exchange timer starts after initial subscriptions. It excludes most snapshot construction. Burst writes rose 4.6% and paced writes rose 1.7%. Final database growth changed by +2.5 and −0.6 MB respectively. Commit grouping and the number of feed updates varied. The timings are single observations and cannot isolate the cause of those changes.

The release snapshot benchmark runs with `cargo test --release --locked --features fleet-bench --bin agentic-space snapshot_fanout -- --ignored --nocapture`. Across five versions of a public feed with 100 stations and 50 orders each, zero subscribers required no encoding. With one subscriber, rebuilding took 1.693 ms and reuse took 1.571 ms. With 100 subscribers, rebuilding took 147.518 ms and reuse took 1.871 ms. The retained JSON and packed buffer capacity totaled 401,287 bytes for one version. This includes copying packed payloads per recipient and excludes sockets. Allocation counts, retained memory under subscriber churn, SDK CPU and transport framing remain unmeasured.

The storage and fuel trip used `node tests/fleet.mjs --storage --refuel` with burst and paced arrivals, 10,000 pilots, 100 subscribed SDK connections and a separate fixture controller. Both finished with zero backlog. Each 50-unit purchase now costs exactly 0.50 credits.

| Trip | Wall s | CPU s | Peak MiB | Written MB | Growth MB | Received MB | Admission p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| Prior burst | 36.45 | 2.60 | 131.4 | 424.6 | 132.2 | 10.71 | 83 / 84 |
| Current burst | 36.41 | 2.04 | 126.5 | 425.0 | 132.0 | 10.72 | 52 / 54 |
| Prior paced | 37.25 | 6.99 | 141.0 | 523.0 | 132.0 | 34.54 | 17 / 29 |
| Current paced | 37.25 | 3.94 | 138.5 | 520.9 | 132.3 | 34.74 | 4 / 8 |

Burst and paced runs respectively completed 275 and 268 trips per second, each with a refuel, deposit, withdrawal and sale. Flights reached 824 and 805 per second and gathering reached 549 and 537 cycles per second. Other local builds overlapped these single samples. Both workloads still missed the 50 ms burst admission p95 target. The sustained 24-hour VPS workload and cost remain unmeasured.

### Binary-only gameplay transport

Use the locked release build with `--features fleet-bench`. Run `node tests/exchange.mjs` and `node tests/exchange.mjs paced` for trade and production. For logistics run `node tests/fleet.mjs --storage --refuel` with `SPREAD_MS=0` and `SPREAD_MS=1000`. The baseline is the preceding credit precision run at `8747ad7` on the same local hardware and filesystem with the same seed, activity counts and connection pattern. Each workload has 10,000 active pilots and 100 subscribed Org connections. Logistics adds a control socket. All runs finished with zero pending actions. Payload is received WebSocket data excluding transport headers, initial connections and requests. Growth includes SQLite and its WAL.

| Workload | Arrivals | Wall s | Server CPU s | Peak MiB | Written MB | Growth MB | Payload MB | Admission p95 / p99 ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Exchange | Burst | 3.09 | 1.44 | 77.4 | 254.3 | 50.1 | 15.03 | 29.5 / 32.1 |
| Exchange | Paced | 3.76 | 1.53 | 75.5 | 319.5 | 49.7 | 14.78 | 12.0 / 34.6 |
| Logistics | Burst | 36.41 | 1.97 | 85.7 | 232.3 | 66.9 | 7.58 | 70.1 / 72.6 |
| Logistics | Paced | 37.25 | 4.53 | 95.6 | 338.0 | 67.1 | 26.82 | 4.4 / 5.1 |

Exchange completed 5,000 trades and 5,000 builds, or 1,616 and 1,331 per second for each activity in burst and paced runs respectively. Logistics completed 275 and 268 trips per second with one refuel, deposit, withdrawal and sale per trip, 824 and 805 flights per second and 549 and 537 gather cycles per second. Its 100 synthetic price changes reached all subscribers at 2.7 / 4.4 ms and 2.5 / 3.3 ms p95 / p99. The 50 ms admission p95 target was missed for burst logistics.

The first binary experiment compressed private records separately. Burst exchange traffic grew to 25.75 MB. Grouping pending updates within one Org restored compression across repeated fields. Streaming the typed result directly into the event and reusing the same fields in the private feed reduced CPU in an intermediate comparison from 2.27 to 1.97 s for burst logistics and from 6.05 to 4.53 s for paced logistics. Relative to the original mixed protocol, paced logistics still used 0.59 s more server CPU. Database growth fell about 40% for exchange and 49% for logistics. Each measurement is a single sample. Other builds and tests overlapped parts of the runs. The measurements do not isolate scheduling effects, SDK CPU, allocations, network framing or sustained VPS costs.

The same five-version snapshot benchmark above retained a 30,316-byte shared frame. With no clients it encoded no snapshots. Rebuilding versus reusing the frame took 0.624 / 0.392 ms for one subscriber and 41.909 / 0.648 ms for 100. This measures snapshot assembly, compression and per-recipient buffer copies. It excludes socket writes and the cost of producing the underlying feed values.

Separate checks covered the ordinary socket and optional market grouping. With `node tests/load.mjs 100`, 100 command connections and one observer received 80,000 events on the observer stream and delivered 100,000 ore. The run took 39.23 s and 0.79 server CPU seconds with 85.7 MiB peak RSS. Admission p95 was 58.0 ms. With `AGENTIC_BATCH_BOOKS=1 node tests/exchange.mjs`, replay, market reconstruction and recovery passed with admission p95 / p99 of 50.7 / 71.8 ms. Both checks missed the admission target.

### Shared world login

Build with `cargo build --release --locked --bin agentic-space`. Run `node tests/shared.mjs` for the two-player settlement race and `node tests/shared-login.mjs` for login cost. The race stops the server after both admissions, rotates one key, rejects the old key and retries both requests. The winner earned 20 credits and the other retained ten ore. The release server after restart used 0.02 CPU seconds over 32.50 seconds with 11.77 MiB peak RSS.

The login test creates separate fresh saves with 100 accounts and one idle pilot each. One warm-up session primes the shared SDK chart cache before 100 subscribing connections open from a separate Node process on the same Linux host. Each session verifies exactly one owned pilot and zero pending actions. Timings include the SDK processing the initial snapshot.

| Arrivals | Elapsed ms | Sessions/s | Server CPU s | Peak MiB | Login p95 / p99 ms | Received bytes | Written bytes | DB + WAL growth |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Burst | 91.49 | 1,093 | 0.02 | 14.81 | 74.34 / 74.85 | 176,490 | 0 | 0 |
| Over one second | 992.10 | 101 | 0.02 | 13.63 | 2.71 / 4.65 | 176,490 | 0 | 0 |

These single samples exclude creation, cold chart downloads, requests, framing, TLS, client CPU and remote network costs. CPU resolution is one scheduler tick. A separate exploratory burst with a cold SDK cache received 8,497,290 bytes. Staggered clients in one process reuse the first chart, so the comparison above primes both runs. Login timing measures a different operation from durable gameplay admission. Sustained activity, independent cold clients and VPS costs remain unverified.

### Autonomous trading partners

Run from the repository root with the bundled data, Linux and Node 24. Each invocation creates a fresh shared SQLite save with two active pilots, two Orgs and two subscribed connections. The server uses the ordinary durable queue and exchange. No balances, timers or inventories are edited in the save.

```sh
cargo build --locked --release --bin agentic-space
node tests/partners.mjs 2
cargo build --locked --release --features fleet-bench --bin agentic-space
AGENTIC_BENCH_RATE=100 node tests/partners.mjs 12 --always-mine
AGENTIC_BENCH_RATE=100 node tests/partners.mjs 12
AGENTIC_BENCH_RATE=100 node tests/partners.mjs 30
```

The benchmark build accepts an integer clock multiplier from 1 to 1,000. It scales simulation time and server wake delays. Use disposable saves. Keep this variable unset for real-time performance runs. Accelerated runs measure controller decisions and settlement across many station reviews. Changing the wall time between commands can change which bids are available. Use real-time tests for capacity planning.

Both controllers start together. With the same release binary, seed, filesystem and recipe inputs, the first policy always takes a mining trip. The second checks for sufficient stored ore first. Both alternate producing and buying three parts. The test reconciles ore gathered against ore sold, consumed and stored, verifies private balances and public trades, checks production fees against wallet totals and requires zero unfinished actions or open orders.

| Rate and rounds | Wall s | CPU s | Peak MiB | Writes MB | DB + WAL growth MB | Received MB | Admission p95 / p99 ms | Trips / trades / builds per wall second |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1× 2 reuse stock | 94.32 | 0.07 | 12.00 | 5.87 | 1.65 | 0.209 | 3.16 / 3.16 | 0.042 / 0.064 / 0.064 |
| 100× 12 always mine | 5.26 | 0.43 | 13.24 | 40.24 | 8.96 | 0.389 | 4.50 / 7.04 | 4.56 / 3.99 / 6.84 |
| 100× 12 reuse stock | 4.27 | 0.31 | 13.20 | 35.15 | 8.08 | 0.348 | 4.98 / 6.51 | 3.74 / 4.45 / 8.43 |
| 100× 30 reuse stock | 10.88 | 0.64 | 13.08 | 80.68 | 17.47 | 0.639 | 4.50 / 5.12 | 3.77 / 4.59 / 8.27 |

New Sol bought its opening 30 ore in three rounds. A policy that required a current bid before departure then stopped. Funding later batches with saved proceeds let both controllers keep operating. The two 12-round policies completed the same 36 builds. Reusing stock reduced trips from 24 to 16, fuel consumed from 960 to 640 and leftover ore from 75 to 5. The shorter run sold ten fewer ore to the station and ended with 29 credits across both wallets compared with 39. The 30-round run finished 41 trips, 50 fills and 90 builds. Both pilots ended with 45 plates and 45 parts apiece. These finished goods accumulated in private accounts. There is no evidence yet of sustainable final demand.

Each row is one local sample. Server measurements begin after bind and include the two initial subscriptions. Received bytes cover WebSocket payloads including charts, excluding transport framing and client requests. Writes come from Linux process I/O counters. Client CPU, network overhead, long-run storage retention, operating costs and mixed-load capacity remain unmeasured here.

### Civilian purchases of finished goods

Build with `cargo build --locked --release --features fleet-bench --bin agentic-space`. Run `AGENTIC_BENCH_RATE=100 node tests/civilian.mjs 4` and repeat with 30 rounds. For comparison, point `AGENTIC_BIN` at a separate release build of commit `0870432` with the same features and append `--baseline` to the four-round command. Use separate target directories when building from two checkouts.

Two subscribed Orgs each start one active pilot in the same default seeded world. They depart together, alternate trading roles and finally list all finished goods. The script waits for station reviews to stop and checks public and private balances after reopening the save. The public ledger reconciles opening treasury, taxes, sales, issuance, price improvements, reserved purchases and remaining funds. Unfilled goods count as escrow. The separate storage fault test aborts a purchase during the SQLite write and verifies both installments after recovery.

| Release and rounds | Wall s | CPU s | Peak MiB | Writes MB | DB + WAL growth MB | Received MB | Admission p95 / p99 ms | Trips / trades / builds per wall second |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Previous 4 | 1.92 | 0.13 | 12.86 | 11.10 | 3.29 | 0.246 | 4.30 / 4.93 | 4.17 / 5.74 / 6.26 |
| Current 4 | 7.86 | 0.17 | 13.01 | 15.03 | 3.83 | 0.257 | 4.65 / 4.72 | 1.02 / 3.18 / 1.53 |
| Current 30 | 39.97 | 0.62 | 13.21 | 95.04 | 17.48 | 0.689 | 4.32 / 9.52 | 0.98 / 2.65 / 2.25 |

The four-round runs both completed eight trips and twelve player builds. The previous server stopped after one additional project and left 23 of 24 finished goods in escrow. The current server continued reviews until all 24 sold. The settlement phase consumed 63 parts and eight plates across all sources and completed eight projects. Total trades increased from 11 to 25. The extra simulation time, 0.04 CPU seconds and 3.93 MB of writes include these additional reviews, fills and production. Both queues drained in every run.

After 30 rounds the two pilots offered 90 plates and 90 parts. All sold for a combined 1,156 credits. The station completed ten more projects and consumed 363 parts and ten construction plates during settlement. These totals include opening inventory and local manufacturing. Converting plates into parts counts separately from consuming parts. The district issued 1,041.80 credits across the run and finished with 13.60 spendable credits. The test demonstrates clearance of one production backlog. Repeated replenishment, fuel supply and long-term solvency remain open.

These are single samples on one local host and filesystem with a 100× simulation clock. Each timed interval includes initial subscriptions and excludes restart verification. Byte counts cover incoming SDK payloads. Server CPU excludes clients. Network overhead, storage retention and monthly VPS costs remain unmeasured. Admission timings from accelerated runs do not prove real-time capacity.

### Repeated station funding

Run `AGENTIC_BENCH_RATE=400 node tests/civilian.mjs 4 20` against the locked release fleet benchmark build. The second count repeats production and settlement in the same world. Compare with the same script and a binary from 5f282f5 using `AGENTIC_BIN` and `--baseline`. Both release runs used the same two concurrent Org sessions and starter pilots, identical seed and filesystem, and an eight-credit plate ask. This replaces the twelve-credit example price in the historical comparison above. Use `--premium` to exercise that higher price. The test reports unsold offers as failures.

| Build | Wall s | CPU s | Peak MiB | Writes MB | Growth MB | Received MB | Admission p95 / p99 ms | Trips / trades / builds per wall second |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 5f282f5 | 28.49 | 2.82 | 13.92 | 291.86 | 19.79 | 1.81 | 8.44 / 12.18 | 5.62 / 15.06 / 8.42 |
| Carry partial work | 25.90 | 2.70 | 14.11 | 282.87 | 19.94 | 1.87 | 7.83 / 10.76 | 6.18 / 15.56 / 9.27 |

Both drained 160 trips, four refuels and 240 player builds with zero pending actions. The previous station stopped at 40 projects. Carrying completed service work between reviews produced 77. The new station paid 4,660.80 credits, held 241 for open orders and retained 203.20 spendable credits after issuing 4,615. Price improvements returned 1,105.20. Extra ledger fields and changed review timing coincided with 3.5% more SDK payload and 0.7% more database growth. These single samples include initial sync and exclude restart verification, framing, client CPU and hosting costs. They measure accelerated decisions, not sustained real-time capacity.

At a four-credit shortage bid the paced ore test accumulated 6,465 ore because construction also consumed plates needed for parts production. At three credits the same 1,440 deliveries of five left zero circulating ore. The tenfold glut still accumulated 33,185 ore. The repeated test relies on civilian issuance and does not demonstrate a closed economy or sustained fuel availability.

### Immediate queue visibility in shared worlds

A second client needs to see pending orders before the first action completes. Each new submission prepares the resulting pilot state inside the durability transaction, reusing the previous encoding when the views match. The server publishes that value to the owning Org after commit, using the existing shared delta and reconnect cache. No queue contents are added to every pilot snapshot. The viewer requests queue details only for the selected pilot when needed. Rejected submissions, rolled-back commits and retries produce no new admission update. See `shared_admission_publishes_only_new_committed_orders` and `node tests/bridge.mjs`.

Compared 2d8b92b and the new feed on the same Linux host and filesystem. Build each checkout with `cargo build --release --locked --features fleet-bench --bin agentic-space` using distinct build directories. Run the matching checkout's `node tests/fleet.mjs` and `SPREAD_MS=1000 node tests/fleet.mjs` with `AGENTIC_BIN` pointing at its release binary. The current harness also verifies one authorized queue update per pilot. Each fresh seeded save runs 100 subscribed Org connections, 100 pilots per Org and a separate fixture control socket. The clients verify cached local reads, privacy, replay and snapshot recovery.

Each run completed 10,000 undocks, 20,000 flights, 20,000 gather cycles, 10,000 docks and 10,000 sales. All delivered 100,000 ore with zero pilot backlog. Approximate rates for each 10,000 completions were 308/s synchronized and 301/s paced. Times and payloads start after login. Writes count server process write bytes and growth counts database plus WAL. Latencies are p50/p95/p99 in milliseconds for queue acknowledgment and for public price delivery respectively.

| Schedule and build | Wall s | CPU s | Peak MiB | Writes B | Growth B | Received B | Admission ms | Price ms |
|---|---:|---:|---:|---:|---:|---:|---|---|
| Burst before | 32.441 | 1.07 | 63.96 | 109850624 | 47183944 | 5064185 | 39.29/84.93/85.76 | 0.70/1.82/2.40 |
| Burst current | 32.438 | 1.00 | 65.05 | 110141440 | 47109832 | 5160891 | 35.80/55.63/57.40 | 0.56/1.43/1.98 |
| Paced before | 33.252 | 3.02 | 90.77 | 171286528 | 47141256 | 18444709 | 2.17/2.58/2.91 | 0.61/1.39/2.18 |
| Paced current | 33.259 | 3.87 | 91.63 | 175808512 | 47292784 | 18371987 | 7.21/9.30/10.92 | 0.97/4.44/8.32 |
| Paced repeat before | 33.254 | 3.79 | 88.54 | 174698496 | 47260232 | 18309161 | 6.36/8.91/9.46 | 1.12/5.20/9.32 |
| Paced repeat current | 33.250 | 3.99 | 91.54 | 174698496 | 47379280 | 18479917 | 6.83/9.84/11.21 | 0.80/2.48/6.29 |

The first runs overlapped other local builds or tests. Repeating the paced pair in reverse order without concurrent builds reduced the observed CPU difference from 0.85 to 0.20 seconds. Admission p95 still increased by 0.93 ms. Paced price delivery also overlaps pilot movement and variable station updates. The lower paced total payload does not imply free queue updates. Payload during paced admission rose from 100632 to 191835 bytes. For three additional paired `--admission-only` runs per schedule, median p95 rose from 50.02 to 58.98 ms synchronized and from 8.02 to 9.37 ms paced. Median CPU for paced admission rose from 0.24 to 0.39 seconds. Extra state encoding and Org notifications buy immediate visibility across independent tools.

These measurements exclude client CPU, transport framing, TLS, per-allocation costs and the additional subscriptions when players run a viewer and a controller together. The benchmark uses one subscribed SDK connection per player. Sustained mixed workloads, remote latency, storage retention and VPS costs remain open.

### Shared desktop connection

The Linux client opens an authenticated upstream WebSocket for the first authorized viewer or controller. The last local disconnect closes it. The bridge forwards each feed packet through a bounded broadcast queue. It keeps the two encoded snapshots and up to 128 later packets or 1 MiB of patches, whichever limit comes first. Local SDKs apply those patches before reporting fresh state. After the bound is exceeded the next join requests two new snapshots over the existing link. The server preserves live feed cursors for everyone else. A lagging tool must reconnect. The immutable chart can survive an upstream disconnect only with a matching version confirmed by the server. Private replay data and pending replies belong to one authenticated connection.

The desktop handshake opts into tagged replies. The server processes requests sequentially. The client routes each reply to the original caller, keeping the reply slot even after that caller disconnects. No order is automatically resubmitted by the bridge. If a reply is lost, retry with the same request ID and payload. Local viewer credentials permit inspection only. A rejected account key closes access to all local views. Restart the desktop client with the replacement key.

Build both revisions separately with `tools/package-linux.sh`. From this checkout run `AGENTIC_BIN=/path/to/8a94451/LatentSpace node tests/multiplex.mjs --baseline` and `node tests/multiplex.mjs` in pairs. The test counts traffic with a local TCP relay between the desktop process and server, including WebSocket upgrades, data and control frames. The first viewer receives the chart. Eight tools in a separate Node process share that process's immutable chart cache. They submit eight distinct requests at once alongside a viewer inspection. After an intentional failed sale pauses the empty pilot, a tool joins and another exits. The test adds 132 orders one at a time, awaiting delivery each time. A late join then requires snapshot refresh. Ten local subscribers recover from a severed upstream connection. One retry and one new submission leave exactly 141 queued orders, a deliberate backlog. Closing all subscribers releases the link. A separate unmeasured restart rotates the credential and checks that both local views discard private data.

Medians of three paired Linux release runs on the same filesystem with one Org and one pilot follow. Measurements include the forced disconnect and reconnect. CPU and high-water RSS cover process startup through idle teardown. Growth covers the database and WAL. Latencies are request to acknowledgment in milliseconds.

| Metric | 8a94451 | Shared link |
|---|---:|---:|
| Server connections after recovery | 10 | 1 |
| Inbound bytes at desktop | 250899 | 113205 |
| Outbound bytes from desktop | 10741 | 5686 |
| Inbound bytes for first eight tool joins | 15784 | 0 |
| Elapsed seconds | 3.608 | 0.683 |
| Server CPU seconds | 0.18 | 0.07 |
| Desktop CPU seconds | 0.09 | 0.04 |
| Server peak MiB | 43.75 | 43.34 |
| Desktop peak MiB | 37.33 | 37.56 |
| Server write bytes | 12144640 | 12996608 |
| Database growth bytes | 2851072 | 2974672 |
| Burst p50 / p95 / p99 | 5.10 / 5.27 / 5.27 | 6.51 / 10.14 / 10.14 |
| Paced p50 / p95 / p99 | 6.69 / 41.85 / 42.58 | 1.33 / 2.49 / 3.60 |

The shared link handles the burst in order, reducing opportunities for the server to group simultaneous admissions in one durable transaction. Burst latency and database writes increased. Disabling TCP buffering for local WebSocket traffic removed frequent delays around 40 ms in the paced case. The burst sample has only eight requests. This test excludes rendering, SDK process CPU, local WebSocket payloads, per-allocation counts, remote latency, TLS and sustained VPS costs. It measures client fanout independently of the 10,000-pilot server workload.

### Shared sensor readings and fleet timer grouping

After a commit, movement and destruction invalidate the affected systems' contact lists. Mining and combat can refresh the reading while retaining the encoded contacts. A system tracks how many undocked pilots each Org has present. The last departure sends a lost-contact update. Each refresh encodes at most two observation bodies, one for Orgs that surveyed the system and one for the rest. Each Org keeps its own version and replay history. The SDK still receives complete readings and keeps its own last observation when out of range.

Axum 0.8 accepts shared byte buffers for single-frame sends, including chart downloads, cached public snapshots and desktop relay traffic. Batching, compression, per-Org envelopes and socket I/O still move bytes. The initial 128 KiB read buffer raised RSS at login from 30.8 to 43.4 MiB across 100 clients. Starting with 8 KiB brought that to 30.2 MiB. The command limit remains 64 KiB.

Run `cargo test --release --locked --features fleet-bench --lib --bin agentic-space fanout -- --ignored --nocapture`. In a local sample, 1,000 resource refreshes took 0.146, 2.531 and 5.587 ms with zero, one and 100 present Orgs respectively, each with 100 undocked pilots. The contact buffer retained 1,024 bytes per occupied test system and nothing when empty. The separate five-version public snapshot test at 100 recipients took 41.101 ms rebuilding and 0.399 ms sharing, with a 30,316-byte encoded frame. These measurements exclude sockets and SDK work.

Build `6843c57` and the feature branch with `cargo build --release --locked --features fleet-bench --bin agentic-space`. Run `node tests/fleet.mjs` and `SPREAD_MS=1000 node tests/fleet.mjs` against each binary using `AGENTIC_BIN`. The seeded workload on one Linux host and filesystem used 10,000 active pilots, 100 subscribed Org connections and a separate control socket. Each run delivered 100,000 ore with zero pending actions and verified isolation, local reads, replay and fresh snapshots. Admission and synthetic price delivery show p95 / p99 in milliseconds. Payload counts bytes received after login. Writes are Linux process writes and growth includes the WAL.

| Build and arrivals | Wall s | Server CPU s | Peak MiB | Written MB | Growth MB | Payload MB | Admission ms | Price ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Base burst | 32.454 | 1.09 | 65.0 | 107.46 | 46.52 | 5.16 | 41.86 / 44.19 | 3.02 / 4.37 |
| Base paced | 33.258 | 4.42 | 89.5 | 171.98 | 46.73 | 18.56 | 8.27 / 9.94 | 3.64 / 5.79 |
| 4 ms burst | 32.455 | 0.93 | 68.2 | 108.40 | 46.25 | 5.17 | 46.84 / 48.14 | 1.51 / 2.42 |
| 4 ms paced | 33.262 | 2.57 | 89.6 | 172.82 | 46.92 | 18.08 | 8.22 / 17.80 | 2.28 / 4.77 |
| 16 ms burst | 32.484 | 1.14 | 68.1 | 107.74 | 46.33 | 5.15 | 35.85 / 37.38 | 1.67 / 2.47 |
| 16 ms paced | 33.248 | 3.75 | 86.0 | 161.45 | 47.89 | 15.66 | 8.98 / 9.36 | 4.24 / 8.50 |
| 16 ms paced repeat | 33.255 | 3.72 | 86.8 | 161.06 | 48.02 | 15.95 | 8.50 / 9.09 | 3.64 / 5.69 |

For shared worlds running at real speed the server rounds the next timer wake up to a 16 ms boundary. This adds at most 15 ms of intentional waiting. Commands can interrupt sleep and still settle due actions immediately. The scheduler retains each original simulation time, receipt and commit guarantee. Local and accelerated worlds keep their previous timing.

Burst and paced runs completed about 308 and 301 trips per second respectively, each containing one undock, two flights, two gather cycles, one dock and one sale. This gives about 616 and 602 flights per second and the same rates for gathering. With the 16 ms window, burst CPU and peak memory rose slightly. Paced writes fell 6% and received payload fell 16% while database growth increased 2.5%. The 4 ms sample used less paced CPU but did little to reduce disk and network traffic. The 16 ms window prioritizes those costs while keeping command p95 below 50 ms in both tests.

These are single samples with variable scheduling. Other builds or tests overlapped parts of the runs. A separate `node tests/mixed.mjs 500 --battle` check recorded 700 shots and 678 other results during combat, with zero backlog. The largest per-activity p99 upper bound from scheduled time to SDK delivery was 45.18 ms. This does not establish sustained capacity. Heap allocation counts, TLS and transport framing, remote latency, SDK processing cost and 24-hour VPS expenses remain unmeasured.

### Comparing shared timer intervals

On top of `f9b3f75`, build once with `cargo build --release --locked --features fleet-bench --bin agentic-space`. For each interval run the following with `ms` set to 16, 50 or 100. Only benchmark builds accept the override.

```sh
AGENTIC_BENCH_CADENCE_MS=$ms SPREAD_MS=1000 node tests/fleet.mjs
AGENTIC_BENCH_CADENCE_MS=$ms SPREAD_MS=0 node tests/fleet.mjs
AGENTIC_BENCH_CADENCE_MS=$ms node tests/mixed.mjs 500 --battle
```

The fleet runs used the same Linux host, filesystem and release binary. Each had 100 subscribed Orgs, 10,000 active pilots and a control connection. The first paced series ran in ascending interval order, followed by bursts in descending order. All delivered 100,000 ore with zero backlog and passed the privacy, replay and snapshot checks. Payload is received application data after login. Writes are process write bytes and growth includes the WAL. Admission measures command acknowledgment, which can interrupt timer sleep.

| Interval and arrivals | Wall s | CPU s | Peak MiB | Written MB | Growth MB | Payload MB | Admission p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| 16 ms paced | 33.256 | 2.17 | 84.5 | 158.67 | 48.25 | 14.89 | 7.47 / 8.82 |
| 50 ms paced | 33.269 | 2.03 | 71.3 | 129.46 | 42.62 | 9.02 | 3.08 / 3.22 |
| 100 ms paced | 33.322 | 1.62 | 68.5 | 124.37 | 43.45 | 7.57 | 7.99 / 8.60 |
| 100 ms burst | 32.485 | 0.90 | 67.1 | 107.66 | 46.42 | 5.01 | 35.67 / 36.37 |
| 50 ms burst | 32.532 | 1.20 | 67.5 | 107.43 | 46.10 | 5.13 | 44.86 / 45.76 |
| 16 ms burst | 32.464 | 1.33 | 67.7 | 108.02 | 46.25 | 5.17 | 51.15 / 53.10 |
| 50 ms paced repeat | 33.289 | 3.16 | 77.8 | 142.03 | 49.85 | 11.21 | 8.15 / 8.92 |
| 16 ms paced repeat | 33.270 | 3.29 | 84.7 | 158.82 | 48.08 | 15.72 | 3.73 / 4.28 |

At 50 ms, paced payload fell 29–39% and writes fell 11–18% relative to 16 ms. CPU varied substantially between runs and database growth moved in both directions. Burst traffic saw little change in writes or payload. The 16 ms burst missed the 50 ms admission target. These samples cannot establish a reliable difference in admission latency. Across intervals, paced runs averaged about 300 trips/s and bursts about 308 trips/s. Each trip includes one undock, one dock, one sale, two flights and two gather cycles.

In separate 500-pilot mixed runs with five subscribers, the largest per-activity p99 upper bound from scheduled time to SDK delivery was 33.44 ms at 16 ms, 82.32 ms at 50 ms and 98.47 ms at 100 ms. Clock uncertainty was 4.2–5.3 ms. Each run had 700 shots, 100 losses, at least 668 civilian results during combat and zero backlog. These timings include processing and delivery. They do not isolate commit-to-subscriber latency.

The real-time shared server now uses 50 ms. It captures most of the measured savings while limiting intentional waiting to 49 ms. At 100 ms the timer alone can consume 99 ms of the 100 ms action-start budget. Queued actions retain their original simulation deadlines. Local and accelerated worlds are unchanged. These short local runs exclude remote transport overhead, allocation counts and sustained VPS costs.

### Fleet delivery bandwidth at 80651b1

Run `WAVES=1 SPREAD_MS=1000 node tests/soak.mjs 10000` and repeat with `SPREAD_MS=0`. Set `AGENTIC_BIN` to each release binary built with `--features fleet-bench`. Parent c2f7862 and relative delivery used the same workstation, filesystem, plans, 100 Orgs, 100 subscribers and 10,000 pilots. Other tests and a long-running parent soak shared this host. Treat single-wave timing differences as noisy. All four runs completed identical action counts, drained the queue and verified 10,000 receipts after restart.

| Run | Wall s | CPU s | Peak MiB | Process writes B | DB + WAL growth B | In B | Out B | Receipt p95 / p99 ms | Backlog |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Paced parent | 81.52 | 12.58 | 111.7 | 858775552 | 97180440 | 2413626 | 90631013 | 19.91 / 26.58 | 0 |
| Paced relative | 81.51 | 9.86 | 118.4 | 867282944 | 96946440 | 2413626 | 30211954 | 19.27 / 25.48 | 0 |
| Burst parent | 80.66 | 4.77 | 110.8 | 650903552 | 99090672 | 2413626 | 75690752 | 83.45 / 84.83 | 0 |
| Burst relative | 80.64 | 5.19 | 115.9 | 652828672 | 99201768 | 2413626 | 27216023 | 81.51 / 82.92 | 0 |

Each activity cell gives completions per second and the p95 and p99 upper bounds in milliseconds from due time to SDK delivery.

| Activity | Paced parent | Paced relative | Burst parent | Burst relative |
|---|---:|---:|---:|---:|
| Limit | 49.07 / 58.27 / 77.41 | 49.07 / 57.31 / 70.86 | 49.59 / 86.22 / 100.25 | 49.61 / 501.37 / 531.98 |
| Build | 49.07 / 60.15 / 78.31 | 49.07 / 59.82 / 78.44 | 49.59 / 79.01 / 93.39 | 49.61 / 311.85 / 337.28 |
| Undock | 440.59 / 59.37 / 68.51 | 440.62 / 59.92 / 75.93 | 445.29 / 84.57 / 93.52 | 445.41 / 105.11 / 124.96 |
| WaitForIndustry | 49.07 / 57.8 / 81.4 | 49.07 / 59.65 / 155.6 | 49.59 / 106.5 / 355.48 | 49.61 / 86.21 / 138.66 |
| Fly | 661.4 / 65.21 / 89.78 | 661.44 / 71.18 / 169.78 | 668.45 / 135.42 / 143.73 | 668.63 / 131.81 / 255.03 |
| Jump | 2.06 / 54.56 / 70.76 | 2.06 / 56.07 / 67.82 | 2.08 / 109.1 / 110.07 | 2.08 / 88.06 / 90.32 |
| Gather | 437.5 / 64.53 / 75.71 | 437.53 / 57.97 / 71.07 | 442.16 / 113.33 / 116.94 | 442.28 / 306.23 / 332.91 |
| Target | 1.03 / 48.05 / 79.8 | 1.03 / 50.7 / 70.18 | 1.04 / 42.22 / 45.78 | 1.04 / 57.64 / 58.44 |
| weapon | 1.03 / 48.05 / 79.81 | 1.03 / 50.7 / 70.18 | 1.04 / 42.22 / 45.79 | 1.04 / 57.64 / 58.44 |
| Dock | 440.59 / 69.57 / 88.32 | 440.62 / 54.03 / 65.88 | 445.29 / 145.83 / 193.72 | 445.41 / 184.37 / 189.44 |
| Deposit | 218.75 / 70.8 / 95.42 | 218.76 / 53.37 / 61.53 | 221.08 / 370.83 / 378.37 | 221.14 / 150.61 / 153.7 |
| RepairHull | 1.03 / 47.64 / 71.4 | 1.03 / 43.79 / 52.64 | 1.04 / 43 / 44.04 | 1.04 / 59.91 / 62 |
| Refuel | 110.41 / 74.43 / 87.69 | 110.41 / 61.52 / 73.23 | 111.58 / 453.68 / 467.85 | 111.61 / 289.59 / 299.65 |

Continuous repetition of the paced wave projects to 2.88 TB versus 0.96 TB of application payload per 30 days. This excludes initial sync, reconnects, WebSocket framing, TLS and network overhead. A month of actual egress, allocation counts, client memory and VPS costs remain unmeasured. The SDK bounds dictionary data to 10 MiB per socket. The server shares public dictionaries and retains compact alternatives alongside complete replay records. The desktop relay still uses independent blocks.

For attribution, repeat with `WAVES=2 AGENTIC_BENCH_RATE=10 SPREAD_MS=1000`. Across both accelerated waves, public industry records fell from 114.28 MB to 21.08 MB and sensor-only traffic from 42.04 MB to 6.98 MB. Books used 15.14 MB and 15.20 MB respectively. Grouping varies with commit timing. The meter reconciles payload bytes with the socket total, counts plain batch framing separately and attributes indivisible compressed batches containing several record types to `mixed/org` or `mixed/public`. Decoded record counts are independent of compression. Accelerated runs exercise replay and attribution only.

In reverse order, synchronized Gather delivery p95 was 319.65 ms with relative delivery and 117.49 ms on the parent. Admission p95 still missed 50 ms on both. These upper bounds include server dispatch and SDK processing. The short runs cannot isolate the cause of the latency variation.

| Repeat | Wall s | CPU s | Peak MiB | Process writes B | DB + WAL growth B | In B | Out B | Receipt p95 / p99 ms | Backlog |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Burst relative | 80.68 | 4.80 | 120.4 | 658198528 | 98592344 | 2413626 | 27226065 | 110.93 / 111.91 | 0 |
| Burst parent | 80.65 | 4.49 | 110.3 | 650805248 | 98806392 | 2413626 | 76257683 | 78.19 / 78.92 | 0 |

### Shared public batches and sparse changes

The paired measurements used the one-wave commands above with 80651b1 and c680cea before the hive and maneuver merges, using the matching SDK for each binary. Both use the same release settings, 10,000 pilots and 100 subscribed Orgs. Relative delivery now copies short runs of changed bytes when record lengths match. Larger edits still use LZ4 or the full record. The public feed caches one batch for readers with the same cursor and a sufficient dictionary. Appending a record invalidates that batch. Sockets that reuse the batch share its encoded bytes. Private records never enter that cache.

The four waves passed restart verification with the same action totals and zero backlog. Runs overlapped other local tests and two soaks on this workstation. In particular, the paced baseline overlapped release compilation and the updated paced run overlapped another burst. Timing and write counts are noisy. The harness measures WebSocket payload before framing, transport and TLS. Allocations, SDK memory and billed egress remain unmeasured.

| Run | Wall s | CPU s | Peak MiB | Process writes B | DB + WAL growth B | In B | Out B | Receipt p95 / p99 ms | Backlog |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Paced 80651b1 | 81.53 | 7.74 | 112.6 | 833552384 | 97435568 | 2413626 | 29758767 | 34.92 / 42.23 | 0 |
| Paced updated | 81.70 | 8.83 | 118.1 | 863379456 | 97353672 | 2413626 | 22178095 | 29.81 / 39.65 | 0 |
| Burst 80651b1 | 80.68 | 4.63 | 109.7 | 646250496 | 98410848 | 2413626 | 27187761 | 90.06 / 91.27 | 0 |
| Burst updated | 80.67 | 4.68 | 116.1 | 652464128 | 99395576 | 2413626 | 15791747 | 132.17 / 132.89 | 0 |

Each activity cell gives completions per second and the p95 and p99 upper bounds in milliseconds from due time to SDK delivery.

| Activity | Paced 80651b1 | Paced updated | Burst 80651b1 | Burst updated |
|---|---:|---:|---:|---:|
| Limit | 49.06 / 64.11 / 263.2 | 48.96 / 88.27 / 241.3 | 49.58 / 115.4 / 148.25 | 49.59 / 131.18 / 885.49 |
| Build | 49.06 / 65.08 / 203.48 | 48.96 / 92.43 / 234.16 | 49.58 / 198.49 / 312.63 | 49.59 / 220.95 / 659.13 |
| Undock | 440.51 / 589.16 / 713.98 | 439.6 / 70.21 / 146.93 | 445.15 / 62.95 / 78.88 | 445.23 / 52.71 / 54.87 |
| WaitForIndustry | 49.06 / 452.45 / 858.58 | 48.96 / 134.59 / 534.36 | 49.58 / 81.3 / 106.59 | 49.59 / 73.33 / 233.51 |
| Fly | 661.28 / 62.66 / 110.26 | 659.92 / 53.48 / 62.83 | 668.24 / 79.19 / 93.06 | 668.37 / 93.61 / 108.76 |
| Jump | 2.06 / 48.65 / 65.97 | 2.06 / 145.13 / 208.1 | 2.08 / 52.39 / 53.3 | 2.08 / 139.57 / 143.76 |
| Gather | 437.42 / 58.82 / 103.59 | 436.52 / 61.49 / 104.96 | 442.02 / 325.72 / 330.27 | 442.11 / 482.28 / 483.81 |
| Target | 1.03 / 51.13 / 56.32 | 1.03 / 57.12 / 71.95 | 1.04 / 49.31 / 49.57 | 1.04 / 46.81 / 51.67 |
| weapon | 1.03 / 51.14 / 56.33 | 1.03 / 57.13 / 71.96 | 1.04 / 49.31 / 49.58 | 1.04 / 46.95 / 51.69 |
| Dock | 440.51 / 826.29 / 901.18 | 439.6 / 61.18 / 73.06 | 445.15 / 143.59 / 146.12 | 445.23 / 99.71 / 103.97 |
| Deposit | 218.71 / 587.02 / 638.69 | 218.26 / 57.36 / 66.79 | 221.01 / 105.77 / 110.13 | 221.05 / 113.33 / 115.77 |
| RepairHull | 1.03 / 120.18 / 155.61 | 1.03 / 48.05 / 51.05 | 1.04 / 50.89 / 51.39 | 1.04 / 42.87 / 47.3 |
| Refuel | 110.38 / 904.67 / 906.51 | 110.16 / 59.7 / 71.55 | 111.55 / 355.67 / 367.14 | 111.57 / 282.86 / 284.46 |

For a market-only comparison run `node tests/exchange.mjs` and `node tests/exchange.mjs paced` on each checkout. Each run has 10,000 pilots and 100 subscribed Orgs and verifies fills, private settlements, production, reconnect and restart. Use `node tests/fleet-delivery.mjs` for a direct check of identical decoded records with and without compression and on replay.

| Market | Wall s | CPU s | Peak MiB | Writes B | Growth B | Out B | Admission p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|
| burst 80651b1 | 4 | 1.23 | 91.29 | 206675968 | 48393232 | 11488511 | 34.83 / 39.43 |
| burst updated | 3.19 | 1.31 | 92.55 | 191385600 | 46709728 | 5830335 | 26.59 / 28.96 |
| paced 80651b1 | 3.81 | 1.33 | 90.75 | 241631232 | 48391368 | 11425706 | 31.17 / 34.99 |
| paced updated | 3.81 | 1.61 | 90.32 | 235442176 | 47972848 | 7313165 | 44.31 / 63.14 |

A repeat of the updated burst without the extra market tests sent 15,971,937 bytes in 80.67 seconds, used 5.35 CPU seconds, peaked at 118.4 MiB, wrote 661,929,984 bytes and grew DB plus WAL by 99,173,096 bytes. Gather delivered 442.08 results/s with p95 / p99 upper bounds of 106.30 / 110.86 ms. Admission p95 / p99 was 108.09 / 109.13 ms, still above the 50 ms p95 target. Backlog was zero and restart verification passed. The bandwidth savings repeated. The large variation in Gather timing leaves the latency effect unresolved.

After integration with f15e067 the patrol fixture includes hive setup and a second Target action. A separate paced wave with the updated SDK and server completed in 81.50 s, used 9.92 CPU seconds and peaked at 121.8 MiB. It wrote 732,766,208 bytes, grew the DB and WAL by 73,623,480 bytes, received 2,414,886 bytes and sent 21,812,311 bytes. Admission p95 / p99 was 35.94 / 49.98 ms. Gather completed 437.62/s with delivery p95 / p99 of 58.98 / 73.00 ms. All 10,000 receipts verified after restart with zero backlog. At a constant rate the payload alone projects to 693.45 GB per 30 days.

### Durable fleet bursts and transport overhead

Build both releases with `cargo build --release --locked --features fleet-bench`. Use each release's SDK and the same harness. Run each command from the project root on Linux with Node 24. The TLS run also needs OpenSSL and iproute2.

```sh
WAVES=2 node tests/soak.mjs 10000 >target/burst.jsonl
WAVES=1 SPREAD_MS=1000 bash tests/soak-tls.sh 10000 >target/paced-tls.jsonl
node tests/soak-report.mjs target/burst.jsonl
node tests/soak-report.mjs target/paced-tls.jsonl
WAVES=1 node tests/soak.mjs 10000 --crash
```

The server groups ready orders without splitting requests. Groups of 100 to 499 orders can wait up to 11 ms from the first arrival. At 500 orders that deadline extends to 21 ms from the same arrival. A full group of 10,000 proceeds immediately. A lone smaller submission has no timer. For at least 500 independent, new, valid orders, the writer commits one compressed SQLite log under FULL WAL synchronization before returning receipts. The uncompressed limit is 16 MiB. It holds the store lock through indexing and publication. The same transaction that indexes the orders verifies the exact receipt bytes and removes the log. A failure after acknowledgment stops the writer. Startup and backup recovery replay any pending log. Repeated pilots, retries, invalid requests and oversized logs use the regular transaction.

Compared with 4c113ee on the same shared Linux workstation and filesystem. Each real-time wave had 10,000 pilots, 100 Orgs and 100 subscribed connections. The two consecutive bursts used local WebSockets. The paced run spread connections' submissions over one second through a loopback TLS 1.3 relay. The first updated TLS wave overlapped both burst tests. The repeat ran after those finished. Background soaks and other users shared the workstation throughout. Single waves show short-run costs and timing variability. Each wave completed identical activity counts with zero end backlog. Restart verification checked 20,000 receipts per burst run and 10,000 per paced run. Each burst row gives both waves in order, with totals across the run. CPU includes indexing after receipt delivery. The paced TLS runs use TCP_NODELAY on both relay legs.

| Run | Wall s | Server CPU s | Peak MiB | Process writes B | DB + WAL growth B | Payload in B | Payload out B | Receipt p95 / p99 ms | Backlog |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Burst parent | 161.45 | 8.62 | 127.2 | 1235046400 | 74842632 | 4829772 | 28097417 | 80.13 / 81.8, 118.28 / 119.78 | 0 |
| Burst updated | 161.33 | 8.00 | 127.8 | 1138708480 | 75391552 | 203460 | 26639595 | 29.37 / 31.01, 39.23 / 42.48 | 0 |
| Paced TLS parent | 81.57 | 7.96 | 120.2 | 754679808 | 73911760 | 2414886 | 22290917 | 47.64 / 90.37 | 0 |
| Paced TLS updated | 81.58 | 8.98 | 106.6 | 680058880 | 73874704 | 101730 | 20001144 | 85.34 / 100.76 | 0 |
| Paced TLS repeat | 81.56 | 8.26 | 104.8 | 685723648 | 73932408 | 101730 | 20211000 | 42.08 / 45.5 | 0 |

Each activity shows completions/s and worst wave p95 / p99 upper bounds in ms from due time to SDK delivery. These include processing before commit.

| Activity | Burst parent | Burst updated | Paced TLS parent | Paced TLS updated | Paced TLS repeat |
|---|---:|---:|---:|---:|---:|
| Limit | 49.55 / 125.81 / 475.35 | 49.59 / 189.09 / 203.99 | 49.04 / 67.53 / 89.18 | 49.03 / 72.99 / 203.83 | 49.04 / 69.88 / 100.52 |
| Build | 49.55 / 128.33 / 415.71 | 49.59 / 331.97 / 341.26 | 49.04 / 68.1 / 92.79 | 49.03 / 79.65 / 269.76 | 49.04 / 72.26 / 100.36 |
| Undock | 444.91 / 81.41 / 86.6 | 445.25 / 254.07 / 268.33 | 440.29 / 61.75 / 84.28 | 440.25 / 69.98 / 83.4 | 440.35 / 120.46 / 197.2 |
| WaitForIndustry | 49.55 / 132.37 / 704.64 | 49.59 / 86.66 / 125.6 | 49.04 / 65.03 / 162.79 | 49.03 / 65.33 / 84.9 | 49.04 / 65.32 / 80.24 |
| Fly | 667.88 / 105.14 / 107.85 | 668.4 / 440.03 / 461.69 | 660.96 / 57.09 / 66.28 | 660.89 / 70.45 / 130.28 | 661.04 / 74.33 / 96.69 |
| Jump | 2.08 / 69.71 / 73.98 | 2.08 / 56.8 / 57.09 | 2.06 / 53.16 / 59.04 | 2.06 / 57.23 / 63.5 | 2.06 / 61.73 / 68.62 |
| Gather | 441.78 / 101.99 / 106.49 | 442.13 / 206.88 / 218.98 | 437.21 / 69.92 / 88.41 | 437.16 / 69.89 / 85.49 | 437.26 / 71.85 / 82.93 |
| Target | 2.08 / 95.66 / 99.39 | 2.08 / 57.54 / 57.91 | 2.06 / 53.18 / 70.43 | 2.06 / 110.53 / 137.41 | 2.06 / 57.57 / 69.72 |
| weapon | 1.04 / 99.27 / 103.2 | 1.04 / 50.14 / 50.27 | 1.03 / 53.19 / 70.44 | 1.03 / 90.35 / 137.84 | 1.03 / 62.33 / 75.11 |
| Dock | 444.91 / 86.61 / 89.47 | 445.25 / 191.52 / 223.98 | 440.29 / 55.82 / 67.69 | 440.25 / 70.81 / 85 | 440.35 / 67.58 / 82.24 |
| Deposit | 220.89 / 279.78 / 283.01 | 221.06 / 176.19 / 182.28 | 218.6 / 57.46 / 73.27 | 218.58 / 64.93 / 71.02 | 218.63 / 66.96 / 79.11 |
| RepairHull | 1.04 / 50.87 / 51 | 1.04 / 48.9 / 48.97 | 1.03 / 50.39 / 63.95 | 1.03 / 194.86 / 229.74 | 1.03 / 51.52 / 59.92 |
| Refuel | 111.49 / 75.96 / 80.42 | 111.57 / 201.95 / 205.62 | 110.33 / 51.45 / 53.92 | 110.32 / 75.8 / 90.41 | 110.35 / 56.5 / 71.5 |

Linux TCP counters on the relay's outbound sockets include WebSocket framing, TLS records and retransmitted data. The steady-state sample excludes initial sync, shown separately. The IPv4 budget adds 52 bytes per observed outbound segment including ACKs, plus one such header per 1,448 data bytes to allow for a smaller WAN MTU. This deliberately overcounts some segments. All GB columns extrapolate the wave at a constant rate for 30 days.

| Paced TLS | Initial TCP B | Steady TCP B | TLS and framing B | Segments | Payload GB | TCP data GB | Estimated IPv4 GB |
|---|---:|---:|---:|---:|---:|---:|---:|
| Paced TLS parent | 715110 | 25735782 | 3444865 | 128222 | 708.3 | 817.76 | 1059 |
| Paced TLS updated | 713766 | 22733618 | 2732474 | 103670 | 635.48 | 722.3 | 919.52 |
| Paced TLS repeat | 712074 | 22952865 | 2741865 | 104121 | 642.3 | 729.43 | 927.69 |

The relay runs in the controller process and is excluded from game-server CPU and RSS. Allocations, client memory, actual WAN loss and packetization, reconnect frequency, backups and provider billing remain unmeasured. A short wave cannot establish 24-hour capacity or a monthly bill.

Both synchronized waves met the 50 ms receipt target and together used 7% less server CPU. The second wave checked existing receipts. Five additional SIGKILL trials measured p95 of 39.89, 31.40, 43.65, 25.98 and 37.68 ms. In each trial the recovery log was still present after the kill and all 10,000 retried orders returned their original receipts without duplicates.

The paced TLS repeat met the target at 42.08 ms but used 0.30 more CPU seconds than the parent. Under concurrent load the paced wave missed at 85.34 ms. The worst burst Fly due-to-SDK p95 also rose to 440 ms. These timings include contention on the shared machine. The receipt improvement does not establish the separate subscriber delivery target. The first two paced waves of the longer run had receipt p95 of 51.76 and 53.21 ms.

### Compact replay storage and paced admission

The release comparison uses the SDK and harness in each checkout. Both runs on the same Linux workstation and filesystem have 100 Orgs, 100 connected subscribers, 100 pilots per Org and the same fixed routes. Build with `cargo build --locked --release --features fleet-bench`. The parent is bb1bedd. The paced run uses the Linux TLS meter above. The synchronized run uses local WebSockets.

```sh
WAVES=3 SPREAD_MS=1000 bash tests/soak-tls.sh 10000 >target/paced.jsonl
WAVES=2 node tests/soak.mjs 10000 >target/bursts.jsonl
node tests/soak-report.mjs target/paced.jsonl
node tests/soak-report.mjs target/bursts.jsonl
WAVES=1 node tests/soak.mjs 10000 --crash
```

A sample of WAL page numbers mapped through SQLite dbstat attributed about 228 MB of 399 MB of writes to events and 128 MB to pilots over 80 seconds on the parent. The estimate can miss frames at WAL reuse and page ownership can change. The totals below instead use the game process's Linux write_bytes counter, including its checkpoint thread. These measure cumulative writes, not retained capacity or SSD wear.

Adjacent completion packets now share bounded LZ4 blocks inside their original transactions. The last event ID indexes each block. Replay still exposes exactly the last 100,000 events, including starts inside a block. The oldest block can retain up to 63 inaccessible earlier events until the next prune. Initial world records are editable JSON and subsequent pilot records use the typed binary codec. A hot record cache still requires full record equality. Replay readers receive the original bytes.

SQLite uses 2 KiB pages and a 16 MiB page cache budget. A shared-world worker checks for 12 MiB of outstanding WAL frames after groups of at least 512 cursor advances. It attempts a passive checkpoint on a separate connection. The writer retains SQLite's automatic fallback at 16 MiB and synchronous FULL for every commit. Busy readers can delay checkpoints. Only the writer applies gameplay. Large submissions check prior receipts and append their recovery record in one transaction. Groups of 100 to 499 orders wait up to 10 ms, larger groups up to 21 ms, measured from first arrival. No action timers or validation rules changed.

Each cell of the last column lists receipt p95 / p99 in milliseconds in wave order. Every wave drained to zero outstanding batches. Each restart audit checked the exact receipt count, balances, cargo, produced goods, fuel and queues.

| Run | Wall s | CPU s | Peak MiB | Writes MB | DB + WAL growth MB | In MB | Out MB | Receipt p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Burst bb1bedd | 161.33 | 8.29 | 129.2 | 1151.22 | 75.41 | 0.203 | 26.60 | 41.09 / 43.57, 49.28 / 57.26 |
| Burst updated | 161.34 | 5.78 | 140.7 | 392.18 | 25.07 | 0.203 | 26.53 | 37.73 / 39.37, 32.2 / 36.29 |
| Paced bb1bedd | 244.65 | 22.56 | 110.9 | 2201.20 | 74.96 | 0.305 | 54.46 | 44.34 / 51.53, 39.52 / 47.32, 31.58 / 37.9 |
| Paced updated | 245.00 | 20.02 | 123.6 | 958.38 | 25.86 | 0.305 | 53.48 | 86.85 / 100.09, 352.37 / 457.46, 50.58 / 61.49 |

| Paced | Events MB | Pilots MB | Process writes TB/30d | TCP payload GB/30d | IPv4 estimate GB/30d |
|---|---:|---:|---:|---:|---:|
| Paced bb1bedd | 47.46 | 4.46 | 23.32 | 667.42 | 872.01 |
| Paced updated | 3.01 | 2.70 | 10.14 | 653.63 | 851.02 |

Each activity shows completions/s and worst wave p95 / p99 upper bounds in milliseconds from due time to SDK delivery. These include processing before commit.

| Activity | Burst bb1bedd | Burst updated | Paced bb1bedd | Paced updated |
|---|---:|---:|---:|---:|
| Limit | 49.59 / 190.98 / 378.12 | 49.59 / 217.67 / 399.37 | 49.05 / 69.54 / 314.24 | 48.98 / 244.62 / 534.36 |
| Build | 49.59 / 154.3 / 182.27 | 49.59 / 130.66 / 279.16 | 49.05 / 85.08 / 696.19 | 48.98 / 240.61 / 389.28 |
| Undock | 445.25 / 865.82 / 924.69 | 445.23 / 183.93 / 197.11 | 440.42 / 274.04 / 383.77 | 439.78 / 190.46 / 310.45 |
| WaitForIndustry | 49.59 / 125.83 / 458.37 | 49.59 / 183.68 / 527.86 | 49.05 / 65.7 / 220.45 | 48.98 / 91.47 / 546.86 |
| Fly | 668.39 / 643.14 / 735.6 | 668.37 / 156.99 / 168.98 | 661.14 / 66.21 / 87.07 | 660.18 / 300.94 / 408.7 |
| Jump | 2.08 / 57.42 / 59.53 | 2.08 / 55.95 / 56.55 | 2.06 / 69.51 / 84.58 | 2.06 / 56.96 / 61.37 |
| Gather | 442.12 / 326.23 / 411.44 | 442.11 / 263.63 / 275.23 | 437.33 / 69.87 / 90.11 | 436.69 / 74.76 / 295.4 |
| Target | 2.08 / 69.3 / 70.49 | 2.08 / 54.28 / 54.54 | 2.06 / 57.28 / 77.26 | 2.06 / 67.15 / 81.65 |
| weapon | 1.04 / 69.97 / 70.65 | 1.04 / 54.43 / 54.57 | 1.03 / 57.28 / 83.35 | 1.03 / 69.79 / 81.66 |
| Dock | 445.25 / 233.28 / 250.51 | 445.23 / 339.13 / 371.55 | 440.42 / 75.65 / 87.04 | 439.78 / 99.55 / 194.09 |
| Deposit | 221.06 / 654.79 / 673.19 | 221.06 / 295 / 322.95 | 218.66 / 71.5 / 79.65 | 218.35 / 152.26 / 227.66 |
| RepairHull | 1.04 / 632.13 / 632.2 | 1.04 / 63.79 / 64.52 | 1.03 / 91.87 / 119.82 | 1.03 / 52.43 / 56.11 |
| Refuel | 111.57 / 225.96 / 229.51 | 111.57 / 155.34 / 158.87 | 110.36 / 81.47 / 99.99 | 110.2 / 64.86 / 80.17 |

Short tests overlapped other workloads, including background soaks, on shared hardware. The new harness reports upper bounds for time to the writer timestamp and from there to the SDK. These include transport, scheduling and controller work. The second interval includes catch-up and durable commit. Allocations, client and relay resources, actual WAN transfer, backups and production storage latency remain unmeasured. The monthly figures extrapolate constant rates with the transport assumptions above.

#### Replay equivalence without subscribers

Run each ignored benchmark on its own in release mode. The four-worker runs use 10,000 pilots and no SDK connections. After restart, both builds produced identical SHA-256 digests of the ordered uncompressed replay packets and complete world state for each workload. CPU is measured in 10 ms ticks on this host. These tests isolate the simulation and persistence path and omit live delivery, socket traffic and the server checkpoint thread.

```sh
AGENTIC_BENCH_WORKERS=4 cargo test --release --locked --features fleet-bench --lib durable_navigation -- --ignored --nocapture
AGENTIC_BENCH_WORKERS=4 cargo test --release --locked --features fleet-bench --lib durable_mining -- --ignored --nocapture
```

| Workload | Build | Elapsed ms | CPU s | Peak MiB | Written MB | Growth MB |
|---|---|---:|---:|---:|---:|---:|
| navigation | bb1bedd | 580.5 | 0.32 | 26.1 | 87.02 | 29.58 |
| mining | bb1bedd | 462.0 | 0.24 | 20.7 | 31.69 | 11.55 |
| navigation | Updated | 245.0 | 0.18 | 29.9 | 24.94 | 12.44 |
| mining | Updated | 163.0 | 0.11 | 23.8 | 10.11 | 7.12 |

Five additional real-time `WAVES=1 node tests/soak.mjs 10000 --crash` trials killed the writer with a pending recovery record. The restarted server returned all 50,000 original receipts across those trials with no duplicate orders. Receipt p95 was 35.05, 27.34, 25.47, 34.41 and 30.20 ms. The mixed 500-pilot restart and reconnect surge checks passed. A separate backup test compares every resume position in a compressed batch before and after restoring the copy.

Synchronized admission met 50 ms in both waves. The overlapping paced TLS comparison missed in all three waves. The separate 24-hour paced TLS run started at 28.59, 26.30 and 33.88 ms p95 with zero end backlog. The parent also showed large spikes in its longer run. This does not establish consistent sub-50 ms latency. Linux wait-channel sampling showed filesystem log commits and writeback waits on the writer during the third short wave. It did not cover the largest spike in the second wave. Peak RSS rose by 12–13 MiB in the comparison.

The 4 KiB and 1 KiB page trials projected 13.39 and 10.07 TB of writes per 30 days, respectively. The latter used 26.05 CPU seconds in three paced waves and missed one synchronized wave at 111.89 ms p95. The chosen 2 KiB configuration used 20.02 CPU seconds at a similar write rate. These were configuration trials with different grouping and checkpoint settings, so they do not isolate page size alone.

### Inspecting an active soak

```sh
node tests/soak-report.mjs target/soak.jsonl --progress 10
```

The optional first wave defaults to 1. Record the boundary when the competing workloads stop and exclude the wave already in flight. The progress report reads newline-terminated records only, checks consecutive wave numbers and activity counts, and lists every selected wave whose receipt p95 reached 50 ms. It sums the active intervals only. Peak RSS is the process high-water mark and can include earlier waves. The latency values are the worst individual wave percentiles. The two writer timing bounds cannot be added.

Use the ordinary report without `--progress` for the complete run, including time between waves and the restart audit. An isolated suffix cannot qualify the full run as isolated.

In the paced TLS run of `a0e09ed` with 10,000 pilots and 100 subscribed Orgs, waves 5, 7 and 8 of the first nine reached 50 ms receipt p95 while other benchmarks shared the SSD. After those workloads exited, waves 10–12 measured 64.31 / 83.97, 41.75 / 50.02 and 44.76 / 60.48 ms receipt p95 / p99. All three ended with zero pending batches. Removing the competing benchmarks was insufficient to eliminate misses.

Those three waves used 27.89 CPU seconds over 244.56 active seconds and reached a process high-water mark of 131.6 MiB. Process writes totaled 1,054.15 MB (11.17 TB per 30 days at that rate), with 1.53 MB of database plus WAL growth. Application traffic totaled 0.31 MB in and 52.61 MB out. These observations exclude between-wave overhead, transport framing and the final audit. The later waves use an already populated database, so this is not a controlled comparison with a fresh run.

### Reducing repeated writes for fleets and station books

On the 10,000-pilot storage soak, a 160-second sample identified 72,218 of 149,312 WAL frames as pilot pages and 21,923 as exchange pages. The mapping used a read-only sample of the WAL and SQLite dbstat on copies of the checkpointed database. Page reuse, timing and unknown pages make these approximate.

The updated writer groups up to 16 adjacent pilots when at least eight change together and at most eight distinct runs of records remain. Full record equality determines reuse. Every member keeps its own absolute deadline and tie-break ordinal. Blocks with more than 12 runs or more than 1,920 encoded bytes split into individual rows. This bounds rewriting when a fleet disperses. Changes, queue edits, receipts and replay remain in their original transactions. The initial world builder still writes editable JSON. Active books between 1 KiB and 16 MiB use LZ4 when it saves space. The station key index stays in place across book updates.

These release runs used the same 10,000 pilots, 100 subscribed SDK connections, two real-time waves, seed, routes and Linux tmpfs. The baseline is the server at `5353597`. The pilot-only trial used grouping without the split thresholds or exchange changes. All builds used the updated measurement script. Run from a checkout on tmpfs with `target/` on tmpfs, setting `AGENTIC_BIN` to each release binary in turn.

```sh
SPREAD_MS=1000 WAVES=2 bash tests/soak-tls.sh 10000 > paced.jsonl
WAVES=2 node tests/soak.mjs 10000 > burst.jsonl
node tests/soak-report.mjs paced.jsonl
node tests/soak-report.mjs burst.jsonl
```

The SSD remained dedicated to the older soak among these benchmarks. CPU was shared. Linux `wchar` counts bytes issued through write system calls including non-file descriptors. On tmpfs `write_bytes` was zero, so these runs cannot estimate SSD writes, power-loss durability or VPS latency. SQLite retained FULL synchronous mode. The report leaves the monthly disk projection empty when no physical writes were recorded. Traffic in the table is application payload.

| Traffic and build | Wall s | CPU s | Peak MiB | wchar MB | DB + WAL growth MB | In MB | Out MB | Receipt p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| Paced baseline | 163.07 | 8.84 | 111.5 | 364.623 | 25.129 | 0.203 | 35.77 | 46.53 / 60.07, 22.88 / 23.37 |
| Paced repeat baseline | 163.09 | 16.85 | 119.0 | 373.096 | 25.215 | 0.203 | 36.645 | 43.32 / 62.48, 38.72 / 42.68 |
| Paced pilot only | 163.12 | 16.74 | 117.2 | 221.822 | 22.907 | 0.203 | 37.105 | 41.21 / 50.29, 45.41 / 56.34 |
| Paced updated | 163.08 | 15.17 | 116.6 | 191.935 | 22.676 | 0.203 | 36.314 | 40.83 / 66, 38.92 / 55.64 |
| Burst baseline | 161.32 | 5.95 | 137.6 | 307.197 | 25.754 | 0.203 | 26.52 | 34.91 / 36.94, 30.55 / 31.88 |
| Burst pilot only | 161.34 | 5.67 | 135.1 | 168.184 | 22.642 | 0.203 | 26.316 | 32.45 / 35.71, 44.74 / 46.24 |
| Burst updated | 161.33 | 5.78 | 138.6 | 139.777 | 22.541 | 0.203 | 26.6 | 35.12 / 38.56, 42.7 / 44.5 |

The first paced baseline overlapped a local compilation. Repeating it after compilation changed CPU time substantially. The updated server issued 47–49% fewer bytes than the two paced baselines and 54.5% fewer in bursts. The CPU comparison is inconclusive. Retained pilot pages in the paced run fell from 2.70 MB to 0.52 MB and exchange pages from 0.44 MB to 0.10 MB plus a 2 KiB station index. Retry receipts and plans still accumulate. The updated paced run sent 41.15 MB over TCP with TLS framing. No monthly cost claim follows from this short comparison.

Every run verified the count of 20,000 receipts, the final queues, balances, goods, fuel and retained history after restart. All waves ended with zero pending batches. All seven runs had identical counts by activity. Rates below use the entire measured interval.

| Activity | Count | Paced baseline/s | Repeat/s | Paced pilot only/s | Paced updated/s | Burst baseline/s | Burst pilot only/s | Burst updated/s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Build | 8000 | 49.06 | 49.05 | 49.04 | 49.06 | 49.59 | 49.59 | 49.59 |
| Deposit | 35664 | 218.70 | 218.67 | 218.64 | 218.69 | 221.07 | 221.05 | 221.07 |
| Dock | 71832 | 440.49 | 440.44 | 440.37 | 440.48 | 445.26 | 445.23 | 445.26 |
| Fly | 107832 | 661.24 | 661.17 | 661.07 | 661.23 | 668.41 | 668.36 | 668.41 |
| Gather | 71328 | 437.40 | 437.35 | 437.28 | 437.39 | 442.14 | 442.10 | 442.14 |
| Jump | 336 | 2.06 | 2.06 | 2.06 | 2.06 | 2.08 | 2.08 | 2.08 |
| Limit | 8000 | 49.06 | 49.05 | 49.04 | 49.06 | 49.59 | 49.59 | 49.59 |
| Refuel | 18000 | 110.38 | 110.37 | 110.35 | 110.38 | 111.58 | 111.57 | 111.58 |
| RepairHull | 168 | 1.03 | 1.03 | 1.03 | 1.03 | 1.04 | 1.04 | 1.04 |
| Target | 336 | 2.06 | 2.06 | 2.06 | 2.06 | 2.08 | 2.08 | 2.08 |
| Undock | 71832 | 440.49 | 440.44 | 440.37 | 440.48 | 445.26 | 445.23 | 445.26 |
| WaitForIndustry | 8000 | 49.06 | 49.05 | 49.04 | 49.06 | 49.59 | 49.59 | 49.59 |
| weapon | 168 | 1.03 | 1.03 | 1.03 | 1.03 | 1.04 | 1.04 | 1.04 |

With no subscribers, four-worker release tests on tmpfs produced matching digests of ordered replay bytes and world state after restart on the baseline and updated builds. For 10,000 miners, database plus WAL growth during completion fell from 7.12 to 2.08 MB. For 10,000 navigation pilots spread across systems it stayed at 12.44 MB. A forced kill with one pending admission record returned all 10,000 original receipts after recovery. Allocation counts, physical I/O on the updated build and sustained VPS performance remain unmeasured.

### Receipt locality and repeated orders

The primary key now groups identical text IDs across pilots. The SDK's
32-character lowercase hex IDs are stored as 16 bytes with a four-byte pilot
prefix to preserve locality for uncorrelated IDs. SQLite distinguishes these
blobs from text, and the full pilot number remains in the key. Other random
text formats can touch more pages than before. The writer also reuses up to
16 exact recent plans between transactions. A failed write drops that cache.
The receipt, queue, replay and FULL WAL commit guarantees are unchanged.

Run both binaries with the same harness and a fresh tmpfs database each time.
The default uses one ID per wave. Set `REQUEST_IDS=unique` to generate
reproducible, distinct 32-digit hex IDs before the admission timer.

```sh
for mode in shared unique; do
  REQUEST_IDS=$mode AGENTIC_BENCH_RATE=50 WAVES=10 node tests/soak.mjs 10000
done
REQUEST_IDS=unique WAVES=1 node tests/soak.mjs 10000 --crash
REQUEST_IDS=unique SPREAD_MS=1000 WAVES=2 bash tests/soak-tls.sh 10000
```

Each accelerated run used 10,000 pilots and 100 subscribed connections.
All four recovered 100,000 receipts after restart with zero end-of-wave
backlog. Linux reported zero physical writes on tmpfs. Write calls include
non-file bytes. Growth includes the WAL. Receipt storage includes plans.

| IDs and build | Wall / CPU s | Peak MiB | Write calls MB | Growth MB | Receipts MB | In / out MB | Worst wave p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Shared b5610fd | 29.07 / 18.34 | 181.0 | 640.60 | 26.77 | 4.57 | 1.02 / 117.40 | 975.29 / 1040.48 |
| Shared updated | 28.67 / 18.29 | 189.2 | 608.90 | 23.27 | 3.53 | 1.02 / 117.56 | 48.36 / 49.88 |
| Unique b5610fd | 29.71 / 19.80 | 178.1 | 706.45 | 28.21 | 7.52 | 26.75 / 123.49 | 1341.62 / 2126.31 |
| Unique updated | 29.97 / 20.29 | 178.3 | 686.05 | 24.43 | 4.97 | 26.75 / 122.51 | 2069.90 / 2180.21 |

The accelerated test stresses history growth. Simulated deadlines can
overtake admission, especially with unique IDs, so use real time for the
50 ms gate. Each run completed 2,007,480 activities. Divide these counts by
the wall seconds above for activity rates. Both real-time waves together
completed one fifth of each count.

| Limit | Build | Undock | WaitForIndustry | Fly | Jump | Gather | Target | Weapon | Dock | Deposit | RepairHull | Refuel |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 40,000 | 40,000 | 359,160 | 40,000 | 539,160 | 1,680 | 356,640 | 1,680 | 840 | 359,160 | 178,320 | 840 | 90,000 |

| Unique IDs over TLS | Wall / CPU s | Peak MiB | Write calls MB | Growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| b5610fd | 163.14 / 12.91 | 127.08 | 171.13 | 21.19 | 5.35 / 37.04 | 42.54 / 47.56, 18.40 / 24.52 |
| Key change alone | 163.13 / 14.77 | 128.02 | 171.39 | 20.90 | 5.35 / 36.87 | 57.95 / 81.80, 38.86 / 43.58 |
| Key and plan reuse | 163.09 / 13.48 | 127.41 | 170.55 | 20.66 | 5.35 / 36.78 | 23.84 / 29.10, 36.77 / 49.60 |

Each paced run verified 20,000 receipts after restart with no end-of-wave
backlog. CPU increased by 0.57 s with both changes. Synchronized crash tests
missed 50 ms at 77.59, 75.01 and 79.44 ms p95 respectively. All 10,000
retries in each run returned the original receipts. Indexing had finished at
kill time. The Rust backup test separately covers a pending log. CPU was
shared with an SSD soak, and part of the baseline overlapped compilation.
These short comparisons measure application payload and retained storage.
Physical SSD writes, host contention, allocation counts and sustained
latency on this revision still need measurement.

### Durable command scheduling and acceptance history on SSD

The writer now starts a lone 100-pilot request with a 3 ms batching window. Concurrent requests can extend the window to 10 ms for 200 pilots and 21 ms for 500, measured from the oldest request. A scheduler notification recalculates the next deadline. A timer firing still executes due actions, and commands still catch up before admission. This avoids immediately running the scheduler again on its own commit notification. New acceptance packets use the same bounded replay blocks as completions. Rejections and retries do not consume cursors.

These are sequential runs on the same Btrfs SSD using the preceding two-wave commands, fixed routes, 10,000 active pilots, 100 Orgs and 100 subscribed SDK clients. The baseline is `eca8100`. Every build in this table used SQLite WAL with FULL synchronous commits. The larger trial changed the passive and automatic checkpoint thresholds from 12/16 MiB to 24/32 MiB. The updated build retains 12/16 MiB.

| Traffic and build | Wall s | CPU s | Peak MiB | Written MB | wchar MB | DB + WAL growth MB | In MB | Out MB | Receipt p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| Paced baseline | 163.14 | 19.15 | 116.5 | 455.811 | 194.926 | 22.732 | 0.203 | 36.904 | 51.28 / 58.71, 47.4 / 52.82 |
| Paced updated | 163.18 | 17.61 | 111.4 | 351.486 | 168.779 | 20.662 | 0.203 | 35.921 | 68.69 / 79.15, 38.8 / 49.36 |
| Paced larger WAL | 163.13 | 18.24 | 111.9 | 344.343 | 164.533 | 37.587 | 0.203 | 35.956 | 53.01 / 61.48, 44.34 / 54.9 |
| Burst baseline | 161.31 | 6.53 | 141.4 | 209.367 | 141.321 | 22.19 | 0.203 | 26.696 | 26.51 / 29.38, 41.57 / 42.88 |
| Burst updated | 161.29 | 6.16 | 133.3 | 187.892 | 122.024 | 20.047 | 0.203 | 26.479 | 26.27 / 27.48, 34.24 / 36.07 |
| Burst larger WAL | 161.32 | 7.15 | 133.5 | 169.021 | 116.97 | 36.97 | 0.203 | 26.457 | 29.38 / 31.31, 30.28 / 31.22 |

The updated build reduced Linux process writes by 23% paced and 10% synchronized. The paced projection is 5.58 TB per 30 days versus 7.24 TB on the baseline. This counts cumulative writes rather than retained space. The 32 MiB trial saved a further 2% in paced writes, added about 17 MB of database plus WAL growth and used more CPU in both modes. The measurements exclude the final shutdown checkpoint. More unwritten checkpoint work can remain at the end of a short larger-WAL trial.

Paced receipt latency still missed the target in one of two waves for every build. The updated build's first wave had a worse tail than the baseline. The second wave improved. Two samples cannot establish a sustained improvement. Updated paced TCP payload including TLS framing was 40.53 MB. The table shows application bytes. All end backlogs were zero. All six runs verified settlement, receipt counts and retained history after restart.

| Activity | Total | Paced baseline/s | Updated/s | Larger WAL/s | Burst baseline/s | Updated/s | Larger WAL/s |
|---|---:|---:|---:|---:|---:|---:|---:|
| Build | 8000 | 49.04 | 49.03 | 49.04 | 49.59 | 49.60 | 49.59 |
| Deposit | 35664 | 218.61 | 218.56 | 218.62 | 221.09 | 221.12 | 221.08 |
| Dock | 71832 | 440.31 | 440.21 | 440.34 | 445.31 | 445.36 | 445.28 |
| Fly | 107832 | 660.97 | 660.83 | 661.02 | 668.48 | 668.56 | 668.45 |
| Gather | 71328 | 437.22 | 437.12 | 437.25 | 442.18 | 442.23 | 442.16 |
| Jump | 336 | 2.06 | 2.06 | 2.06 | 2.08 | 2.08 | 2.08 |
| Limit | 8000 | 49.04 | 49.03 | 49.04 | 49.59 | 49.60 | 49.59 |
| Refuel | 18000 | 110.33 | 110.31 | 110.34 | 111.59 | 111.60 | 111.58 |
| RepairHull | 168 | 1.03 | 1.03 | 1.03 | 1.04 | 1.04 | 1.04 |
| Target | 336 | 2.06 | 2.06 | 2.06 | 2.08 | 2.08 | 2.08 |
| Undock | 71832 | 440.31 | 440.21 | 440.34 | 445.31 | 445.36 | 445.28 |
| WaitForIndustry | 8000 | 49.04 | 49.03 | 49.04 | 49.59 | 49.60 | 49.59 |
| weapon | 168 | 1.03 | 1.03 | 1.03 | 1.04 | 1.04 | 1.04 |

Five additional 10,000-pilot synchronized SIGKILL trials on the updated build each left a pending admission log. All 50,000 retries returned their original receipts after restart. Their p95 values were 32.30, 27.19, 31.13, 44.66 and 43.42 ms. Process termination does not simulate a host power failure.

### SDK admission and market updates

The mixed benchmark runs 100 independent SDK connections and the TLS relay on the same Node event loop. Its end-to-end receipt timer includes decoding and dispatch on that thread. On the ongoing SSD run of `b5610fd`, sampling the controller's Linux wait channel during the first 1.2 seconds of waves 7–15 found intervals above 100 ms with no reported sleep in all three waves that missed 50 ms p95. The six faster waves showed shorter intervals. This includes time runnable but waiting for CPU. It does not attribute all delays to the SDK. In a different wave, the game writer spent about 212 ms waiting on the filesystem across that window, with a receipt p95 of 91.86 ms.

A Node CPU profile during admission pointed to wire decoding and order-book updates. The updated SDK handles two- and three-byte integers directly and avoids constructing an order index for four or fewer changes. It still copies the order array before applying changes so previously returned views remain stable. An offline replay of 5,176 captured WebSocket payloads through both SDKs produced matching digests over 40,217 JSON-serialized frames.

The following runs used the same release server from `b5610fd`, 10,000 pilots, 100 subscribed clients and two real-time waves apiece. Use the two-wave commands above with `AGENTIC_BIN` pointing to that release and the current benchmark script in both checkouts. Only the files in `examples/` differ. Run paced TLS traffic first, then synchronized WebSocket traffic, then repeat paced in reverse build order. The tests used tmpfs to keep the SSD dedicated to the separate 24-hour run. CPU was shared. No physical write projection can be inferred from these tests.

Admission CPU is the controller's process CPU time from scheduling the first submission until all its replies have been checked, summed across waves. Controller total includes the SDKs, the load generator, verification in the measured interval and the TLS relay where used. Peak memory, write system call bytes and database plus WAL growth refer to the server. Traffic is application payload.

| Run | Wall s | Admission CPU s | Controller CPU s | Server CPU s | Peak MiB | wchar MB | Growth MB | In MB | Out MB | Receipt p95 / p99 ms |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| Paced baseline | 163.06 | 1.762 | 35.2 | 14.69 | 112.8 | 168.446 | 20.458 | 0.203 | 35.823 | 49.14 / 63.85, 60.14 / 68.32 |
| Paced updated | 163.09 | 1.659 | 35.5 | 15.76 | 110.6 | 169.293 | 20.55 | 0.203 | 35.865 | 34.27 / 36.66, 33.26 / 36.99 |
| Burst baseline | 161.32 | 0.094 | 14.16 | 5.8 | 135.8 | 121.675 | 19.955 | 0.203 | 26.551 | 43.98 / 47.11, 29.72 / 31.67 |
| Burst updated | 161.34 | 0.096 | 13.28 | 5.79 | 133.7 | 122.295 | 20.205 | 0.203 | 26.479 | 34.25 / 35.33, 38.44 / 40.72 |
| Repeat updated | 163.11 | 1.64 | 33.16 | 15.45 | 111.1 | 165.055 | 17.203 | 0.203 | 35.723 | 46.51 / 51.35, 41.05 / 51.1 |
| Repeat baseline | 163.12 | 1.735 | 33.7 | 15.28 | 110.4 | 166.89 | 20.484 | 0.203 | 36.101 | 42.67 / 53.05, 45.15 / 48.38 |

Paced admission CPU fell from 3.50 to 3.30 seconds across four waves. Total paced controller CPU was nearly unchanged. Paced server CPU increased from 29.97 to 31.21 seconds despite using the same server executable. The repeat did not reproduce the first pair’s full latency gain. The updated SDK met the receipt target in all six short waves. This does not verify sustained latency on disk. All end backlogs were zero. Every run passed its restart audit with the same counts by activity.

| Activity | Total | Paced baseline/s | Paced updated/s | Burst baseline/s | Burst updated/s | Repeat updated/s | Repeat baseline/s |
|---|---:|---:|---:|---:|---:|---:|---:|
| Build | 8000 | 49.06 | 49.05 | 49.59 | 49.59 | 49.05 | 49.04 |
| Deposit | 35664 | 218.71 | 218.68 | 221.07 | 221.05 | 218.65 | 218.64 |
| Dock | 71832 | 440.51 | 440.45 | 445.26 | 445.23 | 440.38 | 440.37 |
| Fly | 107832 | 661.28 | 661.19 | 668.42 | 668.37 | 661.09 | 661.06 |
| Gather | 71328 | 437.42 | 437.36 | 442.14 | 442.11 | 437.29 | 437.28 |
| Jump | 336 | 2.06 | 2.06 | 2.08 | 2.08 | 2.06 | 2.06 |
| Limit | 8000 | 49.06 | 49.05 | 49.59 | 49.59 | 49.05 | 49.04 |
| Refuel | 18000 | 110.39 | 110.37 | 111.58 | 111.57 | 110.35 | 110.35 |
| RepairHull | 168 | 1.03 | 1.03 | 1.04 | 1.04 | 1.03 | 1.03 |
| Target | 336 | 2.06 | 2.06 | 2.08 | 2.08 | 2.06 | 2.06 |
| Undock | 71832 | 440.51 | 440.45 | 445.26 | 445.23 | 440.38 | 440.37 |
| WaitForIndustry | 8000 | 49.06 | 49.05 | 49.59 | 49.59 | 49.05 | 49.04 |
| weapon | 168 | 1.03 | 1.03 | 1.04 | 1.04 | 1.03 | 1.03 |

### Distinct request IDs on direct fleet connections

The direct JavaScript fleet client now negotiates `plans_v2`. A run can
carry a list of IDs for pilots using the same action array. The server
can return just the changed ID for otherwise consecutive acceptances.
Every pilot retains a separate retry key, validation and ownership checks.
Older direct connections and the desktop bridge keep their original formats.
Separate arrays containing equal actions still use the regular request.

With the same updated client, compare release servers built from f8b8d2b
and this branch. The former advertises only v1. Run each command with
`AGENTIC_BIN` pointing to the server under test.

```sh
export REQUEST_IDS=unique
for i in 1 2 3; do WAVES=1 node tests/soak.mjs 10000 --crash; done
SPREAD_MS=1000 WAVES=2 bash tests/soak-tls.sh 10000
```

Each real-time TLS run used 10,000 pilots, 100 Orgs and 100 subscribed
connections. Both recovered 20,000 receipt rows and verified world state
after restart with zero end-of-wave backlog.

| Server | Wall / server CPU s | Server peak MiB | Controller / admission CPU s | Write calls / growth MB | In / out MB | Outbound TLS MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| v1 | 163.11 / 15.66 | 124.50 | 33.27 / 1.735 | 168.25 / 20.60 | 5.350 / 36.717 | 41.211 | 38.73 / 46.59, 51.04 / 60.58 |
| v2 | 163.16 / 15.20 | 112.18 | 32.78 / 1.710 | 170.56 / 20.61 | 0.879 / 36.688 | 41.192 | 41.13 / 48.58, 38.61 / 64.13 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| v1 | 49.05 | 440.38 | 661.09 | 2.06 | 437.29 | 1.03 | 218.65 | 110.35 |
| v2 | 49.03 | 440.25 | 660.88 | 2.06 | 437.16 | 1.03 | 218.58 | 110.32 |

Synchronized SIGKILL tests measured p95 of 85.58, 77.66 and 65.55 ms with
v1 and 33.35, 34.04 and **69.58 ms** with v2. Each run recovered 10,000
exact replies. The first two v2 kills caught indexing in progress. The
third missed 50 ms. The paced v2 p99 also exceeded 50 ms in wave two.
The reduced request size has little effect on outbound transfer.

These are short tmpfs runs. Physical writes were zero. Write calls include
non-file bytes and growth includes WAL. The machine shared CPU with the
SSD soak and some compilation during v2. Allocation counts, WAN overhead,
sustained SSD latency and real VPS costs remain unmeasured here.

### Burst timing and socket worker count

The original writer waited up to 21 ms once a group reached 500 pilots.
When a trailing request missed that cutoff it could wait for thousands of
orders to finish indexing. Once the group is half full the new writer waits
for a 4 ms lull, bounded between 10 and 28 ms from the **oldest** enqueue.
A full group proceeds immediately. Smaller groups retain the original
limits. A request carried across a commit keeps its original arrival time.

The direct server defaults to at most two Tokio socket workers. The main
writer and the simulation pool keep their existing roles. Set
`TOKIO_WORKER_THREADS` to override the socket worker count. The comparison
host exposes 16 logical CPUs and shared CPU with an older SSD soak.

Use the same harness with release fleet-bench servers on tmpfs. Compare
155f4dd with the new deadline using 16 socket workers, alternating order
per pair. Run 10 pairs with distinct IDs for each 10,000-pilot arrival
pattern, six pairs for each smaller fleet and six with shared IDs at
10,000 pilots. Each subscribed connection controls 100 pilots.

```sh
export WAVES=1 TOKIO_WORKER_THREADS=16
for pilots in 5000 9000 10000; do
  REQUEST_IDS=unique node tests/soak.mjs "$pilots" --crash
done
REQUEST_IDS=unique SPREAD_MS=26 node tests/soak.mjs 10000 --crash
REQUEST_IDS=shared node tests/soak.mjs 10000 --crash
```

| Pilots and arrivals | Pairs | Median receipt p95 ms, old / new | Worst p95 ms, old / new | Runs at or above 50 ms, old / new |
| --- | ---: | ---: | ---: | ---: |
| 5,000 simultaneous | 6 | 35.92 / 22.78 | 41.34 / 28.69 | 0 / 0 |
| 9,000 simultaneous | 6 | 47.36 / 38.69 | 70.90 / 63.48 | 2 / 1 |
| 10,000 simultaneous | 10 | 37.48 / 35.04 | 63.32 / 63.97 | 3 / 2 |
| 10,000 over 26 ms | 10 | 60.05 / 44.97 | 73.32 / 57.61 | 8 / 2 |
| 10,000 simultaneous, shared IDs | 6 | 32.33 / 32.45 | 36.27 / 42.52 | 0 / 0 |

Each build returned all 344,000 original receipts after forced restarts.
Multiple writer timestamps occurred in nine baseline and two updated runs.
Equal timestamps can hide separate commits. Total measured admission wall
time fell from 2.163 to 1.761 s, server CPU from 2.87 to 2.80 s, and
controller CPU from 3.53 to 3.16 s. Peak server RSS rose from 60.8 to
61.8 MiB. Inbound payload was 13.11 MB on both, outbound 11.97 and
11.27 MB. The kills caught 30 and 36 pending admission logs respectively.
Write calls before kill totaled 33.26 and 18.19 MB. These stop at different
stages of indexing and exclude recovery. Only complete waves can compare
total writes.

Repeat the 10,000-pilot distinct-ID crash tests on the revised deadline
with 2, 4 and 16 socket workers, eight repetitions per spread and worker
count. The CPU sample uses Linux process ticks and is coarse for short
bursts.

| Workers | Total wall / server CPU s | Peak MiB | Median p95 ms, simultaneous / 26 ms | Worst p95 ms, simultaneous / 26 ms | Misses in 16 runs |
| --- | ---: | ---: | ---: | ---: | ---: |
| 16 | 0.847 / 1.46 | 59.6 | 40.34 / 42.60 | 60.51 / 51.68 | 4 |
| 4 | 0.756 / 0.72 | 59.1 | 31.86 / 40.79 | 65.31 / 48.13 | 1 |
| 2 | 0.781 / 0.66 | 60.0 | 29.04 / 38.31 | 43.65 / 51.88 | 1 |

All 480,000 retries matched. Two workers had the lowest server CPU and
median p95 in both arrival patterns. One staggered burst still missed.

For complete waves, run the baseline with 16 workers and the new deadline
with 2. The tests used the explicit runtime override before making two
workers the default. Both versions used identical clients and seeds.

```sh
export REQUEST_IDS=unique WAVES=2
SPREAD_MS=1000 bash tests/soak-tls.sh 10000
SPREAD_MS=0 node tests/soak.mjs 10000
```

| Mode | Wall / server CPU s | Peak MiB | Controller / admission CPU s | Write calls / DB and WAL growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS paced baseline | 163.16 / 15.12 | 113.0 | 33.52 / 1.591 | 169.86 / 20.69 | 0.879 / 36.69 | 44.61 / 67.18, 36.04 / 45.28 |
| TLS paced updated | 163.15 / 12.60 | 108.8 | 31.62 / 1.407 | 170.55 / 20.69 | 0.879 / 36.56 | 34.13 / 42.14, 30.89 / 35.38 |
| Burst baseline | 161.29 / 5.76 | 140.7 | 13.29 / 0.161 | 124.04 / 20.01 | 0.879 / 27.34 | 37.00 / 39.56, 32.73 / 36.43 |
| Burst updated | 161.32 / 4.92 | 132.1 | 12.96 / 0.109 | 124.18 / 19.90 | 0.879 / 27.25 | 41.32 / 42.35, 33.10 / 33.27 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TLS paced baseline | 49.03 | 440.26 | 660.91 | 2.06 | 437.17 | 1.03 | 218.59 | 110.32 |
| TLS paced updated | 49.03 | 440.28 | 660.94 | 2.06 | 437.19 | 1.03 | 218.60 | 110.33 |
| Burst baseline | 49.60 | 445.36 | 668.56 | 2.08 | 442.24 | 1.04 | 221.12 | 111.60 |
| Burst updated | 49.59 | 445.27 | 668.42 | 2.08 | 442.14 | 1.04 | 221.07 | 111.58 |

Every run completed 401,496 activities, ended each wave with zero backlog
and verified 20,000 receipts and world state after restart. Paced outbound
TLS bytes fell from 41.21 to 41.06 MB. Server CPU fell 17% paced and 15%
synchronized. Worst synchronized p95 rose by 4.32 ms. Write calls include
non-file bytes and rose 0.4% paced and 0.1% synchronized. Physical writes
were zero on tmpfs. These short runs do not establish sustained SSD latency,
physical write savings, WAN overhead or VPS cost.

A final release check without a worker override ran ten simultaneous and
ten 26 ms crash tests with unique IDs. All 200,000 retries matched, 19 kills
caught a pending log, and 18 runs passed. Simultaneous median and worst p95
were 30.20 and 60.88 ms. Two simultaneous runs missed, with one split
across writer timestamps after client dispatch took 34.63 ms. The staggered
runs measured 37.44 and 44.46 ms respectively.

### Smaller pilot records and 1 KiB SQLite pages

After shared actions, adjacent pilots can have the same record and deadline
time with consecutive scheduler ordinals. Store the first ordinal and the
run length in that case. Reversed or skipped ordinals and changed deadlines
start new runs. Idle pilots with identical records can share one run. The
writer checks each record for equality. The reader requires exactly 25
pilots per packed row and checks ordinal overflow. Independent queues, retry
receipts and the order in which pilots run are unchanged.

Try LZ4 on packed rows of 512 bytes through 16 KiB and keep it only when
smaller. Scattered, divergent and oversized records can use individual rows.
The 16 MiB page cache and 12/16 MiB passive and fallback checkpoint thresholds
are unchanged. The smaller pages reduce the cost of updating sparse rows.
SQLite still uses synchronous FULL. The soak now reports row count, maximum
span, payload and page size after restart in `pilotLayout`.

#### Repeat the comparison

Use the same harness with release fleet-bench servers from 6c58f89 and this
revision. Set `AGENTIC_BIN` to each saved binary. Run in reverse order for
the second traffic pattern. Each wave exercises 10,000 pilots controlled by
100 Orgs on 100 subscribed SDK connections.

```sh
REQUEST_IDS=shared WAVES=2 SPREAD_MS=1000 bash tests/soak-tls.sh 10000 > paced.jsonl
REQUEST_IDS=shared WAVES=2 node tests/soak.mjs 10000 > burst.jsonl
node tests/soak-report.mjs paced.jsonl
node tests/soak-report.mjs burst.jsonl
for mode in shared unique; do
  REQUEST_IDS=$mode WAVES=1 node tests/soak.mjs 10000 --crash
done
```

The initial paced trials sampled journal page numbers against SQLite dbstat.
They issued 164.2 MB of write calls for the baseline, 162.3 MB with deadline
runs alone, 157.0 MB with 25 pilots per block, 133.0 MB after compression,
and 94.0 MB with 1 KiB pages. A compressed 50-pilot variant with 2 KiB pages
issued 131.2 MB. Several trials overlapped compilation. CPU varied from
6.23 to 12.84 seconds. The table below uses separate runs with the profiler
off and no concurrent compilation.

| Mode | Wall / server CPU s | Peak MiB | Controller CPU s | Write calls / DB and WAL growth MB | Pilot pages KB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced baseline | 163.13 / 13.62 | 104.6 | 32.94 | 168.26 / 20.41 | 524 | 0.203 / 36.09 | 48.39 / 53.81, 31.98 / 42.44 |
| Paced updated | 163.12 / 12.60 | 106.6 | 32.43 | 92.79 / 19.86 | 191 | 0.203 / 36.12 | 30.65 / 39.05, 26.45 / 28.79 |
| Burst baseline | 161.27 / 4.85 | 129.7 | 13.11 | 119.70 / 19.77 | 561 | 0.203 / 26.45 | 32.66 / 32.69, 23.47 / 23.52 |
| Burst updated | 161.28 / 4.55 | 130.3 | 12.47 | 67.06 / 19.19 | 189 | 0.203 / 26.31 | 32.61 / 32.79, 29.32 / 29.75 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced baseline | 49.04 | 440.33 | 661.01 | 2.06 | 437.24 | 1.03 | 218.62 | 110.34 |
| Paced updated | 49.04 | 440.37 | 661.07 | 2.06 | 437.28 | 1.03 | 218.64 | 110.35 |
| Burst baseline | 49.61 | 445.40 | 668.63 | 2.08 | 442.28 | 1.04 | 221.14 | 111.61 |
| Burst updated | 49.60 | 445.39 | 668.60 | 2.08 | 442.26 | 1.04 | 221.13 | 111.61 |

All four runs completed the same 401,496 activities with zero end-of-wave
backlog, verified world state and recovered 20,000 receipt rows apiece.
Paced outbound TLS traffic was 40.69 and 40.65 MB. Peak memory rose
2.0 MiB paced and 0.6 MiB synchronized. Linux write-call bytes include
non-file writes. Physical writes were zero on tmpfs. A separate SSD soak
shared CPU. The 45% paced and 44% burst reductions in issued bytes need
physical SSD confirmation. Sustained latency and VPS cost remain open.

Two forced kills with pending admission logs recovered all 20,000 original
replies. Receipt p95 was 32.21 ms for shared IDs and 35.06 ms for distinct
IDs. The four-worker release tests `durable_mining` and `durable_navigation`
with 10,000 pilots and no subscribers matched baseline digests of ordered
replay bytes and full world state after reopening.

### Station storage after 800,000 orders

To measure a world with populated trade histories and retained retry receipts,
run the release fleet-bench server with the same harness for each binary.

```sh
HISTORY_WAVES=80 WAVES=2 SPREAD_MS=1000 bash tests/soak-tls.sh 10000 >history.jsonl
node tests/soak-report.mjs history.jsonl
```

The 80 setup waves use synchronized commands at 50× simulation speed. Each
checks gameplay state and an empty queue. The server then restarts at normal
speed with 100 Orgs and 100 subscribed connections. Timing and traffic start
after reconnect. Two paced waves each submit 10,000 orders over one second.
A second restart verifies state and counts all 820,000 receipts. The report
uses bytes per retained receipt to project storage at the measured order
rate. History runs cannot satisfy the 24-hour gate.

Each updated station book stores its first trade time and subsequent
millisecond gaps in a typed packet compressed with LZ4. Equal timestamps
use a zero gap. The 128-trade limit, absolute times delivered to clients,
transaction boundaries and FULL synchronization are unchanged. Seed books
and packets over 16 MiB use JSON.

| Build | Wall / server CPU s | Peak MiB | Controller CPU s | Write calls / DB and WAL growth MB | Station pages KB | In / out / TLS out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Parent 6c58f89 | 152.66 / 13.81 | 112.62 | 37.31 | 189.63 / 1.95 | 207 | 0.204 / 37.43 / 41.76 | 30.59 / 41.95, 34.13 / 40.05 |
| Pilot changes 94f5b67 | 152.67 / 12.71 | 110.52 | 36.14 | 112.16 / 1.85 | 206 | 0.204 / 37.74 / 42.07 | 30.36 / 34.31, 19.20 / 26.04 |
| Plus compact books | 152.61 / 13.03 | 109.89 | 35.39 | 100.58 / 1.90 | 103 | 0.204 / 37.72 / 42.05 | 28.59 / 33.49, 27.58 / 36.80 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Parent | 52.41 | 470.54 | 706.37 | 2.20 | 467.24 | 1.10 | 233.62 | 117.91 |
| Pilot changes | 52.40 | 470.50 | 706.30 | 2.20 | 467.20 | 1.10 | 233.60 | 117.90 |
| Plus compact books | 52.42 | 470.69 | 706.58 | 2.20 | 467.38 | 1.10 | 233.69 | 117.95 |

All three completed the same 401,496 timed activities with zero backlog.
Compact books reduced write-call bytes by 10.3% versus 94f5b67 and 47.0%
versus the parent. CPU rose 0.32 seconds versus 94f5b67 and fell 0.78
seconds versus the parent. The second wave had higher p95 than 94f5b67.
These are single tmpfs trials sharing CPU with a separate SSD soak.
Write-call bytes include sockets. Physical writes and sustained latency
require separate measurements. Two forced process kills also recovered
all 10,000 replies each with shared and distinct request IDs.

Fresh worlds with compact books completed the same two waves, restarted
with 20,000 receipts and drained all work. Compared with 94f5b67 above,
paced write-call bytes rose 1.8% and burst CPU rose 0.47 seconds.
The storage benefit was concentrated in worlds with full trade histories.

| Fresh mode | Wall / server CPU s | Peak MiB | Controller CPU s | Write calls / DB and WAL growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced | 163.11 / 11.80 | 108.14 | 32.38 | 94.46 / 19.87 | 0.203 / 36.19 | 34.71 / 41.51, 33.93 / 38.16 |
| Burst | 161.31 / 5.02 | 129.73 | 13.44 | 66.30 / 18.69 | 0.203 / 26.44 | 34.07 / 34.28, 26.23 / 26.49 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Fresh paced | 49.05 | 440.39 | 661.10 | 2.06 | 437.30 | 1.03 | 218.65 | 110.36 |
| Fresh burst | 49.59 | 445.31 | 668.48 | 2.08 | 442.18 | 1.04 | 221.09 | 111.59 |

The two paced trials project 647.49 GB fresh and 714.25 GB with history
per 30 days of outbound TLS/TCP payload. With modeled IPv4 overhead the
estimates are 817.47 and 887.38 GB. These exclude initial sync, reconnects
and unrelated server traffic. The burst trial measured application bytes only.

### Distinct SDK retry keys with populated history

With 32 random hex digits per order, a WAL sample during accelerated setup
attributed about 496,000 frames to receipt pages, 358,000 to pilots and
337,000 to events. The sample used periodic dbstat page mappings on tmpfs.
Page reuse and WAL resets limit accuracy. Scattered receipt updates were
the largest measured source of page writes in this sample.

The SDK now prepends 12 hex digits of client time to the full random ID
before an intent can be saved or sent. SQLite packs the resulting 44
lowercase hex digits into 22 bytes. It compares the entire key and pilot
on every retry. No cursor, retention, validation, sync or clock rules
change. Other request IDs keep their existing behavior.

Use the same harness for both release fleet-bench binaries. Run
`REQUEST_IDS=unique` on 700635b and `REQUEST_IDS=ordered` on the new
build. Both use the same deterministic random suffixes. The ordered case
models 100 IDs generated in one millisecond per Org, distributed over the
configured spread. Clocks are aligned for this comparison. Generating
IDs is outside the receipt timer. A client generating a large backlog
ahead of time or using a skewed clock may see different locality.

```sh
# Set AGENTIC_BIN and REQUEST_IDS for each run.
HISTORY_WAVES=80 SPREAD_MS=1000 WAVES=2 bash tests/soak-tls.sh 10000
WAVES=2 node tests/soak.mjs 10000
WAVES=1 node tests/soak.mjs 10000 --crash
```

With 10,000 pilots, 100 Orgs and 100 subscribed SDK connections on tmpfs,
the paced runs recovered 820,000 receipts after restart. Both measured
two waves at normal speed. Physical writes were zero. The comparison
shares CPU with a separate SSD soak and excludes setup and final audit.

| Mode and IDs | Wall / server CPU s | Peak MiB | Controller CPU s | Write calls / DB and WAL growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced random | 152.67 / 13.52 | 122.68 | 37.77 | 170.38 / 2.17 | 0.879 / 38.41 | 28.74 / 34.50, 30.21 / 39.35 |
| Paced ordered | 152.69 / 13.28 | 109.32 | 37.07 | 99.81 / 2.22 | 1.119 / 38.39 | 20.94 / 29.85, 34.33 / 41.55 |
| Fresh burst random | 161.33 / 4.78 | 128.95 | 12.86 | 73.71 / 19.33 | 0.879 / 27.11 | 39.87 / 39.92, 29.07 / 29.24 |
| Fresh burst ordered | 161.34 / 4.95 | 139.19 | 12.50 | 71.41 / 19.30 | 1.119 / 27.22 | 35.21 / 35.33, 38.20 / 38.83 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced random | 52.40 | 470.52 | 706.33 | 2.20 | 467.22 | 1.10 | 233.61 | 117.90 |
| Paced ordered | 52.39 | 470.43 | 706.20 | 2.20 | 467.13 | 1.10 | 233.57 | 117.88 |
| Burst random | 49.59 | 445.26 | 668.41 | 2.08 | 442.14 | 1.04 | 221.07 | 111.58 |
| Burst ordered | 49.59 | 445.23 | 668.37 | 2.08 | 442.11 | 1.04 | 221.05 | 111.57 |

Each finished 401,496 timed activities with zero backlog. Fresh synchronized
runs recovered 20,000 receipts each. A forced kill with an ordered burst
pending recovered 10,000 exact replies. Paced write-call bytes (including
non-file writes) fell 41.4%. Worst paced p95 increased 4.12 ms. Burst CPU
rose 0.17 seconds and peak RSS rose 10.24 MiB. The paced runs sent 42.69
and 42.73 MB of outbound TLS traffic. Projected 30-day IPv4 outbound was
897 and 899 GB. Projected retained receipt and plan storage rose from
18.81 to 19.73 GB per 30 days. No sustained latency or SSD claim follows.

### SSD comparison with compact pilots, books and retry keys

Six sequential runs used the same Btrfs NVMe drive with no concurrent
benchmark, 10,000 active pilots, 100 Orgs and 100 subscribed connections.
All used release fleet-bench binaries, WAL with FULL sync and the 0b9d135
harness. Set `AGENTIC_BIN` to the absolute path of the selected server.
Run updated (0b9d135) then parent (6c58f89) for paced traffic. Reverse
the order for bursts. Use 700635b with random IDs and 0b9d135 with ordered
IDs for the history comparison. These model the two SDK versions with
the same random suffixes.

```sh
REQUEST_IDS=shared WAVES=2 SPREAD_MS=1000 bash tests/soak-tls.sh 10000
REQUEST_IDS=shared WAVES=2 node tests/soak.mjs 10000
REQUEST_IDS=unique HISTORY_WAVES=80 WAVES=2 SPREAD_MS=1000 bash tests/soak-tls.sh 10000
REQUEST_IDS=ordered HISTORY_WAVES=80 WAVES=2 SPREAD_MS=1000 bash tests/soak-tls.sh 10000
```

Linux process writes count bytes charged to the server by the kernel.
They include filesystem effects and exclude other processes and the
shutdown checkpoint. They do not measure NAND wear. Write calls include
non-file traffic. Growth includes the database and WAL. In and out count
application payload. The last column extrapolates the two measured waves
at a constant rate for 30 days.

| Run | Wall / CPU s | Peak MiB | Controller CPU s | Process writes / write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave | Writes TB / 30 days |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced parent | 163.16 / 15.04 | 107.86 | 33.30 | 350.18 / 166.32 / 20.29 | 0.20 / 35.81 | 56.30 / 77.85, 44.09 / 50.31 | 5.56 |
| Paced updated | 163.12 / 15.50 | 105.92 | 34.54 | 271.13 / 94.10 / 19.88 | 0.20 / 36.19 | 37.49 / 69.24, 24.20 / 32.33 | 4.31 |
| Burst parent | 161.32 / 5.54 | 133.07 | 13.15 | 182.08 / 119.45 / 19.77 | 0.20 / 26.44 | 32.12 / 32.86, 29.20 / 29.67 | 2.93 |
| Burst updated | 161.28 / 5.79 | 126.71 | 13.65 | 119.37 / 68.48 / 19.15 | 0.20 / 26.29 | 35.78 / 35.95, 29.43 / 29.67 | 1.92 |
| History random | 152.66 / 16.70 | 124.82 | 39.05 | 420.93 / 169.19 / 2.18 | 0.88 / 37.85 | 71.74 / 99.36, 37.78 / 54.33 | 7.15 |
| History ordered | 152.69 / 16.72 | 111.67 | 38.43 | 314.96 / 104.56 / 2.29 | 1.12 / 38.48 | 23.57 / 27.36, 25.13 / 31.97 | 5.35 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced parent | 49.03 | 440.25 | 660.89 | 2.06 | 437.16 | 1.03 | 218.58 | 110.32 |
| Paced updated | 49.05 | 440.38 | 661.08 | 2.06 | 437.29 | 1.03 | 218.64 | 110.35 |
| Burst parent | 49.59 | 445.27 | 668.43 | 2.08 | 442.15 | 1.04 | 221.07 | 111.58 |
| Burst updated | 49.60 | 445.40 | 668.62 | 2.08 | 442.27 | 1.04 | 221.14 | 111.61 |
| History random | 52.40 | 470.53 | 706.34 | 2.20 | 467.23 | 1.10 | 233.61 | 117.91 |
| History ordered | 52.39 | 470.44 | 706.21 | 2.20 | 467.14 | 1.10 | 233.57 | 117.88 |

Each run completed 401,496 timed activities, ended each wave with zero
backlog and verified state after restart. Fresh runs recovered 20,000
receipt rows each. History runs recovered 820,000 each, including setup.
The updated server cut process writes by 23% paced and 34% synchronized
versus the parent. Server CPU rose 0.46 and 0.25 seconds respectively.
Worst burst p95 increased 3.66 ms. The paced first wave still had a
69.24 ms p99. With populated history, ordered IDs cut process writes by
25% versus random IDs. Retained receipts and plans project to 19.78 GB
per 30 days versus 18.80 GB. Outbound TLS/TCP payload projects to 647 GB
for updated paced and 730 GB for ordered history, or 816 and 909 GB
including modeled IPv4 overhead.

All six updated waves had receipt p95 below 50 ms. These pairs do not
establish a sustained latency bound or the cost of hosting on a shared
VPS. An earlier 24-hour attempt on b5610fd was stopped after 120 waves.
Of those, 56 missed 50 ms p95, peaking at 204.04 ms. It shared CPU with
other tests for part of the run and did not reach the final restart audit.

The subsequent 24-hour run on 0b9d135 missed 50 ms receipt p95 in four
of the first 14 waves. Worst p95 was 54.74 ms. Linux server writes
projected to 4.54 TB per 30 days of active waves. Every queue drained.
This partial sample excludes restart verification. A wait-channel sampler
started in wave two. Some later waves shared CPU with the low-priority
tmpfs tests below. The first miss preceded those tests.

### Reusing literal field names in the JavaScript decoder

Many public district updates in gameplay v1 contain the same unnumbered
keys. The reader checks a fixed set of public schema strings by length
and first and last byte, then verifies every interior byte. Other names
still pass through strict UTF-8 decoding. This retains no per-connection
strings and changes neither the protocol nor the subscription scope.

Replaying 5,176 captured payloads into 100 fleet clients produced the
same digest over all 40,217 decoded frames. Eight alternating pairs of
Node processes each ran one digest pass and five timed passes. The median
of per-process medians dropped from 186 to 164.5 ms elapsed and from
247.5 to 227 ms CPU. Median sampled RSS rose from 343.5 to 353 MiB.
This includes the test harness and repeated creation of fleets.

For the socket comparison use the shared-ID commands in the SSD section
on tmpfs, with 0b9d135 as the server for both clients. Use examples/
from 7aad07d then the updated client for paced traffic and reverse the
order for synchronized traffic. Both run at nice 14 alongside the SSD
trial. Each recovered 20,000 receipts with identical counts across
401,496 activities and zero backlog. Physical writes were zero on tmpfs.

| Client | Wall / server CPU s | Peak server MiB | Controller CPU s | Write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced previous | 163.12 / 13.78 | 106.18 | 32.97 | 90.56 / 15.91 | 0.203 / 35.87 | 39.04 / 44.15, 38.96 / 52.02 |
| Paced updated | 163.10 / 12.92 | 106.57 | 33.44 | 94.05 / 19.88 | 0.203 / 35.95 | 29.83 / 33.95, 35.47 / 38.52 |
| Burst previous | 161.37 / 4.78 | 132.50 | 12.83 | 67.15 / 18.95 | 0.203 / 26.35 | 31.64 / 31.69, 26.54 / 26.83 |
| Burst updated | 161.26 / 4.92 | 130.13 | 12.95 | 66.73 / 18.71 | 0.203 / 26.53 | 20.65 / 21.49, 25.83 / 26.39 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced previous | 49.04 | 440.36 | 661.05 | 2.06 | 437.27 | 1.03 | 218.63 | 110.35 |
| Paced updated | 49.05 | 440.43 | 661.15 | 2.06 | 437.34 | 1.03 | 218.67 | 110.36 |
| Burst previous | 49.57 | 445.13 | 668.21 | 2.08 | 442.00 | 1.04 | 221.00 | 111.54 |
| Burst updated | 49.61 | 445.45 | 668.70 | 2.08 | 442.33 | 1.04 | 221.16 | 111.62 |

Paced TLS traffic was 40.27 and 40.40 MB respectively. Controller CPU
rose slightly in both socket trials despite lower CPU in isolated replay.
These short pairs do not establish sustained latency on SSD.

### Commit queued orders with the last due group

Compared with b7eb146, when small submissions arrive with work already
due, the last group of settled actions and the new orders share one FULL
commit. Larger staged bursts still follow their admission log path.
Result feeds use the original settlement time. The failpoint test
`admission_and_last_due_group_commit_and_recover_together` verifies
rollback, one clock update, matching feed and event bytes and retries
after reopen.

Using the shared-ID SSD commands above with b7eb146 clients, run combined
then previous for paced A, previous then combined for both burst and paced
B. All six runs used 10,000 pilots and 100 subscribed Orgs, finished
401,496 activities, drained the queues and recovered 20,000 receipts each.
A low-priority test build shared CPU with part of the second previous
paced run. Both paced pairs reduced process writes (8% and 4%). The
second pair had worse latency and CPU on the combined build. Burst writes
rose 3%. No sustained latency improvement is established by these pairs.

| Run | Wall / CPU s | Peak MiB | Controller CPU s | Process writes / write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave | Writes TB / 30 days |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced A previous | 163.10 / 15.73 | 109.08 | 36.08 | 285.52 / 94.20 / 19.86 | 0.20 / 35.94 | 40.90 / 59.45, 41.91 / 46.68 | 4.54 |
| Paced A combined | 163.11 / 14.99 | 106.58 | 33.49 | 262.44 / 93.58 / 19.86 | 0.20 / 35.79 | 33.50 / 42.42, 26.72 / 35.17 | 4.17 |
| Burst previous | 161.28 / 5.72 | 133.92 | 13.22 | 119.74 / 69.09 / 19.14 | 0.20 / 26.45 | 22.05 / 22.50, 34.66 / 34.72 | 1.92 |
| Burst combined | 161.32 / 5.57 | 129.46 | 12.65 | 123.32 / 66.79 / 18.64 | 0.20 / 26.42 | 24.57 / 25.32, 32.31 / 32.48 | 1.98 |
| Paced B previous | 163.12 / 12.52 | 105.67 | 29.22 | 283.49 / 94.40 / 19.93 | 0.20 / 36.27 | 35.27 / 39.08, 18.91 / 22.46 | 4.5 |
| Paced B combined | 163.15 / 15.08 | 106.73 | 33.86 | 270.77 / 93.35 / 19.89 | 0.20 / 35.92 | 41.98 / 48.42, 31.12 / 37.67 | 4.3 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced A previous | 49.05 | 440.42 | 661.15 | 2.06 | 437.33 | 1.03 | 218.67 | 110.36 |
| Paced A combined | 49.05 | 440.39 | 661.09 | 2.06 | 437.30 | 1.03 | 218.65 | 110.35 |
| Burst previous | 49.60 | 445.40 | 668.62 | 2.08 | 442.27 | 1.04 | 221.14 | 111.61 |
| Burst combined | 49.59 | 445.28 | 668.44 | 2.08 | 442.15 | 1.04 | 221.08 | 111.58 |
| Paced B previous | 49.04 | 440.37 | 661.07 | 2.06 | 437.28 | 1.03 | 218.64 | 110.35 |
| Paced B combined | 49.04 | 440.29 | 660.95 | 2.06 | 437.20 | 1.03 | 218.60 | 110.33 |

## Fifteen-minute retry retention

The server checks the [request timestamp](guide.md#retrying-orders-and-edits)
before looking up a response. At age 900,000 ms, the ID is rejected even
if the row is still present. Keys sort by timestamp. A background task
checks the oldest key once a second, then deletes up to 512 rows per
transaction with 25 ms between full chunks. Each deletion commits an
inclusive cutoff in the same transaction to prevent reuse after a clock
rollback or restart. Empty checks write nothing. A shared action plan
survives until its last queue and receipt are both gone. SQLite can reuse
freed pages without shrinking the file. This bounds retention by recent
order volume. It does not eliminate cumulative writes.

Run `AGENTIC_BIN=target/release/agentic-space node tests/receipt-expiry.mjs`
with the release fleet-bench build. The test ages IDs without changing
the server clock. On tmpfs it removed 10,000 synchronized receipts
within 1.56 seconds of expiry while all 10,000 queues were still active.
It also checks retries, edits, mixed results, refresh and restart.
This is a correctness test. Measure storage and write rates with the
real-time workload above over multiple expiration cycles.

### Short SSD comparison before cleanup

Compared 72f2ebd with the expiry build on the same local i5-12600K,
Btrfs SSD and FULL WAL settings. Both ran the same timestamped shared
keys, 10,000 pilots, 100 Orgs and 100 subscribed SDK connections. Each
two-wave run completed 401,496 actions with zero backlog, identical
activity counts and 20,000 receipts verified after restart. Paced TLS
spread submissions over one second. Synchronized bursts used direct
loopback. Traffic columns show application MB. CPU is server time unless
labelled controller. Process writes are Linux write_bytes, write calls
are wchar and growth includes SQLite and WAL. The controller shared the
host. Some low-priority tests ran concurrently on tmpfs. One pair per
schedule cannot establish a latency improvement.

| Run | Wall / CPU s | Peak MiB | Controller CPU s | Process writes / write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave | Writes TB / 30 days |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced parent | 163.14 / 15.18 | 111.01 | 34.40 | 275.99 / 94.28 / 20.16 | 0.21 / 35.92 | 46.23 / 68.36, 46.63 / 57.51 | 4.38 |
| Paced expiry | 163.13 / 14.24 | 108.95 | 32.58 | 267.84 / 98.08 / 20.38 | 0.21 / 36.37 | 25.14 / 34.47, 28.90 / 31.36 | 4.26 |
| Burst parent | 161.32 / 6.02 | 132.65 | 13.55 | 125.75 / 69.02 / 19.18 | 0.21 / 26.53 | 35.52 / 36.52, 28.21 / 28.78 | 2.02 |
| Burst expiry | 161.26 / 5.98 | 130.82 | 13.28 | 125.15 / 69.73 / 19.69 | 0.21 / 26.43 | 22.42 / 22.74, 35.33 / 35.46 | 2.01 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced parent | 49.04 | 440.30 | 660.96 | 2.06 | 437.21 | 1.03 | 218.60 | 110.33 |
| Paced expiry | 49.04 | 440.33 | 661.01 | 2.06 | 437.24 | 1.03 | 218.62 | 110.34 |
| Burst parent | 49.59 | 445.26 | 668.42 | 2.08 | 442.14 | 1.04 | 221.07 | 111.58 |
| Burst expiry | 49.61 | 445.44 | 668.68 | 2.08 | 442.31 | 1.04 | 221.16 | 111.62 |

With the two extra plan indexes, the pages for receipts, plans and
their indexes increased from 962,560 to 1,336,320 bytes in the paced pair.
Estimated monthly IPv4 outbound including TLS went from 819 to 826 GB.
Both samples ended before routine expiry. Use the sustained run to measure
cleanup costs. The progress report includes the latest and peak retained
receipt counts sampled at the end of each wave. Final verification checks
each cohort after restart.

### First natural expiry cycles on SSD

The first 14 completed waves of the 24-hour paced TLS run on 89c3eff
covered 1,141.43 active seconds. The same 100 subscribed Orgs submitted
140,000 orders. Waves 11–14 each ended with 110,000 receipts. A read-only
sample during wave 14 found eleven groups of 10,000, aged 31–847 seconds,
and 8.14 MB of receipt, plan and related index pages including live queues.
SQLite plus WAL measured 29.69 MB after wave 11 and 30.28 MB after wave 14.
These early observations do not establish a long-term size ceiling.

Worst wave receipt p95 / p99 was 38.24 / 49.36 ms. The slowest individual
receipt took 51.04 ms. All queues drained. Server CPU was 117.19 seconds,
peak RSS 120.90 MiB, process writes 2,025.41 MB (4.60 TB per 30 days),
write calls 724.41 MB, growth 27.53 MB and application traffic 1.50 MB in
and 237.56 MB out. These active-wave counters exclude setup, time between
waves, transport overhead and final restart verification.

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| First 14 waves | 49.06 | 440.52 | 661.30 | 2.06 | 437.43 | 1.03 | 218.72 | 110.39 |
| First 60 waves | 49.99 | 448.83 | 673.76 | 2.10 | 445.68 | 1.05 | 222.84 | 112.47 |

The same run stopped after 60 completed waves to free the SSD for the
early-reply comparison. Wave 52 missed the receipt target at 50.83 ms
p95. Across all waves the worst p99 was 66.02 ms and the maximum was
68.76 ms. The worst wave p95 upper bounds from due time to SDK were
118.66 ms for Dock and 172.35 ms for Deposit. Each combines scheduling
and delivery, so it cannot isolate either release target. Other local
compilation and tmpfs tests shared CPU during parts of this run.

Over 4,801.34 active seconds the server used 434.27 CPU seconds and
125.29 MiB peak RSS. Process writes reached 9,266.07 MB (5.00 TB per
30 days), write calls 3,217.61 MB and application traffic 6.42 MB in
and 1,021.95 MB out. Database plus WAL grew by 28.85 MB to 31.59 MB.
Waves 11–60 ended with 110,000 receipts each. All queues drained.
This partial run did not reach the final restart audit.

### Reusing the clock and replay cleanup statements

The writer prepares the same clock update on every commit and deletes
old replay blocks after the visible cursor exceeds 100,000. Reuse those
two SQLite statements on the writer connection. Each execution binds
the current parameters and still checks the previous cursor and pending
admission log. FULL synchronization, transaction boundaries, replay
retention and the on-disk format are unchanged.

For sparse admissions on Linux, run
`cargo run --release --locked --features fleet-bench --example scattered`.
For the parent (470acee), use the same example and corrected fixture.
The test seeds 100 Orgs with 100 pilots each. It completes a common
undock, then measures 10,000 individual, durable queue appends with the
simulation clock held fixed. The first case appends to one pilot per
Org. The second rotates across all pilots. Each case compares state
before and after restart. There are no connections or subscribers.
This measures the writer alone. It stops before the replay limit.

Local i5-12600K, release, tmpfs, two trials in opposite order. The same
machine ran the SSD soak. Total time sums the individual submission
durations in microseconds. The table reports milliseconds for the sum.
Write calls use Linux wchar. This test cannot measure physical writes.

| Pilot selection | Build | Total ms | p95 µs | p99 µs | Write calls MB |
| --- | --- | ---: | ---: | ---: | ---: |
| Fixed | Parent | 186.33 / 195.75 | 35 / 36 | 39 / 42 | 95.36 |
| Fixed | Cached | 172.35 / 176.02 | 34 / 35 | 40 / 41 | 95.36 |
| Rotating | Parent | 222.86 / 229.28 | 39 / 40 | 43 / 47 | 98.65 |
| Rotating | Cached | 200.95 / 205.41 | 37 / 38 | 41 / 44 | 98.65 |

A separate experiment raised the packed row span from 25 to 100 pilots.
With statement reuse, rotating submissions took 244.19 / 239.62 ms
and wrote 95.95 MB. The larger span saved bytes at the expense of
scattered updates. The server retains the 25-pilot layout.

### Sending committed receipts before feed preparation

The SQLite writer hands a successful result to the waiting socket task
immediately after its commit. It can then build sensor, market and pilot
feeds while the socket worker encodes and flushes the response. A batch
joined to a settlement transaction gets the same ordering. A retry can
reuse an already committed receipt. Eligible bursts of at least 500
orders still use the durable admission log before indexing. No new
thread, extra commit or asynchronous durability mode is required.
Consumers should wait for the accepted revision in their SDK cache
before relying on that state.

To check the order of operations, run
`cargo test small_receipts_follow_commit_and_precede_feed_work`.
The test aborts a transaction, then verifies the committed rows from
a second SQLite connection inside the acknowledgment callback, before
feed delivery. It covers a standalone batch, a combined settlement,
retries and restart.

For a forced-restart comparison use the same tmpfs release setup,
100 subscribed Orgs and shared keys. Run eight pairs per schedule,
alternating which build runs first. Set `AGENTIC_BIN` to each binary
and `SPREAD_MS` to 1000 or 0 with
`WAVES=1 node tests/soak.mjs 10000 --crash`. Each test kills the
server after all replies, recovers and verifies 10,000 exact retries.
The baseline is fda14f1. Timing ends at acknowledgment, so the output
may omit work still pending on the writer. Measurements are medians
across the eight runs per build, except the worst p95 column.

| Schedule | Receipt timing | p50 / p95 / p99 ms | Worst p95 ms | Wall / CPU s | Peak MiB | Write calls / growth MB | In / out MB |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced | After feeds | 9.96 / 25.43 / 33.73 | 33.81 | 1.004 / 0.27 | 44.63 | 7.14 / 7.13 | 0.107 / 3.33 |
| Paced | Before feeds | 7.49 / 20.00 / 23.97 | 26.70 | 1.000 / 0.29 | 44.64 | 7.12 / 7.12 | 0.107 / 3.26 |
| Burst | Parent | 17.07 / 23.27 / 23.62 | 34.68 | 0.028 / 0.040 | 49.18 | 0.11 / 0.11 | 0.107 / 0.039 |
| Burst | Updated | 18.56 / 22.99 / 23.21 | 30.08 | 0.030 / 0.035 | 49.21 | 0.11 / 0.11 | 0.107 / 0.039 |

Paced p95 improved in five of eight pairs. Burst p95 improved in four.
The paced CPU increase and shared host scheduling make the size of any
sustained improvement uncertain. These local tests exclude physical SSD
latency, WAN overhead and action completion.

#### Matched mixed activity with committed replies

On the same i5-12600K and tmpfs, run the two-wave shared-ID commands
from the 1 KiB page comparison. Parent is 470acee, cache is fda14f1,
early reply is 4423861 including statement reuse. Run paced TLS in
cache, parent order, then direct bursts in parent, cache, early reply
order, then paced TLS with early reply. The 100 subscribed connections
controlled 10,000 pilots. All six runs completed the same 401,496 actions,
drained queues and recovered 20,000 receipts after restart. Traffic is
application data. Linux reports zero physical writes for tmpfs. CPU was
shared with the ongoing SSD test and some shorter restart trials.

| Run | Wall / CPU s | Peak MiB | Controller CPU s | Process writes / write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced parent | 163.12 / 13.27 | 108.85 | 30.93 | 0.00 / 96.70 / 20.33 | 0.21 / 35.94 | 31.36 / 39.38, 44.38 / 48.92 |
| Paced cache | 163.12 / 8.60 | 107.62 | 25.79 | 0.00 / 99.37 / 17.02 | 0.21 / 36.08 | 40.42 / 43.25, 23.78 / 27.42 |
| Paced early reply | 163.11 / 13.18 | 109.91 | 32.18 | 0.00 / 98.38 / 16.96 | 0.21 / 35.38 | 40.40 / 67.53, 20.67 / 25.90 |
| Burst parent | 161.29 / 5.20 | 130.76 | 13.19 | 0.00 / 69.36 / 19.74 | 0.21 / 26.26 | 19.57 / 20.34, 32.85 / 34.79 |
| Burst cache | 161.27 / 5.43 | 133.54 | 13.37 | 0.00 / 69.78 / 19.56 | 0.21 / 26.44 | 21.86 / 22.60, 28.02 / 28.25 |
| Burst early reply | 161.29 / 5.18 | 130.64 | 13.24 | 0.00 / 70.60 / 20.01 | 0.21 / 26.25 | 21.38 / 21.67, 27.31 / 27.44 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Paced parent | 49.04 | 440.37 | 661.06 | 2.06 | 437.28 | 1.03 | 218.64 | 110.35 |
| Paced cache | 49.04 | 440.36 | 661.05 | 2.06 | 437.27 | 1.03 | 218.63 | 110.35 |
| Paced early reply | 49.05 | 440.38 | 661.08 | 2.06 | 437.29 | 1.03 | 218.64 | 110.35 |
| Burst parent | 49.60 | 445.35 | 668.55 | 2.08 | 442.23 | 1.04 | 221.11 | 111.60 |
| Burst cache | 49.61 | 445.41 | 668.64 | 2.08 | 442.29 | 1.04 | 221.14 | 111.61 |
| Burst early reply | 49.60 | 445.37 | 668.58 | 2.08 | 442.25 | 1.04 | 221.12 | 111.60 |

Compared with the parent, the worst per-wave receipt p95 fell from
44.38 to 40.40 ms paced and 32.85 to 27.31 ms for bursts. Paced p99
increased to 67.53 ms in the first wave. The cache-only CPU result was
unusually low, with comparable elapsed time and activity counts.
One sample per mode cannot establish a sustained CPU or latency gain.

### Locating slow queue receipts

Use the timing feature only for diagnostics. The standard performance run
uses the fleet-bench release without timing, with the default inline relay.

```sh
cargo build --locked --release --features admission-timing --bin agentic-space
export AGENTIC_BIN="$PWD/target/release/agentic-space"
AGENTIC_BENCH_TIMING=1 SPREAD_MS=1000 WAVES=2 bash tests/soak-tls.sh 10000 >paced.jsonl 2>paced.log
node tests/admission-timing.mjs paced.log
AGENTIC_BENCH_TIMING=1 WAVES=2 node tests/soak.mjs 10000 >burst.jsonl 2>burst.log
node tests/admission-timing.mjs burst.log
node --test tests/admission-timing.test.mjs
```

The report joins each Org's first pilot and acceptance timestamp to its
writer group, and uses socket order within each pilot across waves. It
expects one request per Org per wave. It subtracts elapsed durations, so
clock offsets between processes do not matter. Inspect individual rows
when explaining a slow reply. Percentiles across columns cannot be added.

* Encode and decode include SDK work before sending and after the reply
  arrives, including dispatch.
* Queue includes batching, waiting on prior groups and acquiring the store.
* Commit sums SQLite commit calls during admission, including catch-up
  transactions. It can include checkpoint work and descheduling. Other
  time in the writer before releasing replies appears under writer.
* Socket includes request parsing, scheduling and response encoding outside
  the writer. Transport covers the remaining time, including socket queues,
  flushing, the relay and the client event loop.
* The crash test retries after restart. Those extra writer records have no
  matching first-attempt measurements and are counted separately.

Set `SOAK_TLS_WORKER=1` to run the same TLS listener in a separate Node
worker. The controller's process CPU still includes the relay. Compare
both modes on the same build and filesystem. Leave the variable unset for
historical comparisons. Both still run all SDKs on a single event loop.

Eight alternating pairs on local tmpfs used the diagnostic release with
`AGENTIC_BENCH_TIMING=1 SPREAD_MS=1000 WAVES=1 bash tests/soak-tls.sh 10000 --crash`.
Each trial killed the server after 100 subscribed Orgs received their
replies. All 160,000 pilot retries matched after restart. The trial skips
gameplay observers and ends before measuring sustained activity or backlog.
Values are medians across trials, with latency percentiles taken per trial.

| Relay | Wall / server CPU s | Controller admission CPU s | Server peak MiB | Write calls / growth MB | In / out MB | Receipt p95 / p99 ms | Transport p95 ms | Commit p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Inline | 1.000 / 0.245 | 0.819 | 42.91 | 6.75 / 6.74 | 0.107 / 3.196 | 29.21 / 38.00 | 16.92 | 0.37 |
| Worker | 0.999 / 0.285 | 1.072 | 43.30 | 7.27 / 7.26 | 0.107 / 3.282 | 17.55 / 27.27 | 8.20 | 0.36 |

The worker cut p95 in all eight pairs but used more CPU. Median distinct
writer timestamps rose from 85 to 95.5 as arrival spacing changed.
This shows sensitivity to the load generator. It cannot attribute a
specific SSD stall or establish a production improvement. Concurrent local
benchmarks shared CPU. Process disk writes were zero on tmpfs.

### SSD comparison of durable receipt timing

Six sequential release runs used the same local i5-12600K, Btrfs SSD,
FULL WAL, shared IDs, 10,000 pilots and 100 subscribed Orgs. Each run
completed two real-time waves with the same 401,496 actions, no batches
left queued after either wave and a successful restart audit. Use the
commands above, omitting the timing variable for the parent (7c2feec)
and early reply (0df13ca). Paced TLS used the inline relay. Synchronized
bursts used direct WebSockets. The rows follow execution order.
Traffic counts application payload. The projections extrapolate Linux
process writes and omit the shutdown checkpoint.

| Build and traffic | Wall / server CPU s | Peak MiB | Controller CPU s | Process writes / write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave | Writes TB / 30 days |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Timing paced | 163.12 / 15.98 | 108.64 | 34.49 | 278.16 / 100.07 / 17.17 | 0.21 / 36.19 | 26.25 / 29.86, 33.08 / 48.34 | 4.42 |
| Early reply paced | 163.10 / 15.70 | 107.65 | 34.14 | 286.17 / 97.64 / 20.59 | 0.21 / 35.66 | 30.78 / 33.19, 31.28 / 45.77 | 4.55 |
| Parent paced | 163.09 / 15.57 | 108.71 | 35.53 | 275.65 / 98.85 / 18.83 | 0.21 / 35.79 | 39.62 / 42.72, 43.87 / 47.15 | 4.38 |
| Parent burst | 161.28 / 5.89 | 128.88 | 13.54 | 120.57 / 70.57 / 19.77 | 0.21 / 26.55 | 37.80 / 38.43, 37.83 / 37.88 | 1.94 |
| Early reply burst | 161.29 / 5.89 | 131.65 | 13.39 | 123.97 / 70.01 / 19.67 | 0.21 / 26.44 | 23.34 / 23.61, 31.02 / 31.34 | 1.99 |
| Timing burst | 161.27 / 5.95 | 130.66 | 13.48 | 124.03 / 69.66 / 19.58 | 0.21 / 26.43 | 24.51 / 24.82, 28.66 / 28.99 | 1.99 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Timing paced | 49.04 | 440.36 | 661.06 | 2.06 | 437.27 | 1.03 | 218.64 | 110.35 |
| Early reply paced | 49.05 | 440.42 | 661.15 | 2.06 | 437.33 | 1.03 | 218.67 | 110.36 |
| Parent paced | 49.05 | 440.43 | 661.16 | 2.06 | 437.34 | 1.03 | 218.67 | 110.37 |
| Parent burst | 49.60 | 445.38 | 668.58 | 2.08 | 442.25 | 1.04 | 221.13 | 111.60 |
| Early reply burst | 49.60 | 445.37 | 668.57 | 2.08 | 442.24 | 1.04 | 221.12 | 111.60 |
| Timing burst | 49.61 | 445.42 | 668.65 | 2.08 | 442.29 | 1.04 | 221.15 | 111.62 |

The worse of two per-wave p95s fell from 43.87 to 31.28 ms paced and
37.83 to 31.02 ms synchronized. Process writes increased by 3.8% paced
and 2.8% synchronized compared with the parent. The timing build added
0.28 and 0.06 server CPU seconds respectively compared with early reply.
One run per condition cannot establish sustained gains or isolate noise.

Both timing runs matched all 200 requests apiece. The slowest paced
request took 61.89 ms. Queueing accounted for 20.39 ms, other writer
work 9.00 ms, SQLite commit 3.47 ms, socket work 0.48 ms, transport
28.38 ms and SDK encoding and decoding 0.17 ms. This was the only
request over 50 ms in either timing run. The synchronized maximum was
29.25 ms. These short samples cannot rule out longer storage stalls.

### Production deadline pages

Each production deadline still stores its complete ordered queue in the
world transaction. The writer now uses the pilot record codec and updates
an existing timestamp in place. Recovery decodes the queue before normal
world validation. The SDK sees the original job objects. The mixed job
test checks all six variants in order after reopening the database and
rejects a truncated queue. The assembly test also covers an aborted
checkpoint, retry and completion after restart.

Compare 5584891 and the updated writer using the same temporary filesystem.

```sh
cargo test --release --locked --features fleet-bench --lib production_deadline_writes -- --ignored --nocapture
```

The isolated test checkpoints 10,000 production jobs across 5,000
timestamps in 690 FULL commits. Each deadline gets a second job in the
next transaction and is removed after 64 groups. This synthetic workload
measures persistence only. It has no network clients or simulated pilot
actions. Automatic checkpointing is disabled only in this test to count
every frame from WAL length. The test checks recovered state after all
buckets drain. Each of two series used ten alternating pairs of prebuilt
release test binaries on tmpfs. Both series wrote exactly 5,916 frames
(6,200,000 bytes) before and 5,205 (5,454,872 bytes) after, down 12%.
Process disk writes were zero on tmpfs.

| Writer | Median write loop ms, series 1 / 2 | Whole process wall ms | Whole process CPU ms | Peak MiB, series 2 |
| --- | ---: | ---: | ---: | ---: |
| JSON | 16.37 / 18.12 | 23.76 / 25.48 | 23.48 / 25.14 | 8.57 |
| Typed | 15.07 / 15.33 | 22.28 / 22.90 | 22.01 / 22.58 | 8.68 |

CPU includes setup, recovery and test runner overhead. Peak RSS was
measured per child in the second series. This isolates the production
table workload. Physical SSD write savings remain unmeasured.

### Mixed activity with typed production queues

The same i5-12600K and tmpfs hosted four sequential fleet-bench runs.
CPU was shared with a separate SSD soak. Use the two-wave commands in
the SSD comparison with timing disabled, shared IDs and the default
inline TLS relay for paced traffic. Each build processed the same 401,496
actions per run with 10,000 pilots and 100 subscribed Orgs. All queues
drained and all four restart checks passed. Application traffic excludes
transport overhead. Process writes were zero on tmpfs. Write calls
include socket and file traffic.

| Build and traffic | Wall / server CPU s | Peak MiB | Controller CPU s | Write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON pace | 163.07 / 11.70 | 106.01 | 31.59 | 97.65 / 20.29 | 0.21 / 36.23 | 14.29 / 17.47, 27.40 / 33.00 |
| Typed pace | 163.14 / 11.95 | 111.14 | 32.50 | 98.81 / 16.86 | 0.21 / 36.02 | 23.08 / 24.23, 31.03 / 36.75 |
| Typed burst | 161.24 / 5.42 | 132.00 | 13.27 | 68.06 / 19.27 | 0.21 / 26.29 | 18.55 / 18.81, 38.01 / 38.45 |
| JSON burst | 161.33 / 4.92 | 135.26 | 12.50 | 69.50 / 19.76 | 0.21 / 26.32 | 38.53 / 39.13, 31.86 / 32.34 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON pace | 49.06 | 440.49 | 661.25 | 2.06 | 437.40 | 1.03 | 218.70 | 110.38 |
| Typed pace | 49.04 | 440.31 | 660.98 | 2.06 | 437.22 | 1.03 | 218.61 | 110.33 |
| Typed burst | 49.62 | 445.50 | 668.77 | 2.08 | 442.38 | 1.04 | 221.19 | 111.64 |
| JSON burst | 49.59 | 445.25 | 668.39 | 2.08 | 442.12 | 1.04 | 221.06 | 111.57 |

In this single mixed comparison, server CPU rose by 0.25 s paced and
0.50 s synchronized. Write-call bytes rose 1.2% paced and fell 2.1%
synchronized. Different grouping and checkpoint timing affect totals.
To separate storage behavior from arrival jitter, repeat with a fixed
simulation schedule and no socket traffic.

### Fixed industrial schedule

Use the same updated example on 5584891 and 417d6ed. Run three alternating
pairs per mode. Shared IDs let the pilot-scoped requests use a common
timestamp, independent of how fast the host constructs the requests.

```sh
cargo build --locked --release --features fleet-bench --example frontier_load
REQUEST_IDS=shared target/release/examples/frontier_load paced
REQUEST_IDS=shared target/release/examples/frontier_load
```

The example advances logical time directly with 100 groups of 100 pilots,
spaced by 2 ms or at one timestamp. It checks 5,000 fills, 5,000 builds,
10,000 plates delivered, 25,000 ore consumed and 26,250 ore returned
including the bonus across the field and regional reserves after restart.
All 12 runs ended with zero backlog. Medians on tmpfs follow. No clients
or subscribers connected. Process disk writes were zero. Write calls
count bytes issued during the simulation, excluding setup and restart.
Admission and advance times measure direct store calls.

| Mode | Wall / CPU s | Peak KiB | Write calls / growth MB | Admission p95 / p99 ms | Advance p95 / p99 ms | Fills and builds per second each |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| JSON paced | 0.495 / 0.50 | 54,148 | 97.330 / 23.924 | 0.581 / 0.629 | 0.319 / 0.869 | 10,101 |
| Typed paced | 0.481 / 0.49 | 54,476 | 96.598 / 23.948 | 0.544 / 0.603 | 0.315 / 0.860 | 10,395 |
| JSON synchronized | 0.404 / 0.40 | 41,992 | 47.139 / 20.363 | 0.544 / 0.583 | 32.44 / 83.78 | 12,376 |
| Typed synchronized | 0.397 / 0.40 | 41,936 | 45.680 / 20.141 | 0.570 / 0.909 | 36.06 / 79.79 | 12,594 |

Write-call bytes repeated exactly within each condition. The reduction
was 0.75% paced and 3.10% synchronized. The synchronized advance p95
rose by 3.62 ms. These totals show how much smaller the effect is across
the industrial workload than for the isolated table.

### Indexed checks for repeat fleets

For at least 32 orders, the writer can rule out prior receipts with
one indexed lookup in the same SQLite transaction. A shared ID needs
only the range of pilot IDs in the group. With different IDs, any
receipt at or after the earliest client timestamp triggers the normal
individual checks. This is conservative for clock skew and equal
timestamps. Malformed keys also take the normal path. The general
writer requires strictly increasing pilot IDs to avoid missing a retry
inserted earlier in the transaction. Staged bursts already enforce
unique pilots. Receipt expiry, insertion, recovery and FULL commits
are unchanged.

Compare a53eb5e with 63162b1 on one filesystem. The repeat benchmark
creates 10,000 pilots without sockets and holds simulation time fixed.
One warm-up wave establishes the first queue revision. Each measured
wave appends two actions per pilot. The 110,000 accepted requests are
intentional backlog. Reopening and replaying the first group must return
identical receipts without advancing the cursor.

```sh
cargo run --release --locked --features fleet-bench --example receipt_probe
```

First series of three alternating pairs on local tmpfs. Each row shows
medians over three trials, each with ten measured waves. Shared IDs are
identical across pilots in each wave. Distinct IDs share a timestamp
and have deterministic pilot-specific suffixes. The 100-order case
has 1,000 groups per trial. The 10,000-order case has ten, so both
upper percentiles equal its maximum. Receipt time ends at the durable
callback. Indexed time also includes applying the staged log. Neither
includes network or SDK work.

| Group and IDs | Receipt total ms, old / new | Receipt p95 µs | Receipt p99 µs | Indexed total ms | Indexed p95 µs |
| --- | ---: | ---: | ---: | ---: | ---: |
| 100 shared | 350.25 / 307.55 | 412 / 368 | 449 / 388 | 350.35 / 307.66 | 412 / 368 |
| 100 distinct | 363.51 / 362.88 | 417 / 419 | 455 / 449 | 363.63 / 362.98 | 417 / 419 |
| 10,000 shared | 49.36 / 14.51 | 5,345 / 1,608 | 5,345 / 1,608 | 344.41 / 259.43 | 39,278 / 30,947 |
| 10,000 distinct | 57.28 / 19.99 | 6,388 / 2,353 | 6,388 / 2,353 | 360.42 / 277.66 | 45,086 / 33,696 |

The 100-order distinct case sees receipts from earlier groups with the
same timestamp, so most requests still take individual checks. The direct
test does not measure physical writes or peak database size.

A second series of three alternating pairs measured the entire child
process including startup, setup, reopening and verification across all
four cases. Median elapsed / CPU seconds were 1.905 / 1.898 before and
1.742 / 1.737 after. Peak RSS was 55.55 / 55.91 MiB before / after.
The OS reported 4,800 / 5,024 output blocks per process despite placing
the main databases on tmpfs. Their destination was not isolated. Median
receipt totals fell 68.5% for large shared groups, 63.9% for large
distinct groups and 10.9% for small shared groups. Small distinct groups
took 1.4% longer.

### Mixed traffic with indexed receipt checks

Two real-time waves per build and traffic pattern on tmpfs using the
commands from the SSD comparison without instrumentation. The parent
is 789bbcd. The same 100 subscribed Orgs submitted 10,000 orders per
wave. Each run completed 401,496 actions, drained all queues and passed
the restart audit. CPU was shared with the SSD test. Process writes
were zero, and in / out measure application bytes.

| Build and traffic | Wall / server CPU s | Peak MiB | Controller CPU s | Write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Range pace | 163.09 / 12.54 | 104.97 | 33.89 | 97.23 / 20.41 | 0.21 / 36.14 | 20.48 / 28.80, 24.03 / 29.08 |
| Parent pace | 163.08 / 12.67 | 108.65 | 31.36 | 96.33 / 20.40 | 0.21 / 35.86 | 24.17 / 27.79, 27.36 / 46.60 |
| Parent burst | 161.26 / 5.48 | 131.77 | 13.73 | 72.31 / 19.90 | 0.21 / 26.55 | 30.14 / 30.97, 38.36 / 39.25 |
| Range burst | 161.29 / 5.47 | 130.23 | 13.66 | 70.14 / 19.87 | 0.21 / 26.23 | 29.28 / 30.45, 28.15 / 28.52 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Range pace | 49.05 | 440.44 | 661.17 | 2.06 | 437.35 | 1.03 | 218.67 | 110.37 |
| Parent pace | 49.05 | 440.46 | 661.21 | 2.06 | 437.37 | 1.03 | 218.69 | 110.37 |
| Parent burst | 49.61 | 445.45 | 668.69 | 2.08 | 442.32 | 1.04 | 221.16 | 111.62 |
| Range burst | 49.60 | 445.35 | 668.54 | 2.08 | 442.22 | 1.04 | 221.11 | 111.60 |

The higher of the two receipt p95s fell from 27.36 to 24.03 ms paced
and from 38.36 to 29.28 ms synchronized. The first updated burst also
reached 157.91 ms p95 from scheduled undock time to the SDK, including
intentional scheduling, settlement and delivery. The worst corresponding
upper bound across all activities for the parent was 119.20 ms. These
combined bounds do not isolate action-start or post-commit latency.
Separate SIGKILL runs replayed 10,000 exact replies each. The synchronized
run interrupted a pending admission log before indexing completed.

### Sustained early reply measurements

The early reply build 0df13ca ran 41 complete paced TLS waves on the
local Btrfs SSD with 10,000 pilots and 100 subscribed Orgs. Wave 36
missed the receipt threshold at 61.74 ms p95 and 80.34 ms p99.
The other 40 passed. All queues drained. The highest per-activity
due-to-SDK p95 upper bound was 88.04 ms for jumps. During 3,310.51
active seconds the server used 274.64 CPU seconds, peaked at 126.71 MiB
RSS, wrote 6,241.65 MB in Linux process writes (4.89 TB per 30 days)
and issued 2,181.42 MB in write calls. Database and WAL growth was
28.59 MB. Application payload was 4.39 MB in and 698.27 MB out.
The receipt count peaked at 110,000. Compilation and tmpfs benchmarks
shared CPU during parts of this test. The run stopped to free the SSD
before the full-day restart audit.

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| First 41 waves | 49.54 | 444.81 | 667.74 | 2.08 | 441.69 | 1.04 | 220.85 | 111.46 |

### SSD comparison of production queues and receipt lookups

The base is be7a5c0 without diagnostic instrumentation, Jobs is 789bbcd
and Range is 63162b1. Each release build used fleet-bench with the same
shared-ID workload, normal clock, FULL WAL, 100 subscribed Orgs and
10,000 pilots on the local Btrfs SSD. Run in table order with the two-wave
commands above. Paced uses the inline TLS relay, burst uses synchronized
direct WebSockets. All six runs verified the same 401,496 actions and
20,000 retained receipts after restart with zero end-of-wave backlog.
The write projections extrapolate Linux process counters and exclude
the shutdown checkpoint. In and out are application bytes.

| Build and traffic | Wall / server CPU s | Peak MiB | Controller CPU s | Process writes / write calls / growth MB | In / out MB | Receipt p95 / p99 ms by wave | Writes TB / 30 days |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Range paced | 163.12 / 14.77 | 108.70 | 34.12 | 266.01 / 99.57 / 17.15 | 0.21 / 36.37 | 27.22 / 36.68, 21.29 / 27.94 | 4.23 |
| Jobs paced | 163.09 / 11.22 | 106.12 | 28.76 | 266.63 / 96.26 / 20.31 | 0.21 / 35.61 | 36.60 / 53.30, 32.28 / 46.43 | 4.24 |
| Base paced | 163.10 / 13.05 | 108.30 | 31.91 | 277.92 / 99.40 / 20.63 | 0.21 / 35.70 | 43.01 / 75.79, 27.32 / 34.44 | 4.42 |
| Base burst | 161.28 / 5.99 | 129.07 | 13.69 | 124.62 / 70.49 / 19.76 | 0.21 / 26.54 | 34.48 / 35.34, 38.65 / 40.10 | 2.00 |
| Jobs burst | 161.29 / 5.85 | 130.28 | 13.89 | 124.64 / 69.63 / 19.70 | 0.21 / 26.44 | 21.49 / 21.88, 33.33 / 33.82 | 2.00 |
| Range burst | 161.31 / 6.38 | 131.16 | 13.84 | 124.31 / 69.14 / 19.67 | 0.21 / 26.34 | 22.45 / 23.08, 28.88 / 29.18 | 2.00 |

| Activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Range paced | 49.04 | 440.37 | 661.07 | 2.06 | 437.28 | 1.03 | 218.64 | 110.35 |
| Jobs paced | 49.05 | 440.44 | 661.17 | 2.06 | 437.35 | 1.03 | 218.67 | 110.37 |
| Base paced | 49.05 | 440.43 | 661.16 | 2.06 | 437.34 | 1.03 | 218.67 | 110.36 |
| Base burst | 49.60 | 445.39 | 668.61 | 2.08 | 442.27 | 1.04 | 221.13 | 111.61 |
| Jobs burst | 49.60 | 445.37 | 668.57 | 2.08 | 442.24 | 1.04 | 221.12 | 111.60 |
| Range burst | 49.59 | 445.30 | 668.47 | 2.08 | 442.17 | 1.04 | 221.09 | 111.59 |

Production queues reduced paced process writes by 4.1% versus base.
The range check changed writes by less than 0.3% versus Jobs in both
patterns. Worst receipt p95 improved from 36.60 to 27.22 ms paced and
33.33 to 28.88 ms synchronized. Relative to Jobs, server CPU rose
3.55 seconds paced and 0.53 seconds synchronized. Paced controller CPU
also rose by 5.36 seconds. The direct CPU saving did not carry over
to this mixed comparison. One run per condition does not establish
the cause of the difference.

The highest per-activity scheduled-to-SDK p95 on the range build was
78.49 ms paced and 143.57 ms synchronized. This upper bound includes
scheduling, simulation and delivery. These measurements cannot establish
the separate action-start and commit-to-SDK targets or sustained capacity.

### Individual fleet reply latency

Both progress and completed reports include `fleetReplies`. One end-to-end
reply covers one Org's queue request for 100 pilots. The report gives
the total number of requests, the slowest reply and the number taking
at least 50, 100 and 200 ms. New runs count unrounded samples. Earlier
logs retain only rounded p50, p95, p99 and maximum times. For those logs
the report gives minimum and maximum possible counts using the measured
percentile ranks. A value rounded to exactly the threshold is ambiguous.
The existing per-wave p95 target is unchanged.

### Accounting for a final SQLite checkpoint

Short runs may end with different amounts of work still in the WAL.
For a comparison, use the same soak scripts on both server builds.
Run `node --test tests/soak*.test.mjs` on Linux with Node 24 to check
the accounting helpers. A pinned reader must make an incomplete final
checkpoint fail the test.

The normal soak still stops the server and verifies the world after
restart with its original WAL. After that audit, stop the restarted
server and run a FULL checkpoint on the private fixture before removal.
The final report separates these quantities.

- `processWrites` measures the server during the active workload.
  Only this rate feeds the steady-state monthly write projection.
- `restartWrites` samples the restarted server from launch through the
  audit. It includes any cleanup performed on startup.
- `finalCheckpoint` records WAL frames, elapsed seconds, CPU seconds,
  Linux write bytes and write syscall bytes for the synchronous final
  checkpoint, including opening and closing the controller connection.
  Frames count the log, including frames already copied. Repeated writes
  to a page can require just one copy.
- `processWritesWithRestartAndCheckpoint` adds the three measured
  Linux write-byte counters. It excludes setup, the tiny interval from
  each last sample to process exit and filesystem work charged to other
  processes. Compare this sum alongside the active rate. It is neither
  a storage-space requirement nor a measurement of physical SSD wear.

Older logs and live progress reports lack the extra measurements.
The forced-crash admission test still terminates immediately after
receipts and verifies retries before removing its private fixture.

### Independent fleet refills

Run the Linux rolling workload with Node 24 and a release fleet-bench
server. It uses the same routes, initial resources and final accounting
checks as the mixed soak. SDK connections use direct loopback WebSockets.
Each subscribed Org controls 100 pilots. This test measures independent
refills separately from the 24-hour capacity test.

```sh
cargo build --release --locked --features fleet-bench --bin agentic-space
for ms in 0 25; do
  SEED=17 SPREAD_MS=10000 CYCLES=2 BATCH_MS=$ms node tests/rolling.mjs 10000
done
```

The seed fixes each pilot's first request offset within the spread.
Every pilot continues without waiting for other pilots to finish.
Miners request one trip at a time, then a refueling route. Factory
pilots submit one trade, build and wait sequence together. Patrols
split after the repair. When two actions remain the client schedules
the next chunk, reading the latest queue end before sending. It can
append the next cycle before the current one finishes. Requests ready
on the same Org connection share a call. Only one call can be in flight
per connection. Zero batch delay dispatches on the next timer turn.
The other setting allows up to 25 ms of intentional client batching.
This exercises reactive queue replenishment with fixed routes. It
excludes route changes, cancellations, WAN delays and human idle time.

The output reports p50, p95, p99 and maximum for pilots per request,
SDK call latency per request and time from eligibility to reply per
pilot order. The last includes client batching and requests waiting for
an earlier reply. The startup spread precedes eligibility. `starved`
counts empty-queue transitions before a pilot finishes its final cycle.
`stale` counts appends whose accepted revision exceeds the last
client-observed revision plus one. This detects intervening revision
changes, including ordinary action completion. The server still uses
the existing retry protocol and the benchmark checks the actual first
action ID on every append. There are no competing writers per pilot.

CPU, RSS, application traffic and write counters cover the interval
from connected clients to all completed routes. Compare per-activity
rates, total counts, queue starvation and client wait alongside
receipt latency. Each test checks balances, inventory, completed
action IDs, queue tails and receipt counts after restart, then reports
final checkpoint work separately. For faster correctness checks set
`AGENTIC_BENCH_RATE=4`. This accelerates the simulation clock only.
Do not project monthly costs from accelerated traffic or tmpfs.

Local release server from #23 on tmpfs, one trial per condition.
The real-time 500-pilot trials used two cycles and five connections.
The 10,000-pilot trials used 100 connections, one cycle, a 4,000 ms
spread and a 4× simulation clock. Both used seed 17. The small and
large trials shared the host with other work and overlapped each other.
The Linux disk counter was zero on tmpfs. Write calls include non-file
writes. Growth includes the WAL before restart. All four checks matched
the expected final world, with no intermediate starvation or end
backlog. The smaller runs stored 3,090 receipts each and the larger
ones stored 30,916 each.

| Pilots / batch ms | Wall / server / controller CPU s | Peak MiB | Calls | Write calls / growth MB | In / out MB | SDK p95 / p99 ms | Eligible to reply p95 / p99 ms | Revision changes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 500 / 0 | 162.18 / 3.00 / 3.78 | 25.07 | 2585 | 73.14 / 20.81 | 0.34 / 3.85 | 1.50 / 2.02 | 2.89 / 3.41 | 0 |
| 500 / 25 | 162.19 / 3.63 / 4.30 | 25.73 | 2482 | 73.12 / 17.89 | 0.34 / 3.95 | 2.41 / 3.57 | 26.83 / 27.85 | 0 |
| 10000 / 0 | 22.17 / 13.18 / 35.79 | 179.88 | 21897 | 609.73 / 27.82 | 3.42 / 79.60 | 44.41 / 75.46 | 90.42 / 134.97 | 171 |
| 10000 / 25 | 22.22 / 12.53 / 34.99 | 175.93 | 16441 | 580.72 / 27.41 | 3.39 / 71.46 | 40.04 / 62.15 | 96.21 / 136.11 | 154 |

| Pilots / batch ms, activities per second | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 500 / 0 and 25 | 2.5 | 22.1 | 33.2 | 0.1 | 22.0 | 0.1 | 11.0 | 5.5 |
| 10000 / 0 | 180.4 | 1620.2 | 2432.2 | 7.6 | 1608.9 | 3.8 | 804.4 | 406.0 |
| 10000 / 25 | 180.0 | 1616.6 | 2426.9 | 7.6 | 1605.3 | 3.8 | 802.7 | 405.1 |

A repeated accelerated 10,000-pilot control reached 53.04 ms SDK p95
and 52 temporary empty queues before finishing. The client batching
delay adds time to the decision path even when it shortens SDK call
time. Neither setting proves the real-time SSD budget.

### Small shared-world submissions

For shared worlds only, allow up to 6 ms from the oldest enqueue for
1–99 pilot submissions to share a durable transaction across connections.
A group reaching 100 pilots switches to the existing 3 ms deadline,
also measured from the oldest submission. The writer still drains
immediately when full. Local small orders keep their immediate path.
The SDK, validation, transaction and reply ordering remain unchanged.

Run the rolling test in the order below with two release fleet-bench
servers on tmpfs. The control is the #23 runtime used by #29. Both
servers use the same #29 script, 100 connections and 100 subscribed
Orgs. The simulation runs at 4×. All runs verified the same 200,748
activity results and 30,916 receipts after restart with zero backlog.

```sh
for bin in "$CONTROL" "$CANDIDATE" "$CANDIDATE" "$CONTROL"; do
  SEED=17 CYCLES=1 SPREAD_MS=4000 BATCH_MS=0 AGENTIC_BENCH_RATE=4 \
    AGENTIC_BIN="$bin" node tests/rolling.mjs 10000
done
```

| Build | Wall / server / controller CPU s | Peak MiB | SDK requests | Write calls / growth MB | In / out MB | SDK p50 / p95 / p99 ms | Eligible to reply p95 ms | Revision changes / starvation |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Control | 22.169 / 13.26 / 36.08 | 177.89 | 22023 | 614.13 / 28.17 | 3.43 / 80.66 | 5.34 / 50.44 / 85.63 | 102.12 | 191 / 20 |
| Candidate | 22.172 / 11.75 / 30.81 | 162.63 | 25148 | 574.57 / 26.78 | 3.44 / 74.61 | 9.25 / 29.94 / 47.47 | 53.40 | 50 / 0 |
| Candidate | 22.169 / 11.63 / 30.52 | 165.07 | 25311 | 578.55 / 26.68 | 3.45 / 74.70 | 9.00 / 30.75 / 50.78 | 57.93 | 55 / 0 |
| Control | 22.174 / 12.50 / 35.75 | 181.05 | 23226 | 629.01 / 28.25 | 3.43 / 82.89 | 5.00 / 38.99 / 66.77 | 84.71 | 95 / 0 |

Per measured second across those runs, Limit, Build and WaitForIndustry
each reached 180.4, Undock and Dock each 1,619.8–1,620.1, Fly
2,431.5–2,432.0, Jump and Target each 7.6, Gather 1,608.4–1,608.7,
Weapon and RepairHull each 3.8, Deposit 804.2–804.4 and Refuel
405.9–406.0.

Mean write syscall bytes fell by 7.2% and server CPU by 9.2%. Median
SDK latency rose by about 4 ms. Request counts differ because clients
group ready pilots while a previous call is outstanding. The Linux
disk counter was zero on tmpfs. Real-time SSD performance is unverified.
Separate forced-crash trials recovered all 10,000 replies each. SDK p95
was 18.26 ms synchronized and 53.06 ms paced with TLS. The latter
missed 50 ms on the unchanged full-fleet path.

### SQLite page size under scattered pilot updates

In a diagnostic rolling run of 1a121f8, 228,257 of 450,001 sampled
WAL frames belonged to the pilots table. Queue batches and their plan
index accounted for another 108,887. Receipt data and indexes accounted
for 8,587. The sampler missed 58 commits and could not map 29,410
frames. These counts identify likely sources of writes, with some
uncertainty from page reuse between samples.

Compare 1,024 bytes (1a121f8) with 512 bytes on fresh worlds. Existing
databases retain their page size. Both builds keep FULL synchronization,
the same byte thresholds for checkpoints and the same retry guarantees.
Use release fleet-bench builds on tmpfs and the rolling command above.
Then repeat in the same order with whole fleets over direct WebSockets.

```sh
for bin in "$CONTROL" "$CANDIDATE" "$CANDIDATE" "$CONTROL"; do
  WAVES=1 SPREAD_MS=1000 AGENTIC_BENCH_RATE=5 \
    AGENTIC_BIN="$bin" node tests/soak.mjs 10000
done
```

Each run used 100 connections and 100 subscribed Orgs with 100 pilots
each. All finished with 200,748 activity results, zero backlog and a
successful restart audit. Write bytes include the final checkpoint.
The Linux disk counter reads zero on tmpfs. These accelerated trials
cannot predict physical writes or prove sustained SSD latency.

| Workload and page bytes | Wall / server / controller CPU s | Peak MiB | Write calls / growth MB | In / out MB | SDK p50 / p95 / p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Rolling 1024 | 22.17 / 11.60 / 30.50 | 163.39 | 591.48 / 26.94 | 3.45 / 77.05 | 8.43 / 27.07 / 48.71 |
| Rolling 512 | 22.18 / 12.27 / 31.30 | 167.67 | 341.18 / 26.91 | 3.45 / 75.53 | 9.43 / 28.23 / 47.98 |
| Rolling 512 | 22.18 / 12.31 / 32.11 | 170.83 | 340.39 / 26.68 | 3.45 / 76.05 | 9.40 / 29.11 / 47.72 |
| Rolling 1024 | 22.17 / 11.85 / 31.22 | 163.76 | 583.33 / 26.91 | 3.45 / 75.39 | 8.77 / 26.83 / 51.13 |
| Fleet 1024 | 17.11 / 5.46 / 12.33 | 122.59 | 77.40 / 21.83 | 0.11 / 27.58 | 6.45 / 15.05 / 24.10 |
| Fleet 512 | 17.13 / 5.78 / 13.60 | 124.85 | 55.62 / 21.77 | 0.11 / 27.28 | 6.71 / 15.65 / 36.41 |
| Fleet 512 | 17.12 / 5.62 / 13.28 | 124.20 | 54.77 / 21.67 | 0.11 / 27.04 | 6.29 / 19.90 / 41.76 |
| Fleet 1024 | 17.15 / 5.66 / 13.50 | 121.63 | 76.32 / 21.77 | 0.11 / 27.01 | 6.65 / 18.55 / 29.94 |

| Activities/s | Limit, Build, WaitForIndustry each | Undock, Dock each | Fly | Jump, Target each | Gather | Weapon, RepairHull each | Deposit | Refuel |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Rolling | 180.3–180.4 | 1,619.1–1,620.2 | 2,430.6–2,432.2 | 7.6 | 1,607.8–1,608.8 | 3.8 | 803.9–804.4 | 405.7–406.0 |
| Fleet | 233.3–233.7 | 2,094.6–2,098.5 | 3,144.4–3,150.2 | 9.8 | 2,079.9–2,083.8 | 4.9 | 1,040.0–1,041.9 | 524.9–525.9 |

Mean write syscall bytes fell 42.0% for rolling refills and 28.2% for
whole fleets. Mean server CPU rose 4.8% and 2.5% respectively. Peak
memory and SDK p95 increased in both pairs for both workloads. Whole
fleet p99 also increased. Rolling clients verified 30,916 appends each
run without starvation. Including time waiting for a previous client
call, rolling p95 was 52.57, 54.60, 52.12 and 61.08 ms in table order.

A 384-byte packed record limit on 512-byte pages left 4,792 pilot rows
after a fleet run. Allowing a block of 25 pilots to use one overflow
page restored 400 rows in both candidate runs. The 896-byte limit
matches the old maximum. Oversized groups still split into separate rows.
Forced process exits after admission recovered 10,000 replies per trial.
SDK p95 was 24.13 ms synchronized and 27.96 ms paced over TLS.

## Accumulated station holdings

A mining loop that always returns home barely grows the number of accounts.
Set `STORED_AT=10` to give each pilot a balance of plates at ten other
stations before the server starts. At 10,000 pilots this adds 100,000 private
accounts to the same 100 markets where trade and production run. Every wave
and the final restart check all those balances through the SDK. The fixture
keeps the active pilots' orders, ore supply and production recipes unchanged.
It models one dimension of an established economy. It does not simulate months
of market activity, more open orders or extra players.

Use the same release binary settings, filesystem and SDK on both sides.
Run the harness from this branch with `AGENTIC_BIN` pointing to either server.
The opening measurement includes starting the server and connecting every
subscriber. It excludes the initial fixture setup.

```sh
cargo build --locked --release --features admission-timing --bin agentic-space
for spread in 0 1000; do
  for stored in 0 10; do
    log="target/holdings-$stored-$spread.jsonl"
    STORED_AT=$stored SPREAD_MS=$spread WAVES=1 node tests/soak.mjs 10000 > "$log"
    node tests/soak-report.mjs "$log"
  done
done
HISTORY_WAVES=1 STORED_AT=10 SPREAD_MS=1000 WAVES=1 node tests/soak.mjs 10000 > target/holdings-warm.jsonl
node tests/soak-report.mjs target/holdings-warm.jsonl
```

Small exchanges store accounts in one compressed book. When a market with
more than 64 accounts is first saved during gameplay, the same transaction
writes its accounts into individually keyed rows. Later commits update
only the affected owners. A fresh fixture measures that initial split too.
The history run completes a warm-up wave and restarts before the timed wave
so that the split has already happened.

### Workstation comparison

One rate-1 sample per row, 10,000 pilots, 100 local subscribers and a tmpfs
database. The parent was `64cf9a7`. Burst submissions start together, paced
submissions span one second. The empty control refers to zero **extra**
holdings. The other rows add 100,000. Warm rows use the history run above.
Some samples overlapped other local work, including other tmpfs runs. Timing
and batching vary. These measurements cannot establish VPS latency or
physical write volume.

Writes are Linux `wchar` during the wave, including non-file writes.
Checkpoint is the separate final checkpoint's `wchar`. Growth includes
the WAL. Market storage counts exchange and station account pages after
restart. Outbound excludes initial sync, about 0.39 MB for the control,
1.48 MB with extra holdings and 1.98 MB for warm runs. All byte columns
use decimal MB except peak process memory in MiB.

| Market / submissions | Open ms | Wall s | CPU s | Peak MiB | Writes | Growth | Outbound | SDK p95 ms | p99 ms | Market storage | Checkpoint |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Control burst (parent) | 170.58 | 81.40 | 3.01 | 139.96 | 26.13 | 14.53 | 15.40 | 33.53 | 34.61 | 0.10 | 2.71 |
| Control paced (parent) | 267.79 | 81.53 | 2.84 | 129.02 | 34.94 | 19.43 | 20.12 | 14.64 | 21.38 | 0.10 | 3.39 |
| Packed burst | 569.11 | 80.69 | 3.45 | 266.84 | 56.81 | 15.88 | 15.37 | 43.13 | 43.41 | 0.62 | 2.75 |
| Split burst | 547.51 | 80.83 | 2.58 | 266.74 | 41.39 | 19.77 | 15.37 | 32.06 | 32.71 | 5.77 | 3.45 |
| Packed paced | 566.00 | 81.61 | 6.13 | 252.64 | 67.90 | 17.59 | 20.02 | 8.20 | 13.76 | 0.61 | 3.71 |
| Split paced | 665.40 | 81.60 | 4.71 | 259.41 | 49.76 | 16.85 | 20.13 | 14.90 | 22.41 | 5.72 | 3.41 |
| Packed warm paced | 632.29 | 81.58 | 5.47 | 247.44 | 75.05 | 0.00 | 19.71 | 12.00 | 18.38 | 0.62 | 0.28 |
| Split warm paced | 528.46 | 81.60 | 5.43 | 261.29 | 45.07 | 2.28 | 19.94 | 21.28 | 31.99 | 5.85 | 3.88 |

Each timed wave finished 200,748 events with zero queued batches left and
passed the restart audit. Divide these counts by wall seconds for each
row's rates by activity. There were 53,916 flights, 35,916 undocks and
35,916 docks, 35,664 gathers, 17,832 deposits, 9,000 refuels, 4,000 each
of limit orders, builds and industry waits, 168 jumps, 168 targets,
84 weapon events and 84 repairs.

In the warm run, writes fell 40% during gameplay and 35% including the
final checkpoint. More market pages stayed allocated. Paced reply p95
increased in both comparisons. The burst had the opposite result, so
repeat on isolated hardware before attributing a latency change to storage.
Account rows still occupy memory and contribute to initial sync for the
owning Org. Neither the original nor the split layout expires player assets.

### Login with accumulated holdings

Use the same server settings as above. Run the same SDK against both
release binaries by setting `AGENTIC_BIN` to each absolute path in turn.

```sh
for stored in 0 10 50; do
  STORED_AT=$stored node tests/holdings-login.mjs
done
```

The server now seeds restored balances directly into each Org's latest
snapshot state, one account at a time. A new feed generation starts without
replay entries for old balances. Private snapshots can group accounts by
station, with consecutive pilot IDs encoded as gaps. The SDK expands every
entry locally. A live update replaces the corresponding encoded balance
and appends an ordinary replay entry.

The login test records server RSS at bind and after 100 subscribed SDK
clients are ready. Open time and server CPU include server startup. Login
traffic sums WebSocket payloads through readiness. The test checks every
seeded balance, Org isolation, equality with a client omitting the new
option, replay from a prior cursor after withdrawing ore, and a fresh login
after the withdrawal. It excludes the scout and database setup from timings.
It does not measure allocator calls, client memory or physical I/O.

Local tmpfs measurements with 10,000 pilots compare commit `765c339` to
grouped snapshots. Rows show medians of three runs except for the 500,000
account stress case, sampled once per build. Plate quantities repeat, which
helps compression. More varied inventories may require more bytes.

| Extra accounts | Build | Idle MiB | Connected MiB | Open ms | Server CPU s | Login MB |
|---:|---|---:|---:|---:|---:|---:|
| 0 | Before | 23.348 | 30.750 | 203.664 | 0.100 | 0.389 |
| 0 | Grouped | 22.473 | 30.148 | 156.419 | 0.060 | 0.387 |
| 100,000 | Before | 216.422 | 226.355 | 531.378 | 0.260 | 1.484 |
| 100,000 | Grouped | 83.070 | 91.449 | 437.839 | 0.150 | 0.720 |
| 500,000 | Before | 967.973 | 992.328 | 2038.196 | 1.110 | 5.837 |
| 500,000 | Grouped | 334.152 | 346.527 | 1437.261 | 0.530 | 0.847 |

The same mixed gameplay runs with 100,000 extra holdings produced the
following results. Compare against the split rows above. Each passed the
same 200,748-event audit with no backlog and verified balances on restart.
These are individual samples with overlapping local work. Peak memory fell
in all three cases, but paced CPU rose from 4.71 to 6.15 seconds and warm
CPU from 5.43 to 6.66 seconds. The paced and warm runs overlapped each other
and some login tests. An isolated repeat is needed to attribute the CPU
difference. Snapshot grouping only changes login traffic. Live updates
still carry full account keys.

| Submissions | Open ms | Wall s | CPU s | Peak MiB | Writes MB | Growth MB | Outbound MB | SDK p95 ms | p99 ms | Checkpoint MB |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Burst | 376.07 | 80.66 | 2.54 | 205.86 | 41.99 | 20.26 | 15.41 | 25.07 | 26.46 | 3.46 |
| Paced | 405.50 | 81.58 | 6.15 | 195.55 | 49.68 | 17.01 | 19.91 | 12.36 | 14.84 | 3.39 |
| Warm paced | 440.69 | 81.60 | 6.66 | 203.56 | 46.32 | 2.38 | 19.99 | 18.30 | 22.87 | 0.17 |

### Compact station inventories and startup

Compare `3e61377` with the compact implementation using the login commands
above, the same SDK, and three runs per build and size. For a less repetitive
case, also run `STORED_AT=10 node tests/holdings-login.mjs --varied`.
This adds circuit, parts and fuel balances with different quantities to
each seeded plate inventory. All four stacks are checked through the SDK.

Station inventories now keep stack counts in a sorted vector. Insertions
and deletions can shift other stacks in that account, so this favors small
inventories. The serialized form remains an ordered map. During startup,
each station groups its orders by pilot in a single pass and writes account
views directly to the private feed without building a JSON tree per account.
Live settlements and restored accounts use the same fields.

Local release medians on tmpfs, with 100 subscribed clients on 10,000 pilots.
Idle RSS is measured before the clients connect. CPU includes server startup
through login. Other local jobs overlapped these samples. The process time
counter has 10 ms resolution. Small differences in timings are inconclusive.

| Extra balances | Build | Boot ms | Idle MiB | Open ms | CPU s | Connected MiB | Login MB |
|---:|---|---:|---:|---:|---:|---:|---:|
| 0 | Before | 47.71 | 22.00 | 198.78 | 0.06 | 29.05 | 0.39 |
| 0 | Compact | 41.62 | 22.28 | 191.92 | 0.06 | 29.85 | 0.39 |
| 100,000 | Before | 137.19 | 82.55 | 501.65 | 0.18 | 91.24 | 0.72 |
| 100,000 | Compact | 105.12 | 52.35 | 454.68 | 0.12 | 60.89 | 0.72 |
| 100,000 varied | Before | 189.59 | 91.76 | 593.17 | 0.22 | 102.63 | 2.09 |
| 100,000 varied | Compact | 147.90 | 73.63 | 525.10 | 0.18 | 84.81 | 2.09 |
| 500,000 | Before | 588.49 | 333.61 | 1779.69 | 0.65 | 347.91 | 0.85 |
| 500,000 | Compact | 365.87 | 181.17 | 1548.19 | 0.40 | 194.98 | 0.85 |

All 24 login runs verified balances, isolation, replay and fresh login
after withdrawal. Payload sizes were unchanged across builds for each
fixture. Inventory variety was material to compression. The four-stack
case sent 2.09 MB across all clients, compared with 0.72 MB for plates
alone at the same count of 100,000 accounts.

For gameplay, use the same `STORED_AT=10` one-wave commands above, without
history warm-up. Each row is a single sample. These jobs overlapped other
local benchmarks and builds. Writes and checkpoint columns are syscall
bytes in MB. This test does not measure physical writes.

| Build and submissions | Wall s | CPU s | Peak MiB | Writes | Growth MB | Outbound MB | SDK p95 ms | p99 ms | Checkpoint |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Before burst | 80.66 | 2.80 | 160.79 | 41.29 | 19.70 | 15.35 | 27.41 | 27.64 | 3.44 |
| Compact burst | 80.69 | 2.49 | 170.44 | 42.45 | 20.64 | 15.49 | 38.47 | 39.04 | 3.49 |
| Before paced | 81.59 | 3.95 | 189.11 | 49.76 | 16.71 | 20.14 | 15.45 | 28.29 | 3.49 |
| Compact paced | 81.65 | 5.21 | 172.20 | 51.16 | 21.51 | 20.15 | 29.86 | 40.59 | 2.65 |
| Before paced repeat | 81.61 | 5.84 | 194.68 | 49.60 | 17.24 | 20.06 | 34.72 | 59.03 | 3.24 |
| Compact paced repeat | 81.61 | 5.16 | 171.34 | 49.46 | 17.10 | 20.08 | 23.76 | 26.67 | 3.24 |

The paced repeat ran the builds consecutively without other local test
jobs from this comparison. CPU and latency moved in the opposite direction
from the overlapping paced samples. Neither comparison establishes a
general latency or disk improvement. Connected memory was consistently
lower with accumulated holdings, though peak memory during the burst rose
by 9.65 MiB. All six samples completed the same activity counts listed
above (200,748 events each), with zero end-of-wave backlog and successful
restart verification. A separate accelerated three-wave check verified
602,244 events and retained holdings after restart.
