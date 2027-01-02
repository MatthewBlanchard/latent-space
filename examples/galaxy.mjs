import { unpack } from "./block.mjs";
import { decode } from "./wire.mjs";

// Share only the immutable chart across sessions. Intel belongs to one client.
let recent;
export function atlas({ book, depot, slots, supplies, industry, station, connected = () => true }) {
  let chart = recent,
    epoch = 0;
  const seen = new Map(),
    discoveries = new Map(),
    views = new Map();
  function install(raw) {
    const bytes = new Uint8Array(raw);
    if (
      recent?.bytes.length === bytes.length &&
      recent.bytes.every((b, i) => b === bytes[i])
    ) {
      chart = recent;
      return;
    }
    const { chart: data, version, catalog } = decode(unpack(raw));
    if (!data) {
      chart = recent = { rows: [], names: new Map(), version, catalog, bytes: bytes.slice() };
      views.clear();
      seen.clear();
      discoveries.clear();
      return;
    }
    Object.freeze(data.homeDepot); Object.freeze(data.openingDepot);
    if (data.openingSupplies) Object.freeze(data.openingSupplies);
    const names = new Map(data.rows.map(([name], i) => [name, i]));
    for (const seed of Object.values(data.quotes)) {
        seed.orders.forEach(Object.freeze);
        Object.freeze(seed.orders);
        Object.freeze(seed.history);
        Object.freeze(seed);
      }
    for (const row of data.rows) Object.freeze(row[3]);
    recent = chart = { ...data, names, version, catalog, bytes: bytes.slice() };
    views.clear();
    seen.clear();
    discoveries.clear();
  }
  function observe(key, value) {
    if (key.startsWith("discovery/")) {
      discoveries.set(Number(key.slice(10)), value);
    } else if (key.startsWith("intel/")) {
      const id = Number(key.slice(6));
      if (value.lost) {
        if (seen.has(id)) seen.get(id).present = false;
      } else {
        if (value.discovery) discoveries.set(id, value.discovery);
        seen.set(id, { ...value, present: true, received: performance.now() });
      }
    }
  }
  function intel(id) {
    const v = seen.get(id);
    if (!v) return;
    // Expand only when the SDK consumer reads this observation. Most fleet
    // updates are replaced before a player opens the tactical view.
    if (v.contactRuns) {
      const contacts = [];
      for (const [first, last, place, ship] of v.contactRuns) {
        if (!Number.isSafeInteger(first) || !Number.isSafeInteger(last) ||
            first < 0 || last < first || last - first >= v.count - contacts.length)
          throw Error("Invalid contact range");
        for (let id = first; id <= last; id++) contacts.push([id, place, ship]);
      }
      if (contacts.length !== v.count) throw Error("Incomplete contact list");
      v.contacts = contacts;
      delete v.contactRuns;
    }
    return {
      ...v,
      lastObserved: v.at,
      age: Math.floor(performance.now() - v.received),
      live: v.present && connected(),
    };
  }
  function get(which) {
    if (!chart) return;
    const id = typeof which === "string" ? chart.names.get(which) : which;
    if (!Number.isInteger(id) || !chart.rows[id]) return;
    if (views.has(id)) return views.get(id);
    const [name, x, y, lanes, specialty, layout, star, capacity, z, deposit] =
      chart.rows[id];
    const key = (place) => place.Orbit ?? place;
    function poi(place, kind, label, services) {
      const [parent, x, y] = chart.positions[layout][key(place)];
      return {
        id: id + "/" + key(place), name: label, kind, place,
        fly: { Fly: place }, position: { x, y },
        parentId: parent == null ? undefined : id + "/" + key(parent),
        dockable: !!services, services: services ?? [],
      };
    }
    const bodies = chart.layouts[layout].map(([kind, label], i) =>
      poi({ Orbit: i }, kind, layout === 0 ? label : name + " " + label));
    const types = [...new Set(Object.values(chart.fees).map(([f]) => f))];
    const core = id < chart.core;
    const hasBelt = id === 0 || !!deposit;
    const place = "Port";
    const port = {
      ...poi(place, "station", name + " " + chart.stationName,
        ["market", "industry", "storage", "recruitment"]),
      facilities: types.filter(t => t !== "shipyard").concat(
        chart.home.filter(([,site]) => site === ["NewSol","Proxima"][id]).map(([k]) => k)),
      get market() {
        const key = id === 0 ? "home" : specialty + (hasBelt ? "" : "/import");
        return book(id, place) ?? (core ? chart.quotes[key] : undefined);
      },
      get supplies() {
        return supplies?.(id, place) ?? (core ? (id ? chart.openingSupplies : chart.homeSupplies) : {});
      },
      get district() { return industry?.(id, place)?.district; },
      get rentals() { return industry?.(id, place)?.rentals ?? {}; },
      get production() {
        return slots(id, place) ?? {};
      },
      get manager() {
        return id < 2 ? station(["NewSol","Proxima"][id]) : undefined;
      },
    };
    const gate = poi(place, "gate", name + " Jump Point");
    const fuel = () => depot?.(id) ?? (core ? (id ? chart.openingDepot : chart.homeDepot) : undefined);
    const pump = {
      ...poi("FuelDepot", "fuel_depot", name + " Fuel Depot", ["refueling", "fuel storage"]),
      get stock() { return fuel()?.stock; },
      get capacity() { return fuel()?.capacity; },
      get price() { return fuel()?.price; },
      get playerOwned() { return fuel()?.playerOwned ?? fuel()?.owner != null; },
      get bid() { return this.playerOwned || this.stock === this.capacity ? null : this.price; },
    };
    const sites = core ? [
      { ...poi("Shipyard", "shipyard", name + " Shipyard", ["construction", "repairs"]),
        facilities: ["shipyard"], get production() { return port.production.shipyard ?? []; } },
    ] : [];
    if (core && hasBelt) sites.push(poi("Outpost", "outpost", name + " Outpost", ["storage"]));
    const established = () => core || !!book(id, place);
    const belt = {
      ...poi("Field", "belt", name + " " + chart.belt),
      capacity,
      specialty,
      densityPercent: deposit?.[0],
      get deposits() {
        const extra = discoveries.get(id)?.deposits ?? [];
        return extra.map((v, i) => ({
          ...v, index: i + 1, remaining: intel(id)?.reserves?.[i],
          stock: intel(id)?.stocks?.[i],
          select: { Frontier: { SelectDeposit: i + 1 } },
        }));
      },
      get resources() {
        return intel(id);
      },
    };
    const view = {
      id,
      name,
      x,
      y,
      z,
      star,
      specialty,
      core: id < chart.core,
      security: id < chart.core ? "policed" : "wild",
      sovereignty: id < chart.core ? "NPC" : null,
      jumpLanes: lanes,
      lanes,
      get stations() { return established() ? [port] : []; },
      get fuelDepot() { return fuel() ? pump : undefined; },
      get structures() { return [...this.stations, ...(fuel() ? [pump] : []), ...sites]; },
      asteroidBelts: hasBelt ? [belt] : [],
      planets: bodies.filter((b) => b.kind === "planet"),
      moons: bodies.filter((b) => b.kind === "moon"),
      get pois() { return [established() ? port : gate, ...(fuel() ? [pump] : []), ...sites, ...this.asteroidBelts, ...bodies]; },
      hasFacility: (type) => view.structures.some((p) => p.facilities?.includes(type)),
      travel(from, to, ship) {
        const a = this.pois.find(p => p.id === from.id)?.position;
        const b = this.pois.find(p => p.id === to.id)?.position;
        if (!a || !b || from.id === to.id) throw RangeError("Invalid local flight");
        const near = (a.x-b.x)**2 + (a.y-b.y)**2 <= 160**2;
        return { flight_ms: Math.ceil(ship.flight_ms / (near ? 4 : 1)),
          fuel_cost: Math.ceil(ship.fuel_cost / (near ? 2 : 1)) };
      },
      industry: {
        slotsPerFacility: chart.slots,
        fee: (recipe) => chart.fees[recipe]?.[1],
        // Indicative index only. Actual installation fees stay recipe-based.
        get manufacturingCost() {
          return 0.01 + 0.14 * this.utilization ** 2;
        },
        get utilization() {
          const t = epoch;
          let busy = 0;
          for (const p of view.stations)
            for (const times of Object.values(p.production))
              busy += times.filter((at) => at > t).length;
          return busy / (view.stations.length * types.length * chart.slots || 1);
        },
      },
      get intelligence() {
        return intel(id);
      },
      get discovery() {
        return discoveries.get(id);
      },
    };
    views.set(id, view);
    return view;
  }
  const galaxy = {
    get drillSeed() { return chart?.catalog?.drill_seed; },
    get version() {
      return chart?.version;
    },
    // Static rows only. Never materialize POIs or retain private observations here.
    chart() {
      return (chart?.rows ?? []).map(([name, x, y, lanes, specialty, , star, , z], id) =>
        ({id, name, x, y, z, lanes, specialty, star, core: id < chart.core}));
    },
    intel,
    discovery: id => discoveries.get(id),
    catalog() {
      return structuredClone(chart?.catalog ?? null);
    },
    lanes(id) {
      return chart?.rows[id]?.[3];
    },
    route(origin, destination) {
      // Search the compact chart without allocating system views or reading intel.
      const rows = chart?.rows;
      if (!rows?.[origin] || !rows[destination]) return;
      const parent = new Map([[origin, null]]);
      const queue = [origin];
      for (let i = 0; i < queue.length && !parent.has(destination); i++) {
        const id = queue[i];
        for (const next of rows[id][3]) {
          if (parent.has(next)) continue;
          parent.set(next, id);
          queue.push(next);
        }
      }
      if (!parent.has(destination)) return;
      const path = [];
      for (let id = destination; id !== null; id = parent.get(id)) path.push(id);
      return path.reverse();
    },
    systems: {
      get,
      get size() {
        return chart?.rows.length ?? 0;
      },
      *[Symbol.iterator]() {
        for (let i = 0; i < this.size; i++) yield get(i);
      },
      withinJumps(origin, radius) {
        return galaxy.withinJumps(origin, radius).map(get);
      },
    },
    withinJumps(origin, radius) {
      const start = get(origin);
      if (!start || !Number.isInteger(radius) || radius < 0)
        throw RangeError("Invalid origin or radius");
      const result = [start.id],
        visited = new Set([start.id]);
      let i = 0;
      for (let depth = 0; depth < radius && i < result.length; depth++) {
        const end = result.length;
        for (; i < end; i++)
          for (const id of chart.rows[result[i]][3]) {
            if (!visited.has(id)) {
              visited.add(id);
              result.push(id);
            }
          }
      }
      return result;
    },
  };
  return {
    galaxy,
    install,
    observe,
    clear() {
      seen.clear();
      discoveries.clear();
      epoch = 0;
    },
    clock(t) {
      epoch = Math.max(epoch, t ?? 0);
    },
    // The sandbox receives reserve deltas even when no pilot moves.
    // Preserve last-known observations outside sensor coverage.
    replenish(reserves, field) {
      if (seen.get(0)?.present) seen.get(0).remaining = field;
      for (const [site, stock] of Object.entries(reserves ?? {})) {
        const id = site % chart.rows.length;
        const v = seen.get(id);
        if (!v?.present) continue;
        const vein = Math.floor(site / chart.rows.length);
        if (!vein) {
          v.stock = {ore: stock[0], [get(id).specialty]: stock[1]};
          v.remaining = stock[0] + stock[1];
        } else if (v.stocks) {
          v.stocks[vein - 1] = stock;
          v.reserves[vein - 1] = stock[0] + stock[1];
        }
      }
    },
    leaveExcept(ids) {
      for (const [s, v] of seen) if (!ids.has(s)) v.present = false;
    },
  };
}

// Untouched ships do not need a stored physics record or a per-tick feed.
export function arrivalBody(id) {
  const angle = (id * 137508) % 360000, a = angle * Math.PI / 180000;
  return {x:Math.round(3200*Math.cos(a)), y:Math.round(3200*Math.sin(a)),
    vx:0, vy:0, heading:(angle+180000)%360000, at_ms:0};
}
