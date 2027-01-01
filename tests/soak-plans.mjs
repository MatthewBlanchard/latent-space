import { patrolBase } from "./hive-fixture.mjs";
// One closed route per pilot. Only the opening fixture writes outside the server.
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { trip } from "../examples/client.mjs";
import { seed } from "./world.mjs";

const cmd = (Frontier) => ({ Frontier });
const fly = (Fly) => ({ Fly });
const mining = [
  ...trip.slice(0, -1),
  { Deposit: { storage: "org", items: [{ item: "ore", quantity: "all" }] } },
];
const topUp = [
  "Undock",
  fly("FuelDepot"),
  "Dock",
  "Refuel",
  "Undock",
  fly("Port"),
  "Dock",
];
const mine = [...mining, ...mining, ...topUp];
const factory = (buy) =>
  Array.from({ length: 4 }, () => [
    cmd({ Limit: { item: "ore", buy, units: 5, price: 1000 } }),
    cmd({ Build: "refine" }),
    cmd("WaitForIndustry"),
  ]).flat();
const buy = factory(true),
  sell = factory(false);
const patrol = ({ home, belt }) => [
  "Undock",
  cmd({ Jump: belt }),
  fly("Field"),
  cmd({ Target: "Pirates" }),
  cmd({ Target: null }),
  fly("Port"),
  cmd({ Jump: home }),
  fly("Shipyard"),
  "Dock",
  cmd("RepairHull"),
  ...topUp,
];

export function routes(chart, orgs) {
  const paths = [];
  for (const s of chart.systems) {
    if (s.core || !s.asteroidBelts.length) continue;
    const home = s.lanes.find((id) => chart.systems.get(id).core);
    if (home !== undefined) paths.push({ home, belt: s.id });
    if (paths.length === orgs) break;
  }
  assert.ok(paths.length > 0);
  return Array.from({ length: orgs * 100 }, (_, id) => {
    const i = id % 100,
      org = Math.floor(id / 100);
    if (i === 99 && paths[org])
      return {
        home: paths[org].home,
        actions: patrol(paths[org]),
        role: "patrol",
      };
    if (i < 5) return { home: org, actions: sell, role: "seller" };
    if (i < 10) return { home: (org + 1) % orgs, actions: buy, role: "buyer" };
    return { home: 0, actions: mine, role: "miner" };
  });
}

// Spread inactive holdings across the same markets the active traders use.
// Never change a pilot's working account or the active recipes' ore supply.
function* holdings(plans, stations) {
  const markets = plans.length / 100;
  assert.ok(Number.isInteger(stations) && stations >= 0 && stations < markets);
  if (!stations) return;
  for (const [id, { home }] of plans.entries()) {
    const start = (id + 1) % markets;
    for (let i = 0, n = 0; n < stations; i++) {
      const system = (start + i) % markets;
      if (system === home) continue;
      yield { id, system, units: 1 + (id + system) % 50 };
      n++;
    }
  }
}

// Use non-ore items so the mining audit and recipe inputs remain unchanged.
function holdingsStock(id, system, plate, varied) {
  if (!varied) return { plate };
  return {
    plate,
    circuit: 1 + (id * 19 + system) % 1031,
    parts: 1 + (id * 17 + system * 7) % 881,
    fuel: 1 + (id + system * 29) % 3001,
  };
}

export function verifyHoldings(clients, plans, stations, varied = false) {
  for (const { id, system, units } of holdings(plans, stations)) {
    const account = clients[Math.floor(id / 100)].account(system, "Port", id);
    assert.deepEqual(account.goods, holdingsStock(id, system, units, varied));
    assert.equal(account.credits, 0);
    assert.deepEqual(account.orders, []);
  }
}

