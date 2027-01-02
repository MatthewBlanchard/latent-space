# Astra Orba SDK

This SDK, its examples and the protocol are MIT licensed (see the LICENSE file in the exported SDK). You choose the license for your own controller. Keep the MIT notice when redistributing SDK code. The game, server and official viewer use AGPL-3.0-only. Run `AstraOrba --license` for the full terms.

Build your own controller in a separate process. It can be a script, an agent tool, a command line or a custom dashboard. You decide what orders to send. The official client shows the results. No particular agent is required.

Keep the viewer open while controlling its fleet. Only the JavaScript and TypeScript examples need Node.js 24 or later.

Start the Linux client once under the same user as your controller. It registers a launcher at `$XDG_DATA_HOME/astraorba/sdk-v1` (normally `~/.local/share/astraorba/sdk-v1`). This link points to the most recently launched executable. It holds no permissions or session information. Open the client again after moving it.

The generated bindings use `LATENT_CLIENT` if set, then the registered launcher, then `AstraOrba` on PATH. If your controller runs with a separate home directory, set `LATENT_CLIENT` to the absolute executable path. In Steam, use **Manage → Browse local files** to find it.

## Play by chat

Launch the Linux desktop client once. Choose **Download SDK**, extract the ZIP somewhere permanent, then open a terminal in that folder. With [uv](https://docs.astral.sh/uv/) installed, run **one** of these commands. The first launch downloads the Python MCP dependency.

For Codex:

```sh
codex mcp add astra-orba -- uv run --script "$PWD/assistant.py"
```

For Claude Code:

```sh
claude mcp add --scope user astra-orba -- uv run --script "$PWD/assistant.py"
```

For another local MCP assistant, choose stdio, command `uv` and arguments `["run", "--script", "/absolute/path/to/assistant.py"]`. Restart the assistant and ask:

> Show me my Astra Orba fleet and the viewer link. Check ore demand. If pilot 0 is idle at port and there's a buyer, run one mining trip, wait for it to dock and tell me how much I earned.

By default the first game request opens a **temporary practice world**. It lasts until the assistant disconnects its MCP server. The assistant can inspect pilots and queues, check ore bids, plan routes, and issue simple mining, delivery and refueling steps to idle pilots. It cannot replace pending orders. After a timeout, check the pilot before ordering another trip.

To play in a persistent world, choose a target when configuring the server. Append one option after `assistant.py` in the command above, using a distinct server name if keeping practice too.

- **Saved sandbox** — append `--sandbox` with exactly one local sandbox viewer running.
- **Shared fleet** — append `--session "/absolute/path/to/session"` using the private file from **Tool access**. Keep the viewer open. Select observation only for read access or grant control of specific pilots. Keep session contents out of chat and revoke the grant from Tool access when done.

Orders in these two modes change the game and can continue after the assistant closes. Ask which world is connected before giving orders. Restart the MCP server after changing worlds or replacing a session.

## Fly your first trip

Extract the ZIP and open a terminal in the extracted directory. Pick a language and run one of the following commands.

**Steam or shared play**

Try the controller in a temporary local world. This command leaves your fleet and your saved sandbox untouched. It needs no tool grant. The terminal shows a local viewer link you can open during the trip. The practice world closes and is discarded when the example exits.

```sh
bash trip.sh python --practice
```

**Saved local sandbox**

Open just one local sandbox viewer. This command changes that sandbox and saves the results.

```sh
bash trip.sh python
```

The launcher asks the registered client for the live sandbox URL, even if the port changes after a restart. Run `AstraOrba --sandbox-url` to get that URL for a custom tool. With multiple viewers, pass the intended sandbox URL explicitly, for example `bash trip.sh python ws://127.0.0.1:4317/ws`. This also works for a standalone local server. Shared viewers require a private session from **Tool access**. Discovery never provides those sessions.

The launcher accepts **python, javascript, typescript, rust, go and c#**. Run `bash trip.sh --help` to list them. Cargo and .NET may download dependencies on first use.

The example sends real orders to sandbox pilot 0. Start with an idle pilot at the starting port. The viewer should show the ship leave, gather ore, dock and sell. After about 33 seconds the terminal prints the credit balance in hundredths and ore aboard. Expect `2000 0` on a fresh save. Each run prepares a new order. If interrupted, check the viewer before starting another trip.

Agents can read `starters.json` to find each first-class language’s editable source file and its `practice` and `sandbox` command arrays. Run a command from the ZIP root with the first element as the program and the rest as arguments. Only `practice` uses a disposable world. The `sandbox` command changes the saved world.

Edit the controller under `trips/`, or open `go/cmd/trip/main.go` or `rust/examples/trip.rs`. The launcher accepts a local sandbox URL only. To control a shared pilot, adapt the example to your assigned pilot, location and permissions first. Use **Get started → Tool access** to create a private session and pass its path directly to the binding.

For your own practice runner, start `AstraOrba --practice` with a pipe to its standard input. Read one line from standard output for the loopback WebSocket URL. Pass that URL explicitly to your controllers. Keep the input pipe open while they work and close it to stop the world. Each process has its own port and temporary save. Practice worlds stay outside sandbox discovery.

## Choose your language

Pass the private tool session path from **Get started → Tool access** for multiplayer through the desktop viewer. For a headless shared world (with no desktop viewer), pass the server or tunnel's loopback WebSocket URL such as `ws://127.0.0.1:4317/ws` with `LATENT_TOKEN` set in the environment — this works in `AstraOrba --sdk`, `node stdio.mjs`, and every language binding. Python (`Client(url, token=...)`), JavaScript (`openSession(url, { token })`), TypeScript (`connect(url, { token })`), Rust (`Client::with_token(url, token)`), Go (`astraorba.OpenWithToken(url, token)`), C# (`new AstraOrba(url, token)`) and Java (`new AstraOrba(url, token)`) also accept an explicit token argument and pass it via `LATENT_TOKEN` rather than command-line arguments. For a local sandbox pass its WebSocket URL with `LATENT_TOKEN` unset; use `/watch` for read-only sandbox access. Keep one client open for your whole fleet. Each client maintains a subscription and local cache. JavaScript and TypeScript run the SDK in process. The other bindings start the same executable in headless SDK mode.

Read `languages.json` for each binding’s file and support tier. Any other language can use [JSON Lines and the schemas](#other-languages-and-agents).

### First-class SDKs

These include editable examples and integration tests for practice and saved worlds.

| Language | Open a client from this directory | Finish |
| --- | --- | --- |
| Python 3 | `from astraorba import Client` | Use the context manager below |
| JavaScript | `import {openSession} from "./session.mjs"` then `const c = await openSession(target)` | `c.close()` |
| TypeScript (Node 24+) | `import {connect} from "./client.mts"` then `const c = await connect(target)` | `c.close()` |
| Rust | Add `astraorba-sdk = { path = "path/to/sdk/rust" }` and call `astraorba_sdk::Client::new(target)?` | Drop the client |
| Go 1.19+ | In the `go` directory, import `"astraorba.local/sdk/astraorba"` and call `c, err := astraorba.Open(target)` | Check `err` then `defer c.Close()` |
| C# (.NET 8) | Include `AstraOrba.cs` in your project and write `using var c = new AstraOrba(target);` | Automatic with using |

### Generated bindings

These use the shared API and get export checks. Supply your own build and controller.

| Language | Open a client from this directory | Finish |
| --- | --- | --- |
| PowerShell 7.4+ | `Add-Type -Path ./AstraOrba.cs` then `$game = [AstraOrba]::new($target)` | `$game.Dispose()` in `finally` |
| Nim 1.6+ | `import astraorba` then `let game = openClient(target)` | `defer: game.close()` inside a proc |
| Perl | `use lib "."; use AstraOrba; my $c = AstraOrba->new($target);` | Release the object |
| Ruby | `require_relative "astraorba"` then `AstraOrba.open(target) { \|c\| p c.pilot_ids }` | Automatic with the block |
| PHP 8 CLI | `require 'AstraOrba.php';` then `$c = new AstraOrba($target);` | `$c->close();` |
| Java 17+ | Compile `AstraOrba.java` with Gson 2.10+ and use `try (var c = new AstraOrba(target)) { ... }` | Automatic with try |
| Kotlin | `AstraOrba(target).use { c -> println(c.inspectQueue(0L)) }` | Automatic with use |
| Scala | `val c = new AstraOrba(target)` then `try println(c.inspectQueue(0L)) finally c.close()` | Explicit |
| Groovy | `def c = new AstraOrba(target)` then `try { println c.inspectQueue(0L) } finally { c.close() }` | Explicit |
| Clojure | `(with-open [c (AstraOrba. target)] (println (str (.inspectQueue c 0))))` | Automatic with with-open |
| F# (.NET 8) | Reference the project below and write `use c = new AstraOrba(target)` inside a function | Automatic with use |
| Visual Basic (.NET 8) | Reference the project below and write `Using c As New AstraOrba(target)` | `End Using` |
| C (GNU C11) | Include `astraorba.h`, link `-ljson-c` and check `ls_open(&c, target)` on an `ls_client c` for zero | `ls_close(&c);` |
| C++17 | Include `astraorba.hpp` alongside `astraorba.h`, link `-ljson-c` and construct `astraorba::Client c(target);` | Automatic on destruction |
| Lua 5.4+ | Build the module below and use `local c <close> = require("astraorba").open(target)` | Automatic with `<close>` |
| Bash 5 + jq | `source ./astraorba.bash` then `astraorba_open "$target"` | `astraorba_close` |

For all five JVM languages compile the shared client once with JDK 17+ and Gson 2.10+. From the extracted SDK directory run `javac -cp "$GSON_JAR" AstraOrba.java`, where `GSON_JAR` is the path to your Gson JAR. Include `.:$GSON_JAR` on your compiler and runtime classpaths. The class is in the default package. Use `import AstraOrba` in a named Kotlin package. Pass a Gson JSON array as a single argument to `queueMany`. All five languages use the same generated methods and return Gson values.

PowerShell compiles the shared C# source in memory. No separate .NET SDK is required. Pass a typed array to `$game.QueueMany([System.Text.Json.JsonElement[]]@($batch))`. Nim uses `std/json` values for complex arguments and replies. For example, `game.prepareEdit(0, revision, %"Pause")` prepares a pause. Compile with `--path:.` from the SDK root if your controller lives in another directory.

From your F#, Visual Basic or C# project, run `dotnet add reference /path/to/sdk/dotnet/AstraOrba.csproj`. Keep the extracted SDK together. All three languages use the same generated methods. For example, read the first pilot’s queue with `c.InspectQueue(0L).GetRawText()`. Pass a JSON array as a single `JsonElement` to `QueueMany`.

Use `methods.json` to look up a method in your language. Each entry corresponds to the positional arguments in `api.json`. For example, queue inspection is `inspect_queue` in Python, `inspectQueue` in Java, `InspectQueue` in Go, `ls_inspect_queue` in C and `astraorba_inspect_queue` in Bash.

Save as `inspect.py` and run `python3 inspect.py TARGET` from the extracted directory.

```python
import sys
from astraorba import Client

with Client(sys.argv[1]) as game:
    for pilot in game.pilot_ids():
        print(pilot, game.can_control(pilot), game.pilot(pilot), game.inspect_queue(pilot))
```

TypeScript methods return promises. For JavaScript use `await c.pilot(0)` (or `await c.call("pilot", [0])`). Send requests one at a time. State reads use the cache, queue inspection makes a request. Shared sessions wait for a fresh snapshot on reconnect. Reopen a disconnected sandbox session.

## Lua setup

Install a C compiler, pkg-config, json-c and the development headers matching your Lua interpreter. Run these commands from the extracted SDK directory. If your distribution uses a versioned pkg-config name, replace `lua` in the build command with e.g. `lua5.4`.

```sh
cc -std=gnu11 -shared -fPIC astraorba_native.c $(pkg-config --cflags --libs lua json-c) -o astraorba_native.so
lua -e 'local c <close> = require("astraorba").open("ws://127.0.0.1:4317/ws"); print(#c:pilot_ids())'
```

Use the URL shown by your viewer. The second command prints the number of pilots.

Use colon calls such as `game:inspect_queue(0)`. Pilot IDs start at zero, Lua arrays at one. Use dense sequences for arrays, string keys for objects, `sdk.array()` for an empty array and `{}` for an empty object. Missing results return `nil`. Nested JSON nulls use `sdk.null`. Catch errors with `pcall`. Keep one client open for your fleet and use `<close>` or call `game:close()`.

## Send, run and edit orders

For single-pilot scripts, `run(pilot, actions, timeout_ms)` submits a batch and waits until the pilot is idle or paused, `submit(pilot, actions)` submits one batch and returns its `Acceptance` (raising an error if rejected), and `change_queue(pilot, change)` applies a queue edit using the pilot's current revision:

```python
from astraorba import Actions, Changes, Frontier, Places

    plan = [
        Actions.undock,
        Actions.fly(Places.field),
        Actions.frontier(Frontier.survey),
        Actions.gather,
        Actions.fly(Places.port),
        Actions.dock,
        Actions.sell,
    ]
    pilot = game.run(0, plan, 60000)
    if pilot.get("failure"):
        game.change_queue(0, Changes.clear)
```

In Python (`astraorba.py`), TypeScript (`client.mts`) and JavaScript (`actions.mjs`), use the generated `Actions`, `Frontier`, `Places` and `Changes` builders instead of hand-writing tagged JSON.

### Steering a pilot

Use `steer(pilot, controls)` on an undocked ship. The SDK returns the usual queue acceptance. Turn ranges from −1 to +1, positive clockwise. Thrust ranges from 0 to 1 along the new heading. Each input applies once. The last sample executed before a one-second flight tick wins. With no new sample the ship coasts. Target locks do not aim or pursue.

```python
game.steer(0, {"turn": -0.6, "thrust": 0.85})
```

Use `start_updates()` and `wait_updates(5000)` to react to changes in `pilot(id).profile.flight`. Its `body` contains x and y in meters, vx and vy in m/s, heading in clockwise millidegrees and `at_ms` in simulation milliseconds. The pending `input` clears on consumption. Read `intel(system).tracks` for visible motion and damage, and `asteroids(system, at_ms)` for moving drill obstacles.

From the exported SDK directory with the combat drill running, try one of these controllers. Leave the Kestrel controls on Coast in the viewer. Stop the script with Ctrl+C.

```sh
node trips/helm.mjs ws://127.0.0.1:4318/ws orbit 0 1
node trips/helm.mjs ws://127.0.0.1:4318/ws escort 0 1
```

Edit `steering.mjs` to change the policies. For fleets, pass `steeringAction({turn, thrust})` in each pilot’s actions to `prepare_batch` and submit them together with `queue_many`.

### Durable retries, bulk fleets and explicit revision checks

When your controller needs to survive crashes, submit up to 128 pilots in one round-trip, or enforce strict optimistic concurrency against an exact revision, use the lower-level `prepare_batch` + `queue_many` and `prepare_edit` + `edit_queue` primitives directly. `prepare_batch` copies the actions and creates a fresh request ID without sending orders; save the returned batch before calling `queue_many`:

```python
    batch = game.prepare_batch(0, game.mining_trip())
    result = game.queue_many([batch])[0]
    if "accepted" in result:
        print(game.wait_idle(0, result["accepted"]["revision"], 60000))
    else:
        print(result)
```

`wait_idle` listens for a pilot at or beyond the accepted revision with an empty or paused queue. Check the returned pause and failure fields. A timeout in milliseconds limits waiting. It does not cancel accepted orders.

After a lost reply or a restart, reconnect to the same world and Org and pass the saved batch to `queue_many` again. The server returns the original acceptance even after the pilot finishes. Preparing again creates a new order. Existing controllers can still supply their own stable request IDs.

Use `prepare_edit(pilot, revision, change)` with `edit_queue(edit)` when you want to persist an edit intent or fail on `stale_revision` if the pilot advanced since `inspect_queue`. Pass a change such as `"Pause"` or `{"Cancel": 7}` (or `Changes.pause`, `Changes.cancel(7)`, `Changes.replace([Actions.dock])` in Python, JavaScript and TypeScript). In Bash pass the change as JSON, for example `astraorba_prepare_edit 0 1 '"Pause"'`. The server checks permissions, action validity and the expected revision on submission.

## React to fleet changes

`sync_status()` reports the session mode, state, Org ID and a cursor for the current cached view. It returns immediately. Only a `fresh` session has a cursor. During a shared reconnect the state is `reconnecting` and normal reads wait for a fresh view. A revoked session becomes `closed` and loses its cached data.

To wait without polling, capture the cursor before reading state. Pass it to `wait_change` on the same session. Any newer delivery or successful reconnect wakes the wait, including a change between the read and the wait. The result is a new status. Several updates can arrive together. Re-read the parts of the cache you need. This cursor belongs to this session and is not a durable event log.

```python
    status = game.sync_status()
    if status["state"] == "fresh":
        print(game.exchange(0, "Port"))
        status = game.wait_change(status["cursor"], 60000)
        print(game.exchange(0, "Port"))
```

A timeout raises an error and leaves the session usable. Use `wait_idle` for a specific pilot when unrelated updates should not wake your controller.

Shared sessions also provide these cache reads. The sandbox reports `SHARED_ONLY` for methods listed under `shared_only` in `api.json`.

| Method | Local view |
| --- | --- |
| `book("0/Port")` | Public order book, equivalent to `exchange(0, "Port")` |
| `account(0, "Port", pilot)` | Authorized pilot's exchange account |
| `order(id)`, `contract(id)` | Visible order or contract by string ID |
| `org_storage("Port")`, `personal_storage("Port", pilot)` | Stock by item, empty when no visible holdings exist |
| `depot_owner(system)` | Private depot information for your Org |

A missing book, account, order, contract or depot returns null. An empty book is a book with no orders.

## Plan a Frontier trip

These reads use the session cache in both sandbox and shared worlds. System IDs are zero-based integers. A missing system, route or observation returns null (Python `None`).

```python
    home = game.system(0)
    for site in home["pois"]:
        print(site["name"], site["fly"])
    path = game.route(0, 100)
    if path:
        print("Jumps", len(path) - 1, "via", path)
    observation = game.intel(100)
    if observation and observation["live"]:
        print(observation["remaining"])
```

- `system(id)` gives coordinates, star, security, specialty, lanes and points of interest. Look for `discovery` on surveyed systems and `deposits` on belts. A discovery can persist after sensor coverage ends.
- `lanes(id)` returns just the neighboring IDs. `route(origin, destination)` returns a shortest charted lane path including both endpoints, or a single ID for a zero-jump trip. It ignores fuel, hazards and surveyed wormholes.
- `intel(id)` returns the session's latest sensor reading. Check `live`, `lastObserved` and `age` (milliseconds since receipt) before acting on it.
- `catalog()` returns the world's pinned item, ship, module, station and Frontier definitions, including calculated ship travel costs. Read it once per world. For a single hull use `travel("kestrel")`.

## Gameplay API and models

The exported `API.md` lists every signature, result, access pattern and world restriction. `methods.json` maps each operation to your language. All bindings run the same session code. The session subscribes once, applies updates in order and waits for fresh data during shared reconnects. A cached method may cross the local process boundary. It sends no gameplay request to the server.

Python returns annotated dictionaries and exports typed `Action`, `Command`, `Place`, `Change` and `Failure` definitions alongside `Places`, `Actions`, `Frontier` and `Changes` wire builders. TypeScript returns promises of generated interfaces and re-exports the same builders from `client.mts`. JavaScript exposes the same named methods as TypeScript, alongside `call`, and exports the builders from `actions.mjs`. In Rust use typed enums (`Action`, `Command`, `Place`, `Change`, `Failure`) with `*_typed` methods such as `game.run_typed(0, &[Action::Undock, Action::Fly(Place::Field)], 60_000)?`, `game.change_queue_typed(0, &Change::Clear)?`, `game.prepare_batch_typed(0, ...)?`, `game.queue_many_typed(&[batch])?` and `game.pilot_typed(0)?`. In Go use `game.SystemTyped(0)`, in .NET use `game.SystemTyped(0)` and on the JVM use `game.systemTyped(0)`. The original JSON methods remain available for additional fields and untagged replies. The other bindings use their existing JSON representations.

For tooling, `api.json` pairs each method's positional arguments with its result, description and access pattern. The `ids` input is an array of nonnegative integer IDs. In `results.schema.json` the properties of the root object are method names. Validate a result by wrapping it in an object with that name, for example `{"lanes":[1,20]}`. See `queue_many.schema.json`, `edit_queue.schema.json` and `failure.schema.json` for the exact action, queue edit and failure wire shapes.

### Watch applied updates

Use `start_updates()` before reading your initial snapshot. Then call `wait_updates(timeout_ms)` to drain a batch or sleep until one arrives. Shared sessions deliver pilot changes with `pilot` and `value` fields. Sandbox sessions deliver sandbox events. Each batch includes the current sync status. For public market changes use `wait_change`.

The buffer holds up to 256 events per session. On overflow or shared reconnect, `reset` is true. Discard the batch and read a fresh snapshot. This stream is for decisions. Use saved request IDs for durable retries. Calling `start_updates()` again discards pending events.

### Read a fleet and plan local flights

```python
    pilots = game.pilots(game.pilot_ids())
    sol = game.system_by_name("New Sol")
    nearby = game.systems(game.within_jumps(sol["id"], 2))
    for system in nearby:
        for site in system["pois"]:
            if "shipyard" in site.get("facilities", []):
                print(system["name"], site["id"])
    print(game.local_travel(0, "0/Field", "0/Outpost", "longhaul"))
```

`chart()` returns the entire static chart in ID order. Cache it by `chart_version()`. Use `systems(ids)` for a subset with current POIs. Bulk reads preserve input order and return null for each missing ID. Filter POIs by `kind` or `dockable` to find planets, moons, belts, stations and structures. Use `poi(system_id, site_id)` for full site details, including available supplies, production, rentals and market data. `industry(id)` provides local utilization and an indicative cost. Get the installation fee from `industry_fee(id, recipe)`.

Shared sessions reject sandbox-only calls with `SANDBOX_ONLY`. Use `catalog().frontier` (or the equivalent dictionary key) for shared rules. The sandbox also exposes `rules()`, `frontier()`, `star(id)`, `state()` and single-batch `queue`. Use `submit`, `run` or `queue_many` for code that runs in either world.

## Working with results

- In Go, test the returned error. Numbers in decoded JSON use `json.Number`. Java returns Gson `JsonElement` and .NET returns `System.Text.Json.JsonElement`.
- In C, pass borrowed json-c objects for edits and batches. Release each result with `json_object_put`. Check `c.error[0]` to distinguish errors from missing values. C++ manages result lifetimes and throws on errors.
- In Bash, pass strings as ordinary shell arguments and arrays or objects as JSON. Read one JSON value on stdout. Check the exit status for errors. Use one session per shell.
- Use exact integers for credit amounts. PHP returns integers above its signed range as decimal strings. Use an exact unsigned integer binding such as Rust when submitting amounts beyond that range. Avoid arithmetic through floating point JSON tools.

## Other languages and agents

Start `AstraOrba --sdk TARGET` as a subprocess. You can invoke the registered launcher directly with `"${XDG_DATA_HOME:-$HOME/.local/share}/astraorba/sdk-v1" --sdk TARGET`. This uses the running client without opening a window or starting Steam again. You can also use `node stdio.mjs TARGET` with Node 24+. Write one UTF-8 JSON object per line to stdin. Flush and read one line from stdout for each request. Close stdin to exit. Startup failures go to stderr with a nonzero exit. Use a JSON parser that preserves unsigned 64-bit integers for credits and IDs.

```json
{"method":"pilot_ids","args":[]}
{"method":"inspect_queue","args":[0]}
```

Replies contain `result` (including null for absent state) or `error` with an optional `code`. For example, a one-pilot roster returns `{"result":[0]}`. Queue submissions return one acceptance, conflict or invalid result per batch. Check each one.

For code generation, read the version and argument lists in `api.json`. The game generates `queue_many.schema.json`, `edit_queue.schema.json` and `failure.schema.json` from its Rust types. The first two describe action batches and queue edits; `failure.schema.json` describes every queue pause `failure` reason. The server checks permissions and gameplay rules.

## JavaScript sandbox example

Run `node trip.mjs` for one trip on the default local world. For a different port, append the WebSocket URL from the viewer's agent prompt. This queues a mining trip for pilot 0 and prints the result. Use a fresh world for this example. It uses a fixed request ID to make retries safe.

## Inspect before flying

Save this as `inspect.mjs` in the extracted folder and run `node inspect.mjs`.

```js
import { connect } from "./client.mjs";
const url = process.argv[2] ?? "ws://127.0.0.1:4317/ws";
const game = await connect(url, () => {});
try {
  const state = await game.request("subscribe");
  console.log(state.pilots, state.stations);
} finally {
  game.close();
}
```

For read-only tools, use ws://127.0.0.1:4317/watch. For control, use ws://127.0.0.1:4317/ws. Keep these local endpoints private. Send actions through the SDK. Edit a copy of trip.mjs for your own route. Use a unique request ID for each new operation and reuse the exact ID and actions after a disconnect. Amounts are in hundredths of a credit.

For an authenticated shared world use `fleet.mjs` with the server address and your own access token. Keep tokens private. The local sandbox endpoint accepts commands for every pilot.

## Shared client

For multiplayer, choose **Download SDK** to save the starter files. Then use **Get started → Tool access → Add a tool** to create a session file for your tool. Choose read-only access, selected pilots or all current and future pilots. All three can read the whole Org feed and inspect its queues. The permission controls which pilots can receive orders or queue edits. Sending a batch with any unpermitted pilot rejects the entire batch.

Keep the client running and give each trusted local tool its own path. Never print, upload or commit file contents. The file is private to your Linux user. Tools running as the same OS user are trusted. Revoke access in **Tool access** to disconnect every copy of that credential and clear SDK state. Accepted orders continue. Closing the client expires all paths.

Save this as inspect-fleet.mjs and run `node inspect-fleet.mjs /path/to/session.json` with your session path.

```js
import { local } from "./local.mjs";
const game = local(process.argv[2]);
try {
  await game.ready;
  for (const id of game.pilotIds()) {
    console.log(id, game.canControl(id), game.pilot(id), await game.inspectQueue(id));
  }
  console.log(game.station("NewSol"));
} finally {
  game.close();
}
```

To send orders, import `trip` from client.mjs and call `await game.queueMany([{pilot: id, request_id: "my-trip-1", actions: trip}])` with an idle pilot at port for which `game.canControl(id)` is true. Check the first result for an `accepted` receipt. Wait for that revision to reach your local state before checking for completion.

```js
await game.waitFor(() => {
  const pilot = game.pilot(id);
  return pilot.revision >= accepted.revision && (pilot.paused || !pilot.pending);
});
```

The SDK reconnects automatically. Read cached state only when game.fresh is true.
