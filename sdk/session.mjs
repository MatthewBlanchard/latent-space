import { steeringAction, field } from "./steering.mjs";
import api from "./api.json" with {type:"json"};
import { connect, trip, parseJson, stringifyJson } from "./client.mjs";
import { fleet } from "./fleet.mjs";
import { local } from "./local.mjs";

// Allocate once before submission. The caller can persist the entire intent
// before any network write and reuse it across process and viewer restarts.
const randomId = globalThis.newRequestId ?? (() =>
  crypto.randomUUID().replaceAll("-", ""));
// The prefix keeps new receipts together in SQLite. Ordering and uniqueness
// never depend on the clock. Preserve the entire random ID on every intent.
function requestId() {
  return Math.max(0, Date.now()).toString(16).padStart(12, "0") + randomId();
}
function prepare(pilot, fields) {
  return {pilot, request_id:requestId(), ...parseJson(stringifyJson(fields))};
}

// The sandbox and shared SDK already apply deliveries before notifying us.
export async function openSession(target, options = {}) {
  if (options === null || typeof options !== "object" || Array.isArray(options))
    throw Error("Invalid session options");
  const explicitToken = options.token;
  if (explicitToken !== undefined && (typeof explicitToken !== "string" || !explicitToken))
    throw Error("Invalid account token");
  const url = /^ws:\/\/127\.0\.0\.1:\d+\/(ws|watch)$/.test(target);
  if (explicitToken && !url)
    throw Error("Token applies only to a shared world URL");
  const envToken = globalThis.sharedToken?.() ?? globalThis.process?.env?.LATENT_TOKEN;
  const token = explicitToken ?? (url && envToken ? envToken : undefined);
  if (token && !target.endsWith("/ws"))
    throw Error("Shared worlds use /ws; unset LATENT_TOKEN for sandbox /watch");
  const sandbox = url && !token;
  const waiting = new Set();
  let disconnected = false;
  let sequence = 0;
  // Opt-in, bounded delivery history. A reconnect or overflow explicitly
  // invalidates the stream so callers can rebuild from the fresh cache.
  let events, reset = false;
  function invalidate() {
    if (events) {
      events.length = 0;
      reset = true;
    }
  }
  function record(event) {
    if (!events) return;
    if (events.length === 256) invalidate();
    events.push(event);
  }
  const notify = event => {
    if (event) record(event);
    sequence++;
    for (const check of waiting) check();
  };
  const onChange = (fresh, changes) => {
    if (!events) return;
    if (!fresh) return invalidate();
    for (const change of changes) {
      if (change.ready) invalidate();
      else record(change);
    }
  };
  let game;
  if (sandbox) {
    game = await connect(target, notify, () => { disconnected = true; notify(); });
  } else if (token) {
    game = fleet(target, token, { onChange });
    game.canControl = id => game.fresh && game.pilot(id) !== undefined;
  } else {
    game = local(target, { onChange });
  }
  try {
    if (sandbox) {
      const ids = (await game.request("subscribe")).pilots.map((_, id) => id);
      game.pilotIds = () => ids.slice();
      game.syncStatus = () => ({
        mode: "sandbox",
        state: disconnected ? "closed" : "fresh",
        org_id: null,
        cursor: disconnected ? null : String(sequence)
      });
      game.canControl = id => target.endsWith("/ws") && !!game.pilot(id);
      game.queueMany = batches => game.request("queue_many", {batches});
      game.waitFor = (predicate, timeout) => new Promise((resolve, reject) => {
        const finish = (fn, value) => {
          clearTimeout(timer);
          waiting.delete(check);
          fn(value);
        };
        const check = () => {
          if (disconnected) return finish(reject, Error("Sandbox disconnected"));
          const value = predicate();
          if (value) finish(resolve, value);
        };
        const timer = setTimeout(() => finish(reject, Error("Timed out")), timeout);
        waiting.add(check);
        check();
      });
    } else await game.ready;

    const galaxy = game.galaxy;
    function snapshot(key) {
      const system = galaxy.systems.get(key);
      if (!system) return null;
      const {id, name, x, y, z, star, specialty, core, security, sovereignty, lanes, discovery} = system;
      // Each site appears once. Market books and observations have dedicated reads.
      const pois = system.pois.map(p => ({
        id:p.id, name:p.name, kind:p.kind, place:p.place, fly:p.fly,
        position:p.position, parentId:p.parentId, dockable:p.dockable,
        services:p.services, facilities:p.facilities, capacity:p.capacity,
        specialty:p.specialty, densityPercent:p.densityPercent, deposits:p.deposits,
        stock:p.stock, price:p.price, bid:p.bid, playerOwned:p.playerOwned
      }));
      return {id, name, x, y, z, star, specialty, core, security, sovereignty, lanes, pois, discovery};
    }

    const operations = {
      sync_status: game.syncStatus,
      start_updates() {
        events = [];
        reset = false;
        return game.syncStatus();
      },
      wait_updates(timeout) {
        if (!events) throw Error("Call start_updates first");
        if (timeout < 1 || timeout > 2147483647) throw Error("Invalid timeout");
        return game.waitFor(() => {
          if (!reset && !events.length) return;
          const batch = {status:game.syncStatus(), reset, events};
          events = [];
          reset = false;
          return batch;
        }, timeout);
      },
      wait_change(cursor, timeout) {
        if (!cursor || timeout < 1 || timeout > 2147483647)
          throw Error("Invalid cursor or timeout");
        return game.waitFor(() => {
          const status = game.syncStatus();
          return status.cursor !== cursor && status;
        }, timeout);
      },
      book: game.book,
      account: game.account,
      order: game.order,
      contract: game.contract,
      org_storage: game.orgStorage,
      personal_storage: game.personalStorage,
      depot_owner: game.depotOwner,
      pilot_ids: game.pilotIds,
      can_control: game.canControl,
      pilot: game.pilot,
      inspect_queue: game.inspectQueue.bind(game),
      prepare_batch(pilot, actions) {
        if (!actions.length || actions.length > 256) throw Error("Expected 1–256 actions");
        return prepare(pilot, {actions});
      },
      prepare_edit: (pilot, revision, change) => prepare(pilot, {revision, change}),
      edit_queue: game.editQueue.bind(game),
      async change_queue(pilot, change) {
        const current = game.pilot(pilot);
        if (!current) throw Error("Unknown pilot");
        let revision = current.revision;
        for (let attempt = 0; attempt < 3; attempt++) {
          try {
            return await operations.edit_queue(operations.prepare_edit(pilot, revision, change));
          } catch (error) {
            if (error?.code !== "stale_revision" || !Number.isSafeInteger(error.revision) || attempt === 2)
              throw error;
            revision = error.revision;
          }
        }
      },
      queue_many: batches => game.queueMany(batches, {retryDisconnect:true}),
      steer: (pilot, controls) => operations.submit(pilot, [steeringAction(controls)]),
      asteroids: (system, at_ms) => field(galaxy.drillSeed, system, at_ms),
      async submit(pilot, actions) {
        const batch = operations.prepare_batch(pilot, actions);
        const [outcome] = await operations.queue_many([batch]);
        if (outcome && typeof outcome === "object" && outcome.accepted) return outcome.accepted;
        const reason = typeof outcome === "string"
          ? outcome
          : outcome?.invalid ?? JSON.stringify(outcome);
        throw Error("Order rejected: " + reason);
      },
      async run(pilot, actions, timeout) {
        if (timeout < 1 || timeout > 2147483647) throw Error("Invalid pilot or timeout");
        const deadline = Date.now() + timeout;
        if (!sandbox && !game.fresh) await game.waitFor(() => game.fresh, timeout);
        if (!game.pilot(pilot)) throw Error("Invalid pilot or timeout");
        const accepted = await operations.submit(pilot, actions);
        const remaining = Math.max(1, deadline - Date.now());
        return operations.wait_idle(pilot, accepted.revision, remaining);
      },
      wait_idle(id, revision, timeout) {
        if (!game.pilot(id) || timeout < 1 || timeout > 2147483647)
          throw Error("Invalid pilot or timeout");
        return game.waitFor(() => {
          const p = game.pilot(id);
          return p && p.revision >= revision && (!p.pending || p.paused) && p;
        }, timeout);
      },
      station: game.station,
      exchange: game.exchange,
      facility: game.facility,
      chart: galaxy.chart,
      chart_version: () => galaxy.version,
      system: snapshot,
      system_by_name: snapshot,
      systems: ids => ids.map(snapshot),
      pilots: ids => ids.map(id => game.pilot(id) ?? null),
      within_jumps: galaxy.withinJumps,
      discovery: galaxy.discovery,
      poi: (id, key) => galaxy.systems.get(id)?.pois.find(p => p.id === key),
      has_facility: (id, kind) => galaxy.systems.get(id)?.hasFacility(kind),
      industry: id => {
        const industry = galaxy.systems.get(id)?.industry;
        if (!industry) return null;
        const {slotsPerFacility, manufacturingCost, utilization} = industry;
        return {slotsPerFacility, manufacturingCost, utilization};
      },
      industry_fee: (id, recipe) => galaxy.systems.get(id)?.industry.fee(recipe),
      local_travel(id, origin, destination, ship) {
        const rates = game.travel(ship);
        if (!rates || !Number.isFinite(rates.flight_ms)) throw RangeError("Unknown ship");
        return galaxy.systems.get(id)?.travel({id:origin}, {id:destination}, rates);
      },
      frontier: () => game.frontier(),
      rules: () => game.rules(),
      star: id => game.star(id),
      state: () => game.request("state"),
      queue: (pilot, request_id, actions) => game.queue(pilot, request_id, actions),
      lanes: galaxy.lanes,
      route: galaxy.route,
      intel: galaxy.intel,
      catalog: galaxy.catalog,
      travel: game.travel,
      refuel_quote: id => game.refuelQuote(game.pilot(id)),
      mining_trip: () => structuredClone(trip)
    };
    if (sandbox) {
      for (const name of api.shared_only) operations[name] = () => {
        throw Object.assign(Error(name + " requires a shared world"), {code:"SHARED_ONLY"});
      };
    }
    if (!sandbox) {
      for (const name of api.sandbox_only) operations[name] = () => {
        throw Object.assign(Error(name + " requires a sandbox"), {code:"SANDBOX_ONLY"});
      };
    }
    for (const name of Object.keys(operations)) {
      if (!Object.hasOwn(api.methods, name)) throw Error("Undeclared SDK method " + name);
    }
    for (const name of Object.keys(api.methods)) {
      if (typeof operations[name] !== "function") throw Error("Missing method " + name);
    }
    const session = {
      close: game.close,
      async call(method, args = []) {
        if (typeof method !== "string" || !Object.hasOwn(api.methods, method)) throw Error("Unknown SDK method");
        const params = api.methods[method];
        if (!Array.isArray(args) || args.length !== params.length ||
            params.some((param,i) => {
              const type = param.split(":")[1], value = args[i];
              if (type === "ids") return !Array.isArray(value) ||
                value.some(id => !Number.isSafeInteger(id) || id < 0);
              if (type === "number") return !Number.isSafeInteger(value) || value < 0;
              if (type === "change")
                return typeof value !== "string" && (!value || typeof value !== "object" || Array.isArray(value));
              if (type === "actions" || type === "batches") return !Array.isArray(value);
              if (type === "edit" || type === "steering") return !value || typeof value !== "object" || Array.isArray(value);
              if (Array.isArray(value)) return type !== "array";
              return value === null || typeof value !== type;
            })) throw Error("Invalid arguments for " + method);
        if (method === "sync_status") return game.syncStatus();
        if (disconnected) throw Error("Sandbox disconnected");
        // All waits already honor freshness and their caller's time budget.
        if (!sandbox && !game.fresh && api.results[method].access !== "wait")
          await game.waitFor(() => game.fresh);
        return (await operations[method](...args)) ?? null;
      }
    };
    for (const method of Object.keys(api.methods))
      session[method] = (...args) => session.call(method, args);
    return session;
  } catch (error) {
    game.close();
    throw error;
  }
}
