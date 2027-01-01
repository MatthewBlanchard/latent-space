import {arrivalBody} from "./galaxy.mjs";
import { decode, encode } from "./wire.mjs";
export { credits, formatCredits, parseJson, stringifyJson } from "./money.mjs";
import { atlas } from "./galaxy.mjs";
// Browser or Node 22+. Transport IDs match replies. Batch request IDs survive retries.
export async function connect(url, onEvent, onDisconnect = () => {}) {
  const socket = new WebSocket(url);
  const pending = new Map();
  let counter = 0;
  let travel, refueling, stations, definitions, frontier, rules;
  const pilots = new Map();
  const map = atlas({
    depot:s=>frontier?.depots?.[s],
    book:(s,p)=>frontier?.exchanges?.[s+"/"+p],
    station:p=>stations?.[p],
    industry:(s,p)=>{
      const x = frontier?.exchanges?.[s+"/"+p];
      if (!x) return;
      const rentals = {};
      for (const [id, line] of Object.entries(x.lines ?? {})) {
        if (line.rent == null) continue;
        const { kind, rent, level, ready, wear } = line;
        rentals[id] = { facility: kind, rent, level, ready, wear };
      }
      return { district:x.district, rentals };
    },
    supplies:(s,p)=>frontier?.exchanges?.[s+"/"+p]?.supplies,
    slots:(s,p)=>frontier?.exchanges?.[s+"/"+p]?.slots,
    connected:()=>socket.readyState===WebSocket.OPEN
  });
  socket.binaryType="arraybuffer";
  const loaded=Promise.withResolvers();
  socket.onmessage = ({ data }) => {
    if (new Uint8Array(data)[0] === 4) {
      try { map.install(data); loaded.resolve(); }
      catch(error){loaded.reject(error); socket.close();}
      return;
    }
    let message;
    try { message = decode(data); }
    catch (error) { loaded.reject(error); socket.close(); return; }
    if (message.cached) { loaded.resolve(); return; }
    const d = message.data;
    if (d?.frontier) frontier = d.frontier;
    if (d?.frontier_patch && frontier) {
      const { exchanges, jobs, reserves, depot, ...fields } = d.frontier_patch;
      if (depot) frontier.depots[depot[0]] = depot[1];
      if (reserves) Object.assign(frontier.reserves, reserves);
      if (d.job === "Renew" || (d.job?.Review && reserves)) map.replenish(reserves, d.field);
      Object.assign(frontier, fields);
      for (const [key, update] of Object.entries(exchanges ?? {})) {
        const book = frontier.exchanges[key] ??= {accounts:{}};
        const { accounts, updates, executions, ...bookFields } = update;
        Object.assign(book, bookFields);
        Object.assign(book.accounts, accounts);
        for (const [id, next] of updates ?? []) {
          const i = book.orders.findIndex(order => order.id === id);
          if (next === null) {
            if (i < 0) throw Error("Missing order in market stream");
            book.orders[i] = book.orders.at(-1);
            book.orders.pop();
          } else if (i < 0) book.orders.push(next);
          else book.orders[i] = next;
        }
        if (executions) book.history = book.history.concat(executions).slice(-128);
      }
      for (const [at, job] of jobs ?? []) {
        if (job === null) {
          frontier.jobs[at].shift();
          if (!frontier.jobs[at].length) delete frontier.jobs[at];
        } else (frontier.jobs[at] ??= []).push(job);
      }
    }
    if (d?.rules) rules = d.rules;
    if (d?.pilots) {
      pilots.clear();
      d.pilots.forEach((p, id) => pilots.set(id, p));
    }
    if (d?.pilot_state) pilots.set(d.receipt?.pilot ?? d.pilot, d.pilot_state);
    if (d?.inventory?.key.startsWith("pilot/"))
      pilots.set(Number(d.inventory.key.slice(6)), d.inventory.value.state);
    map.clock(d?.receipt?.at_ms ?? d?.at_ms);
    if (d?.discoveries) for(const [id,value] of Object.entries(d.discoveries)) map.observe("discovery/"+id,value);
    if(d?.pilots || d?.pilot_state || d?.observations){
      const active=new Map();
      for (const [id,p] of pilots) if(!p.docked) {
        const system=p.profile?.system??0;
        if(!active.has(system)) active.set(system,[]);
        active.get(system).push([id,p.place,p.ship]);
      }
      map.leaveExcept(active);
      for(const v of d.observations ?? [d.observation]){
        if(!v || !active.has(v.system)) continue;
        const contacts=active.get(v.system);
        const tracks={};
        for(const [id] of contacts.slice(0,32)){
          const p=pilots.get(id).profile;
          if(p?.flight || p?.damage) tracks[id]=[p.flight?.body ?? arrivalBody(id),p.damage];
        }
        map.observe("intel/"+v.system,{...v,tracks,contacts:contacts.slice(0,32),count:contacts.length});
      }
    }
    if (message.data?.facility_definitions) definitions = message.data.facility_definitions;
    if (message.data?.stations) stations = message.data.stations;
    if (message.data?.station_changes && stations) {
      stations = mergeStations(stations, message.data.station_changes);
      message.data.stations = stations;
    }
    if (message.type === "event") return onEvent(message.data);
    const entry = pending.get(message.id);
    if (!entry) return;
    pending.delete(message.id);
    if (message.type === "error") {
      entry.reject(
        Object.assign(new Error(message.message), { code: message.code }),
      );
    } else {
      if (message.data?.refueling) refueling = message.data.refueling;
      if (message.data?.travel) travel = message.data.travel;
      entry.resolve(message.data);
    }
  };
  socket.onclose = () => {
    loaded.reject(new Error("socket closed"));
    for (const entry of pending.values())
      entry.reject(new Error("socket closed"));
    pending.clear();
    onDisconnect();
  };
  await new Promise((resolve, reject) => {
    socket.onopen = resolve;
    socket.onerror = () => reject(new Error("WebSocket connection failed"));
  });
  socket.send(encode({chart:map.galaxy.version??""}));
  await loaded.promise;
  return {
    galaxy:map.galaxy,
    pilot: (id) => pilots.get(id),
    rules: () => rules,
    frontier: () => frontier,
    exchange: (system, place) => frontier?.exchanges?.[system + "/" + place],
    star(system) { return this.request("star", { system }); },
    queue(pilot, request_id, actions) {
      return this.request("queue", { batch: {pilot, request_id, actions} });
    },
    refuelQuote: (pilot) => refuelQuote(refueling, pilot, map.galaxy, frontier?.depots?.[pilot?.profile?.system ?? 0]?.owner, pilots),
    station: (id) => stations?.[id],
    facility: (id) => facilityView(id, definitions, stations),
    travel: (ship) => travel?.[ship],
    async request(op, fields = {}) {
      const response = new Promise((resolve, reject) => {
        if (socket.readyState !== WebSocket.OPEN)
          return reject(new Error("socket closed"));
        const id = String(++counter);
        socket.send(encode({ ...fields, id, op }));
        pending.set(id, { resolve, reject });
      });
      if (!["queue", "queue_many", "edit_queue"].includes(op)) return response;
      const result = await response.catch(async error => {
        if (error.code === "receipt_expired") {
          try { await this.request("state"); }
          catch (cause) { error.cause = cause; }
        }
        throw error;
      });
      if (expiredReceipt(result)) {
        // A disconnect during refresh must not hide already accepted siblings.
        try { await this.request("state"); }
        catch { socket.close(); }
      }
      return result;
    },
    inspectQueue(pilot) {
      return this.request("inspect_queue", { pilot }).then(checkQueue);
    },
    editQueue(edit) {
      return this.request("edit_queue", { edit }).then(checkQueue);
    },
    close: () => socket.close(),
  };
}

