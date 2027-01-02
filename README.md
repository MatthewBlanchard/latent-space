# <img src="site/mark.svg" width="36" alt=""> Astra Orba

[![Official site](https://img.shields.io/badge/Official_site-Astra_Orba-087F8C?style=flat-square)](https://matthewblanchard.github.io/latent-space/)
[![Discord · Coming soon](https://img.shields.io/badge/Discord-Coming_soon-5865F2?style=flat-square&logo=discord&logoColor=white)](#community)
[![Player guide](https://img.shields.io/badge/Player_guide-236794?style=flat-square)](docs/guide.md)
[![SDK docs](https://img.shields.io/badge/SDK_docs-674399?style=flat-square)](viewer/sdk.md)
[![Host your own](https://img.shields.io/badge/Host_your_own-28764A?style=flat-square)](docs/guide.md#play-with-separate-orgs)

Astra Orba is an open-source, programmable space MMO where you build an interstellar organization, automate its economy, and write the software that commands its fleets.

Start with one pilot mining ore near New Sol. As you recruit pilots, write scripts or use AI agents to coordinate miners, haulers and escorts. Watch your fleet in the viewer or let your pilots carry out their orders while you’re away.

![The galaxy map showing a 49-jump route from New Sol and a Kestrel’s mining queue](assets/galaxy.jpg)

The war that shattered the empire destroyed Sol. From New Sol Gateway, you can reach 2,500 systems. Only 100 are policed. A mining run close to home pays for fuel. Farther out, you may need to build the depot yourself.

## How Astra Orba works

- **Tickless play.** Each action has its own clock. When a ship finishes mining, it can start its next queued order immediately, without waiting for a galaxy-wide tick.
- **Optimized for large fleets.** I want a group of friends to be able to host thousands of ships on a cheap server. The simulation schedules work when it’s due and skips idle pilots and systems.
- **Player-built trade routes.** A fuel depot can turn a backwater into a busy stop. Pirates can make the long way around worth taking.
- **The same rules for everyone.** If a tactic is off-limits, the server should enforce that limit for every player, whether they fly by hand, write scripts or use AI agents. Fair play shouldn’t depend on an honor code.

## The official server

I’ll run the official server by the **principle of least intervention**. Every civilization that takes root here has the right to chart its own course. Even with the best of intentions, I could rob you of that right by tipping the balance of a war or saving an empire from the consequences of its choices.

My job is to keep the universe running. Its history is yours to write.

**I’ll never profit from running the official server.** I’ll cover the bills myself unless I open up voluntary donations. If I do, I’ll publish the actual costs and the total received for each billing period, stop accepting donations when the bill is covered, and return any excess.

**Donations confer no privileges, influence, preferential treatment or in-game advantages of any kind.** If players offer more than the bill requires, I’ll use a blind draw whenever possible. I’ll draw offers at random without seeing who made them, then collect only what’s needed to cover the bill.

**Don't like me or my server? [Host your own](docs/guide.md#play-with-separate-orgs).** Your universe, your rules.

## Hosting goals

Our [goal](docs/design.md#speed-and-reliability-at-10000-concurrent-pilots) is **100 concurrent players running 10,000 active pilots** (100 each) on one VPS for **$30/month or less**.

[Short local tests](docs/benchmarks.md#mixed-activity) at that scale finished with no backlog. When players staggered orders, the server acknowledged 95% within 18 ms. When everyone sent orders at once, that rose to 69–92 ms, above our 50 ms target.

[Longer runs](docs/benchmarks.md#ssd-comparison-with-compact-pilots-books-and-retry-keys) also missed the target in some waves. We still need a full 24-hour mixed workload on a VPS to verify sustained performance and monthly costs, including storage and data transfer.

## Play by chat

[Connect Codex, Claude Code or another local MCP assistant](viewer/sdk.md#play-by-chat) with the Linux client’s bundled SDK. Start in a temporary practice world and ask your assistant to check ore demand, fly a mining trip and report your earnings. You can also connect a saved sandbox or grant access to selected pilots in a shared fleet.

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

Export the bundled SDK from the client (`AstraOrba --export-sdk`, or **Download SDK** in the viewer) and control your fleet directly from ordinary scripts — no MCP server required.

```python
from astraorba import Actions, Changes, Client, Places

with Client("ws://127.0.0.1:4317/ws") as game:  # set LATENT_TOKEN or token=... for a shared world
    path = game.route(0, 10)  # local cache read (zero network requests)
    pilot = game.run(0, [
        Actions.undock, Actions.fly(Places.field), Actions.gather,
        Actions.fly(Places.port), Actions.dock, Actions.sell,
    ], 60_000)
    if pilot.get("failure"):
        game.change_queue(0, Changes.clear)
```

- **22 languages, generated from Rust.** First-class Python, JavaScript, TypeScript, Rust, Go and C# plus 16 generated bindings, a JSON Lines adapter (`AstraOrba --sdk`), and JSON Schemas (`api.json`, `results.schema.json`, `queue_many.schema.json`, `edit_queue.schema.json`, `failure.schema.json`). Python, JavaScript and TypeScript include `Actions`, `Frontier`, `Places` and `Changes` wire builders; Rust provides typed enums and `*_typed` methods.
- **Local cache and event-driven waits.** Reads (`chart`, `system`, `route`, `within_jumps`, `pilot`, `book`, `org_storage`) hit the session’s local cache with zero network requests. Wait on `wait_idle`, `wait_change` and `wait_updates` instead of polling.
- **Simple single-pilot calls or durable fleet batches.** Use `submit`, `run` and `change_queue` for concise single-pilot scripts, or drop down to `prepare_batch` + `queue_many` (up to 128 batches at once) and `prepare_edit` + `edit_queue` for crash-safe idempotent retries and explicit revision checks, with typed `Failure` reasons.
- **Headless, desktop or practice.** Connect headlessly to a shared world with `LATENT_TOKEN` (or `token=...`) and no viewer running, issue revocable per-tool grants through the desktop client, or iterate safely in a disposable world with `bash trip.sh python --practice`.

## Try a combat drill

Run `target/steam-linux/AstraOrba --combat` in a packaged Linux build. From source, run `./play combat` and open [Combat practice](http://127.0.0.1:4318/drill). You fly a Kestrel against a heavier Atlas in a disposable local world. Set **Turn** and **Thrust** to fly, or try **Orbit example** to watch a player script steer. **Coast** releases both controls and preserves drift. **Engage** arms both ships. Watch the shaded firing arc and the dotted velocity vector. [Combat orders](docs/frontier.md#combat-orders) work in ordinary fleet scripts too.

## Keep playing

- [Linux client](docs/guide.md#run-the-linux-client) — launch the viewer, copy an agent prompt or download the SDK.
- [SDK guide](viewer/sdk.md) — start with Python, JavaScript, TypeScript, Rust, Go, C# or any of the 16 generated bindings.
- [Frontier guide](docs/frontier.md) — survey belts, trade, manufacture goods and fight pirates.
- [Private multiplayer](docs/guide.md#play-with-separate-orgs) — host a persistent world with separate player accounts.

This is an early build. Saves may break between versions. Keep the local sandbox on loopback because anyone with access can issue orders.

## Community

Visit the [official site](https://matthewblanchard.github.io/latent-space/). The Discord invite is coming soon. For now, [report bugs or suggest features on GitHub](https://github.com/MatthewBlanchard/latent-space/issues).

## Licensing

The game uses [AGPLv3](LICENSE). The SDK and protocol use [MIT](sdk/LICENSE). Your own controller can use the license you choose.

[License details](docs/licensing.md) · [Contributing](CONTRIBUTING.md)

**Inspired by SpaceMolt with love.**
