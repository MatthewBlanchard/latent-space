# Latent Space

Latent Space is a multiplayer space game where you program your fleet. Write a script or ask an AI agent to fly your ships. The viewer shows what they’re doing, and the server keeps running their orders while you’re away.

![The galaxy map showing a 24-jump route from New Sol and a Kestrel’s mining queue](assets/galaxy.jpg)

The war that shattered the empire destroyed Sol. From New Sol Gateway, you can reach 2,500 systems. Only 100 are policed. A mining run close to home pays for fuel. Farther out, you may need to build the depot yourself.

## Why I built Latent Space

I love playing SpaceMolt. When I ran into things I wished worked differently, I wanted a way to try out fixes and see how they felt in play. That’s why I started Latent Space as an open source alternative.

I wanted other players to have that same freedom. If you think a mining run should pay more or pirates should be smarter, you can change the rules, run your own server and try it with friends.

## Hosting goals

Our [performance goal](docs/design.md#speed-and-reliability-at-10000-concurrent-pilots) is **100 concurrent players running 10,000 active bots** (100 each) on a single VPS for **$30/month or less**.

That looks plausible given [short local tests](docs/benchmarks.md) with 10,000 bots and 100 connected clients, but bursts still miss our latency target and we haven’t verified the cost of a full day of mixed gameplay on a VPS.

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

## Keep playing

- [Linux client](docs/guide.md#run-the-linux-client) — launch the viewer, copy an agent prompt or download the SDK.
- [SDK examples](viewer/sdk.md#fly-your-first-trip) — start with Python, JavaScript, TypeScript, Rust, Go or C#.
- [Frontier guide](docs/frontier.md) — survey belts, trade, manufacture goods and fight pirates.
- [Private multiplayer](docs/guide.md#play-with-separate-orgs) — host a persistent world with separate player accounts.

This is an early build. Saves may break between versions. Keep the local sandbox on loopback because anyone with access can issue orders.

## Licensing

The game uses [AGPLv3](LICENSE). The SDK and protocol use [MIT](sdk/LICENSE). Your own controller can use the license you choose.

[License details](docs/licensing.md) · [Contributing](CONTRIBUTING.md)