export const trip = [
  "Undock",
  { Fly: "Field" },
  "Gather",
  { Fly: "Port" },
  "Dock",
  "Sell",
];

export function refuelQuote(rates, pilot, galaxy, owner, pilots) {
  const capacity = pilot?.fuel_capacity ?? rates?.tanks[pilot?.ship];
  if (capacity === undefined) return undefined;
  const units = capacity - pilot.fuel;
  const depot = galaxy?.systems.get(pilot.profile?.system ?? 0)?.fuelDepot;
  const member = owner != null && (!pilots || pilots.get(owner)?.org === pilot.org);
  const price = member ? 0 : galaxy?.systems.size ? depot?.price : rates.price;
  return { units, credits: price == null ? null : units * price };
}

export function checkQueue(result) {
  if (result.error)
    throw Object.assign(new Error(result.error), {
      code: result.error,
      revision: result.revision,
    });
  return result;
}

// Catalog keys stay fixed for the life of a world. Preserve null deadlines.
export function mergeStations(previous, change) {
  if (change === null || typeof change !== "object") return change;
  const next = { ...previous };
  for (const [key, value] of Object.entries(change))
    Object.defineProperty(next, key, {
      value: mergeStations(previous?.[key], value),
      enumerable: true, configurable: true, writable: true,
    });
  return next;
}

export function facilityView(id, definitions, stations) {
  if (!definitions || !Object.hasOwn(definitions, id)) return undefined;
  const recipe = definitions[id];
  return { ...recipe, ...stations?.[recipe.station]?.facilities?.[id] };
}

// Keep this ID with the intent. Never generate a fresh one on a retry.
const randomId = globalThis.newRequestId ?? (() =>
  crypto.randomUUID().replaceAll("-", ""));
// The prefix keeps new receipts together in SQLite. Ordering and uniqueness
// never depend on the clock. Preserve the entire random ID on every intent.
export function requestId() {
  return Math.max(0, Date.now()).toString(16).padStart(12, "0") + randomId();
}

export function expiredReceipt(result) {
  return result?.error === "receipt_expired" ||
    (Array.isArray(result) && result.some(r => r?.invalid === "receipt_expired"));
}
