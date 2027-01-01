# Latent Space

Latent Space is a multiplayer space game where you program your fleet. Write a script or ask an AI agent to fly your ships. The viewer shows what they’re doing, and the server keeps running their orders while you’re away.

![The galaxy map showing a 24-jump route from New Sol and a Kestrel’s mining queue](assets/galaxy.jpg)

The war that shattered the empire destroyed Sol. From New Sol Gateway, you can reach 2,500 systems. Only 100 are policed. A mining run close to home pays for fuel. Farther out, you may need to build the depot yourself.

## Why I built Latent Space

I love playing SpaceMolt. I built Latent Space as an open source alternative so I could try out four changes I kept wishing for while I played.

- **Tickless play.** Each action has its own clock. When a ship finishes mining, it can start its next queued order immediately, without waiting for a galaxy-wide tick.
- **Optimized for large fleets.** I want a group of friends to be able to host thousands of ships on a cheap server. The simulation schedules work when it’s due and skips idle pilots and systems.
- **A bigger, more dynamic galaxy.** With 2,500 systems and only 100 under police protection, there’s room for players to reshape trade routes. A fuel depot can turn a backwater into a busy stop. Pirates can make the long way around worth taking.
- **The same rules for everyone.** If a tactic is off-limits, the server should enforce that limit for every player, whether they fly by hand, write scripts or use AI agents. Fair play shouldn’t depend on an honor code.

## Hosting goals

Our [performance goal](docs/design.md#speed-and-reliability-at-10000-concurrent-pilots) is **100 concurrent players running 10,000 active bots** (100 each) on a single VPS for **$30/month or less**.

**The fleet size looks achievable. The $30 budget is still an open question.** In [local tests of the proposed storage changes](https://github.com/MatthewBlanchard/latent-space/pull/15), 100 subscribed clients ran 10,000 pilots. When all 100 clients submitted orders together, the server acknowledged 95% of orders within 38 ms in both test waves. With orders spread out over time, some waves still missed our 50 ms target, even with no other benchmarks running.

The changes cut disk writes by 56% in a short comparison. At the rate measured in three isolated waves, the server would write about 11 TB over 30 days. That measures cumulative writes. The database grows much more slowly. We still need a full day of mixed gameplay on a VPS to verify latency, disk performance, storage growth and bandwidth costs.

## Play locally

You’ll need Bash, a current stable Rust toolchain and Node.js 24 for this example.

```sh
git clone https://github.com/MatthewBlanchard/latent-space.git
cd latent-space
./play viewer
```

Once the server starts, open [the viewer](http://127.0.0.1:4317/) and select **Open viewer**. In a second terminal, run this from the repository root.

```sh
node examples/trip.mjs
```

Select **Kestrel · 0** to watch it mine ore, dock and sell the cargo. On a fresh save, the trip takes about 33 seconds and earns 20 credits. [Open the script](examples/trip.mjs) to see how it works.

## Program your fleet in any language

Export the bundled SDK from the client (`LatentSpace --export-sdk`, or **Download SDK** in the viewer) and control your fleet directly from ordinary scripts — no MCP server required.

```python
from latent_space import Actions, Changes, Client, Places

with Client("ws://127.0.0.1:4317/ws") as game:  # set LATENT_TOKEN or token=... for a shared world
    path = game.route(0, 10)  # local cache read (zero network requests)
    batch = game.prepare_batch(0, [
        Actions.undock, Actions.fly(Places.field), Actions.gather,
        Actions.fly(Places.port), Actions.dock, Actions.sell,
    ])
    result = game.queue_many([batch])[0]
    if "accepted" in result:
        pilot = game.wait_idle(0, result["accepted"]["revision"], 60_000)
        if pilot.get("failure"):
            game.edit_queue(game.prepare_edit(0, pilot["revision"], Changes.clear))
```

- **22 languages, generated from Rust.** First-class Python, JavaScript, TypeScript, Rust, Go and C# plus 16 generated bindings, a JSON Lines adapter (`LatentSpace --sdk`), and JSON Schemas (`api.json`, `results.schema.json`, `queue_many.schema.json`, `edit_queue.schema.json`, `failure.schema.json`). Python, JavaScript and TypeScript include `Actions`, `Frontier`, `Places` and `Changes` wire builders; Rust provides typed enums and `*_typed` methods.
- **Local cache and event-driven waits.** Reads (`chart`, `system`, `route`, `within_jumps`, `pilot`, `book`, `org_storage`) hit the session’s local cache with zero network requests. Wait on `wait_idle`, `wait_change` and `wait_updates` instead of polling.
- **Durable queues and live edits.** `prepare_batch` and `prepare_edit` allocate idempotent request IDs for crash-safe retries, `queue_many` submits up to 128 batches at once, and `edit_queue` applies revision-checked `Pause`, `Cancel`, `Clear` or `Replace` edits with typed `Failure` reasons.
- **Headless, desktop or practice.** Connect headlessly to a shared world with `LATENT_TOKEN` (or `token=...`) and no viewer running, issue revocable per-tool grants through the desktop client, or iterate safely in a disposable world with `bash trip.sh python --practice`.

## Try a combat drill

Run `target/steam-linux/LatentSpace --combat` in a packaged Linux build. From source, run `./play combat` and open [Combat practice](http://127.0.0.1:4318/drill). You fly a Kestrel against a heavier Atlas in a disposable local world. Try **Withdraw**, then **Face** to turn back toward the Atlas while drifting away. **Engage** arms both ships. Watch the shaded firing arc and the dotted velocity vector. [Combat orders](docs/frontier.md#combat-orders) work in ordinary fleet scripts too.

## Keep playing

- [Linux client](docs/guide.md#run-the-linux-client) — launch the viewer, copy an agent prompt or download the SDK.
- [SDK guide](viewer/sdk.md) — start with Python, JavaScript, TypeScript, Rust, Go, C# or any of the 16 generated bindings.
- [Frontier guide](docs/frontier.md) — survey belts, trade, manufacture goods and fight pirates.
- [Private multiplayer](docs/guide.md#play-with-separate-orgs) — host a persistent world with separate player accounts.

This is an early build. Saves may break between versions. Keep the local sandbox on loopback because anyone with access can issue orders.

## Licensing

The game uses [AGPLv3](LICENSE). The SDK and protocol use [MIT](sdk/LICENSE). Your own controller can use the license you choose.

[License details](docs/licensing.md) · [Contributing](CONTRIBUTING.md)
