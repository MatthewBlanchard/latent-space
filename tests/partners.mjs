// Linux, Node 24. Use a locked release binary and the bundled economy.
import { fleet } from "../examples/fleet.mjs";
import { operate } from "../examples/partners.mjs";
import { server, sample } from "./world.mjs";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import assert from "node:assert/strict";

const liquidated = [0, 0];
const cycles = Number(process.argv[2] ?? 2);
// Each starter has fuel for 30 trips. The book retains 128 trades.
assert.ok(Number.isSafeInteger(cycles) && cycles > 0 && cycles <= 30);
const alwaysMine = process.argv.includes("--always-mine");
const root = mkdtempSync("target/partners-");
const path = root + "/world.sqlite";
const keys = JSON.parse(
  execFileSync(
    process.env.AGENTIC_BIN ?? "target/release/agentic-space",
    ["create-shared", "north", "south"],
    { env: { ...process.env, AGENTIC_DB: path } },
  ),
);
const host = server(path);
const clients = [],
  latency = [];
let bytes = 0,
  trips = 0;
function metrics() {
  const { t, user, sys, peakMiB } = sample(host);
  const io = readFileSync("/proc/" + host.pid + "/io", "utf8");
  return {
    t,
    cpu: user + sys,
    peakMiB,
    writes: Number(io.match(/^write_bytes: (\d+)/m)[1]),
    size: statSync(path).size + statSync(path + "-wal").size,
  };
}
try {
  const url = await host.ready;
  const before = metrics();
  for (const key of [keys.north, keys.south]) {
    const client = fleet(url, key, {
      onWire: (data) => {
        bytes += data.byteLength;
      },
    });
    const submit = client.queueMany;
    client.queueMany = async (batches, options) => {
      const start = performance.now();
      const result = await submit(batches, options);
      latency.push(performance.now() - start);
      return result;
    };
    clients.push(client);
  }
  await Promise.all(
    clients.map((c) =>
      operate(c, cycles, {
        alwaysMine,
        report(event) {
          if (event.mine) trips++;
          if (event.liquidated) liquidated[event.pilot] += event.liquidated;
          console.log(event);
        },
      }),
    ),
  );
  const after = metrics();
  const elapsed = after.t - before.t;
  latency.sort((a, b) => a - b);
  const percentile = (p) => latency[Math.ceil(latency.length * p) - 1];
  const history = clients[0].exchange(0, "Port").history;
  const trades = (item) => history.filter((t) => t.item === item);
  const volume = (item) => trades(item).reduce((n, t) => n + t.units, 0);
  const stored = clients.reduce(
    (n, c, i) => n + (c.account(0, "Port", i).goods.ore ?? 0),
    0,
  );
  assert.equal(volume("ore") + stored + cycles * 10, trips * 10);
  if (cycles <= 3) assert.equal(stored, 0);
  assert.equal(volume("parts"), cycles * 3);
  assert.ok(trades("parts").every((t) => t.price >= 100));
  assert.equal(volume("plate"), liquidated[0] + liquidated[1]);
  const proceeds = trades("ore")
    .concat(trades("plate"))
    .reduce((sum, t) => sum + t.price * t.units, 0);
  let wallets = 0;
  for (const [i, c] of clients.entries()) {
    const pilot = c.pilot(i);
    const account = c.account(0, "Port", i);
    const sold = Math.floor((cycles + 1 - i) / 2);
    assert.deepEqual(c.exchange(0, "Port").history, history);
    assert.equal(c.account(0, "Port", 1 - i), undefined);
    assert.equal(c.pilot(1 - i), undefined);
    assert.equal(pilot.pending, 0);
    assert.equal(pilot.paused, false);
    assert.equal(pilot.ore, 0);
    assert.deepEqual(account.orders, []);
    assert.equal(account.credits, 0);
    assert.equal(account.goods.plate, 2 * cycles - sold - liquidated[i]);
    assert.equal(account.goods.parts ?? 0, (cycles - sold) * 3);
    wallets += pilot.credits;
  }
  assert.equal(wallets, proceeds - 300 * cycles);
  console.log({
    cycles,
    alwaysMine,
    rate: Number(process.env.AGENTIC_BENCH_RATE ?? 1),
    elapsed,
    cpu: after.cpu - before.cpu,
    peakMiB: after.peakMiB,
    writes: after.writes - before.writes,
    growth: after.size - before.size,
    bytes,
    submissions: latency.length,
    p95: percentile(0.95),
    p99: percentile(0.99),
    trips,
    tripsPerSecond: trips / elapsed,
    tradesPerSecond: history.length / elapsed,
    buildsPerSecond: (3 * cycles) / elapsed,
    pending: 0,
    wallets,
    stored,
  });
} finally {
  for (const c of clients) c.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