export function prepare(path, plans, reserve, stations = 0, varied = false) {
  seed(path, plans.length);
  const db = new DatabaseSync(path);
  const ports = new Map(),
    pumps = new Map();
  const { district } = JSON.parse(
    db.prepare("SELECT data FROM exchanges WHERE station='0/Port'").get().data,
  );
  let field = 0,
    stock = 0;
  try {
    db.exec("BEGIN");
    const place = db.prepare(
      "UPDATE pilots SET data=json_set(data,'$.profile.system',cast(? as integer),'$.credits',cast(? as integer)) WHERE id=?",
    );
    for (const [id, p] of plans.entries()) {
      const { role, home } = p;
      if (role === "patrol") patrolBase(db, p.actions[1].Frontier.Jump, 100 * reserve);
      place.run(home, 21000 * reserve, id);
      if (role === "miner") {
        field += 20 * reserve;
      } else {
        const port = ports.get(home) ?? {
          district,
          accounts: {},
          orders: [],
          slots: {},
          history: [],
        };
        const goods =
          role === "patrol"
            ? { plate: 4 * reserve }
            : { ore: (role === "seller" ? 40 : 20) * reserve };
        stock += goods.ore ?? 0;
        port.accounts[id] = { goods, credits: 0 };
        ports.set(home, port);
      }
      if (role === "miner" || role === "patrol")
        pumps.set(
          home,
          (pumps.get(home) ?? 0) + (role === "miner" ? 120 : 400) * reserve,
        );
    }
    db.prepare(
      "UPDATE definitions SET catalog=json_set(catalog,'$.items.ore.field_stock',cast(? as integer))",
    ).run(field + stock);
    db.prepare("UPDATE materials SET field=? WHERE item='ore'").run(field);
    for (const { id, system, units } of holdings(plans, stations)) {
      const { accounts } = ports.get(system);
      assert.ok(!accounts[id]);
      accounts[id] = { goods: holdingsStock(id, system, units, varied), credits: 0 };
    }
    const book = db.prepare("INSERT OR REPLACE INTO exchanges VALUES(?,?)");
    for (const [s, x] of ports) book.run(s + "/Port", JSON.stringify(x));
    const pump = db.prepare("INSERT OR REPLACE INTO fuel_depots VALUES(?,?)");
    for (const [s, n] of pumps)
      pump.run(
        s,
        JSON.stringify({
          owner: null,
          stock: n,
          capacity: n,
          price: 1,
          credits: 0,
        }),
      );
    db.exec("COMMIT");
  } finally {
    db.close();
  }
}

export async function verify(clients, plans, reserve, wave, spent) {
  const remaining = new Map();
  for (const [org, c] of clients.entries()) {
    assert.ok(c.fresh);
    assert.equal(c.pilotIds().length, 100);
    let miners = 0;
    for (const id of c.pilotIds()) {
      const { role, home, actions } = plans[id],
        p = c.pilot(id);
      assert.equal(Math.floor(id / 100), org);
      assert.equal(p.pending, 0);
      assert.ok(p.docked && !p.paused && p.place === "Port" && p.ore === 0);
      assert.equal(p.profile?.system ?? 0, home);
      assert.equal(p.queue_end, actions.length * wave);
      if (role === "miner" || role === "patrol") {
        remaining.set(
          home,
          (remaining.get(home) ?? 0) +
            (role === "miner" ? 120 : 400) * reserve -
            spent[id],
        );
        if (role === "miner") miners++;
        else {
          assert.equal(p.profile.damage, 0);
          assert.equal(p.profile.clones, 0);
        }
        assert.equal(
          p.credits,
          21000 * reserve - spent[id],
        );
        assert.ok(p.fuel >= 1180);
      } else {
        const a = c.account(home, "Port", id);
        assert.deepEqual(a.orders, []);
        assert.equal(a.credits, role === "seller" ? 20000 * wave : 0);
        assert.equal(
          p.credits,
          21000 * reserve - (role === "seller" ? 400 : 20400) * wave,
        );
        assert.equal(a.goods.plate, 8 * wave);
        assert.equal(
          a.goods.ore ?? 0,
          role === "seller" ? 40 * (reserve - wave) : 20 * reserve,
        );
      }
    }
    assert.equal(c.orgStorage("Port").ore, miners * 20 * wave);
  }
  // Public pump updates and private completion receipts travel on separate feeds.
  await clients[0].waitFor(
    () =>
      Array.from(remaining).every(
        ([s, stock]) =>
          clients[0].galaxy.systems.get(s).fuelDepot.stock === stock,
      ),
    5000,
  );
}
