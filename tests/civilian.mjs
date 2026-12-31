// Two real Org sessions. Compare with the previous release using --baseline.
import { fleet } from "../examples/fleet.mjs";
import { operate, offerSurplus } from "../examples/partners.mjs";
import { sample, server } from "./world.mjs";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, readFileSync, statSync } from "node:fs";

const rounds = Number(process.argv[2] ?? 4);
assert.ok(Number.isSafeInteger(rounds) && rounds >= 2 && rounds <= 30);
const waves = Number(
  process.argv[3]?.startsWith("--") ? 1 : (process.argv[3] ?? 1),
);
assert.ok(Number.isSafeInteger(waves) && waves > 0);
const platePrice = process.argv.includes("--premium") ? 1200 : 800;
const baseline = process.argv.includes("--baseline");
const rate = Number(process.env.AGENTIC_BENCH_RATE ?? 1);
const root = mkdtempSync("target/civilian-");
const path = root + "/world.sqlite";
const keys = Object.values(
  JSON.parse(
    execFileSync(
      process.env.AGENTIC_BIN ?? "target/release/agentic-space",
      ["create-shared", "north", "south"],
      { env: { ...process.env, AGENTIC_DB: path } },
    ),
  ),
);
let host,
  clients = [],
  bytes = 0,
  trips = 0;
const latency = [],
  fills = [];
let refuels = 0;
const port = (c) => c.galaxy.systems.get(0).stations[0];
const account = (c) => c.account(0, "Port", c.orgId);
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
async function start() {
  host = server(path);
  const url = await host.ready;
  const before = metrics();
  clients = keys.map((key, index) => {
    const c = fleet(url, key, {
      onWire: (data) => (bytes += data.byteLength),
      onFrame(frame) {
        // Record all public trades once, including those evicted from the 128-fill book.
        if (index === 0 && frame.key === "book/0/Port" && frame.value.trades) {
          for (const [at, item, price, units] of frame.value.trades)
            fills.push({ at, item, price, units });
        }
      },
    });
    const send = c.queueMany;
    c.queueMany = async (...args) => {
      if (args[0].some((b) => b.actions.includes("Refuel"))) refuels++;
      const start = performance.now();
      const result = await send(...args);
      latency.push(performance.now() - start);
      return result;
    };
    return c;
  });
  await Promise.all(clients.map((c) => c.ready));
  return before;
}
async function stop() {
  clients.forEach((c) => c.close());
  if (host) await host.stop();
  host = null;
}
try {
  const before = await start();
  const first = clients[0];
  const timeout = 30000 + Math.ceil((60_000 * rounds * 6) / rate);
  let initial,
    wallets,
    stock,
    minCash = Infinity,
    completed = 0;
  for (let wave = 0; wave < waves; wave++) {
    await Promise.all(
      clients.map((c) =>
        operate(c, rounds, {
          wave,
          report: (event) => {
            if (event.mine) trips++;
          },
        }),
      ),
    );
    const review = port(first).district.consumed.parts ?? 0;
    initial ??= port(first).district;
    wallets = clients.map((c) => c.pilot(c.orgId).credits);
    stock = clients.map((c) => account(c).goods);
    await Promise.all(clients.map((c) => offerSurplus(c, wave, platePrice)));
    await Promise.all(
      clients.map((c) =>
        c.waitFor(
          () =>
            port(c).district.review == null &&
            port(c).district.consumed.parts > review,
          timeout,
        ),
      ),
    );
    const d = port(first).district;
    assert.equal(
      d.treasury + d.procurement,
      25000 + d.taxes + d.sales + d.issued + d.savings,
    );
    if (!baseline)
      assert.equal(d.procurement, d.reserved + d.spent + d.savings);
    minCash = Math.min(minCash, d.treasury);
    completed++;
    if (first.exchange(0, "Port").orders.some((o) => !o.npc)) break;
  }
  const after = metrics(),
    received = bytes;
  const elapsed = after.t - before.t;
  const d = port(first).district;
  const history = fills.slice();
  const offered = first.exchange(0, "Port").orders.filter((o) => !o.npc);
  const snapshot = clients.map((c) => ({
    district: port(c).district,
    book: c.exchange(0, "Port"),
  }));
  // Restore from disk to distinguish durable settlement from transient SDK state.
  await stop();
  await start();
  let paid = 0;
  for (const [i, c] of clients.entries()) {
    assert.deepEqual(port(c).district, snapshot[i].district);
    assert.deepEqual(c.exchange(0, "Port"), snapshot[i].book);
    assert.equal(c.account(0, "Port", 1 - i), undefined);
    assert.equal(c.pilot(i).pending, 0);
    assert.equal(c.pilot(i).paused, false);
    assert.equal(c.pilot(i).credits, wallets[i]);
    const a = account(c);
    assert.equal(a.goods.parts ?? 0, 0);
    assert.equal(a.goods.plate ?? 0, 0);
    if (!baseline && !offered.length) {
      assert.deepEqual(a.orders, []);
      assert.ok(a.credits >= stock[i].parts * 80 + stock[i].plate * platePrice);
    }
    paid += a.credits;
  }
  const sales = history.filter(
    (t) => t.item === "plate" || (t.item === "parts" && t.price !== 100),
  );
  if (waves === 1)
    assert.equal(
      sales.reduce((sum, t) => sum + t.price * t.units, 0),
      paid,
    );
  for (const item of ["parts", "plate"]) {
    const remaining = offered
      .filter((o) => o.item === item)
      .reduce((n, o) => n + o.units, 0);
    const sold = sales
      .filter((t) => t.item === item)
      .reduce((n, t) => n + t.units, 0);
    assert.equal(sold + remaining, completed * rounds * 3);
  }
  assert.equal(
    d.treasury + d.procurement,
    25000 + d.taxes + d.sales + d.issued + d.savings,
  );
  if (!baseline) {
    assert.ok(d.projects > initial.projects);
    assert.ok(d.consumed.parts - initial.consumed.parts >= rounds * 3);
  }
  latency.sort((a, b) => a - b);
  console.log({
    rounds,
    waves,
    completed,
    refuels,
    minCash,
    platePrice,
    baseline,
    rate,
    trips,
    elapsed,
    cpu: after.cpu - before.cpu,
    peakMiB: after.peakMiB,
    writes: after.writes - before.writes,
    growth: after.size - before.size,
    received,
    p95: latency[Math.ceil(latency.length * 0.95) - 1],
    p99: latency[Math.ceil(latency.length * 0.99) - 1],
    trades: history.length,
    builds: completed * rounds * 3,
    paid: sales.reduce((sum, t) => sum + t.price * t.units, 0),
    spent: d.spent,
    reserved: d.reserved,
    savings: d.savings,
    totalProjects: d.projects,
    open: offered.reduce((n, o) => n + o.units, 0),
    projects: d.projects - initial.projects,
    partsUsed: d.consumed.parts - initial.consumed.parts,
    plateUsed: d.consumed.plate - initial.consumed.plate,
    treasury: d.treasury,
    issued: d.issued,
    pending: 0,
  });
  if (!baseline) {
    assert.equal(offered.length, 0);
    assert.equal(completed, waves);
    if (waves >= 20 && rounds === 4) assert.ok(d.projects > 40);
  }
} finally {
  await stop();
  rmSync(root, { recursive: true, force: true });
}
