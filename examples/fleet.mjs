import { atlas } from "./galaxy.mjs";
import { unpack } from "./block.mjs";
import { markets } from "./market.mjs";
import { decode, encode, reader } from "./wire.mjs";
import { expiredReceipt, refuelQuote, checkQueue, mergeStations, facilityView } from "./client.mjs";
// Preserve the old view for consumers holding a reference across frames.
// Matching removes by swapping with the last order, just like the server.
function mergeBook(book, { changes, trades }) {
  if (!book) return;
  const orders = book.orders.slice();
  // Most deltas only touch one order. A linear lookup avoids allocating an
  // index and a pair for every unchanged order. Index larger change sets once.
  const index = changes.length > 4 ? new Map() : null;
  if (index) {
    for (let i = 0; i < orders.length; i++) index.set(orders[i].id, i);
  }
  for (const row of changes) {
    const [id, item, buy, price, units, npc] = row;
    let i;
    if (index) i = index.get(id);
    else {
      for (let j = 0; j < orders.length; j++) {
        if (orders[j].id === id) { i = j; break; }
      }
    }
    if (row.length === 1) {
      if (i === undefined) return;
      const tail = orders.pop();
      index?.delete(id);
      if (i < orders.length) {
        orders[i] = tail;
        index?.set(tail.id, i);
      }
    } else {
      const order = { id, item, buy, price, units, npc };
      if (i === undefined) {
        index?.set(id, orders.length);
        orders.push(order);
      } else orders[i] = order;
    }
  }
  const fills = trades.map(([at, item, price, units]) => ({ at, item, price, units }));
  return { orders, history: book.history.concat(fills).slice(-128) };
}

// Shared worlds and the fleet benchmark. Reads always use the local cache.
export function fleet(
  url,
  token,
  { open = () => new WebSocket(url), onFrame = () => {}, onWire = () => {}, onChange } = {},
) {
  const cache = { public: new Map(), org: new Map() };
  const positions = {};
  let connections = 0, compact = false, planIds = false;
  let orgId,
    socket,
    pending,
    closed = false,
    fresh = false;
  const map = atlas({
    connected:()=>fresh,
    depot:s=>cache.public.get("fuel/"+s),
    book:(s,p)=>cache.public.get("book/"+s+"/"+p),
    station:p=>cache.public.get("stations")?.[p],
    industry:(s,p)=>cache.public.get("industry/"+s+"/"+p),
    supplies:(s,p)=>cache.public.get("industry/"+s+"/"+p)?.supplies,
    slots:(s,p)=>cache.public.get("industry/"+s+"/"+p)?.slots
  });
  const ready = Promise.withResolvers();
  // Evaluate decisions only after a complete delivery or a fresh reconnect.
  const waiters = new Set();
  function waitFor(predicate, timeoutMs = 60000) {
    return new Promise((resolve, reject) => {
      const finish = (settle, result) => {
        clearTimeout(timer);
        waiters.delete(check);
        settle(result);
      };
      const check = () => {
        if (closed) return finish(reject, new Error("Fleet closed"));
        if (!fresh) return;
        try {
          const value = predicate();
          if (value) finish(resolve, value);
        } catch (error) { finish(reject, error); }
      };
      const timer = setTimeout(() => finish(reject, new Error("Fleet condition timed out")), timeoutMs);
      waiters.add(check);
      check();
    });
  }
  // Report only applied changes after a complete delivery. Replayed or
  // duplicate records must not produce extra activity for observers.
  const changes = onChange ? [] : null;
  function notify() {
    if (onChange && (changes.length || !fresh)) {
      onChange(fresh, changes.splice(0), closed);
    }
    for (const check of waiters) check();
  }
  function start() {
    if (closed) return;
    const inspect = packetReader();
    socket = open(url);
    socket.binaryType = "arraybuffer";
    socket.onopen = () =>
      socket.send(encode({ token, account_groups: true, relative_v2: true, plans_v1: true, plans_v2: true, chart_v1:map.galaxy.version??"", ...positions }));
    socket.onmessage = ({ data }) => {
      onWire(data);
      const bytes = new Uint8Array(data);
      if (bytes[0] === 4) {
        try { map.install(data); }
        catch (error) { closed=true; ready.reject(error); socket.close(); }
        return;
      }
      let records;
      try {
        records = inspect(bytes);
      } catch {
        // Never advance either feed after a partially decoded batch.
        fresh = false;
        delete positions.public;
        delete positions.org;
        socket.close();
        return;
      }
      for (const [frame, raw] of records) {
        if (receive(frame, raw) === false) break;
      }
      notify();
    };
    function receive(frame, data) {
      // Measure every incoming frame, even one suppressed by deduplication.
      onFrame(frame, data);
      const { feed, version, key, value, snapshot } = frame;
      if (feed) {
        if (snapshot) cache[feed] = new Map(Object.entries(snapshot));
        else {
          if (version <= positions[feed]) return;
          if (version !== positions[feed] + 1) {
            fresh = false;
            socket.close();
            return false;
          }
          if (feed === "public" && key === "stations")
            cache.public.set(key, mergeStations(cache.public.get(key), value));
          else if (feed === "public" && key.startsWith("book/") && value?.changes) {
            const book = mergeBook(cache.public.get(key), value);
            if (!book) {
              delete positions.public;
              fresh = false;
              socket.close();
              return false;
            }
            cache.public.set(key, book);
          } else cache[feed].set(key, value);
          if (feed === "org" && key.startsWith("pilot/") && value.inventory) {
            const change = value.inventory;
            cache.org.set(change.key, change.value);
          }
        }
        if (snapshot) {
          if (feed === "org") map.leaveExcept(new Set());
          for (const [k,v] of cache[feed]) {
            if (feed === "org") map.observe(k,v);
            if (k.startsWith("industry/")) map.clock(v.at);
          }
        } else {
          if (feed === "org") map.observe(key,value);
          map.clock(value?.receipt?.at_ms ?? value?.at);
        }
        positions[feed] = version;
        if (changes && feed === "org" && key?.startsWith("pilot/"))
          changes.push({ pilot: Number(key.slice(6)), value });
      } else if (frame.ready) {
        compact = frame.plans_v1 === true;
        planIds = frame.plans_v2 === true;
        orgId = frame.orgId;
        positions.generation = frame.generation;
        connections++;
        fresh = true;
        changes?.push({ ready: true });
        ready.resolve();
      } else if (frame.error === "unauthorized") {
        closed = true;
        orgId = undefined;
        fresh = false;
        map.clear();
        cache.org.clear();
        cache.public.clear();
        ready.reject(new Error(frame.error));
        socket.close();
      } else if (pending) {
        if (frame.error) pending.reject(new Error(frame.error));
        else pending.resolve(frame.results);
        pending = null;
      }
    }
    socket.onclose = () => {
      fresh = false;
      notify();
      pending?.reject(
        Object.assign(new Error("Disconnected, retry with the same request IDs"), {code:"DISCONNECTED"}),
      );
      pending = null;
      if (!closed) setTimeout(start, 100);
    };
  }
  async function queueMany(batches, { retryDisconnect = false } = {}) {
    // Capture the exact request once. A caller may mutate its plan while offline.
    const bytes = compact ? encodeOrders(batches, planIds) : encode({ batches });
    try {
      return await sendBytes(bytes);
    } catch (error) {
      if (!retryDisconnect || error.code !== "DISCONNECTED" || closed) throw error;
      await waitFor(() => fresh);
      return sendBytes(bytes);
    }
  }
  function send(fields) {
    return sendBytes(encode(fields));
  }
  async function sendBytes(bytes) {
    if (!fresh || pending)
      throw new Error("Fleet unavailable or submission pending");
    const request = Promise.withResolvers();
    socket.send(bytes);
    pending = request;
    const result = await request.promise;
    if (expiredReceipt(result)) {
      // Recover authoritative snapshots, preserving per-pilot results in a
      // mixed group. Never give an expired operation a new request ID.
      fresh = false;
      delete positions.org;
      delete positions.public;
      socket.close();
      // Keep the original results if reconnect times out or access is revoked.
      // syncStatus still reports the disconnected or closed session.
      try { await waitFor(() => fresh); } catch { return result; }
    }
    return result;
  }
  start();
  return {
    galaxy:map.galaxy,
    ready: ready.promise,
    waitFor,
    // Only expose the cursor of a complete, authorized view. A fresh
    // reconnect wakes observers even when replay contained no changes.
    syncStatus() {
      return {
        mode: "shared",
        state: closed ? "closed" : fresh ? "fresh" : "reconnecting",
        org_id: fresh ? orgId : null,
        cursor: fresh ? [positions.generation, orgId, positions.public, positions.org, connections].join("/") : null,
      };
    },
    get fresh() {
      return fresh;
    },
    refuelQuote: (pilot) => refuelQuote(cache.public.get("refueling"), pilot, map.galaxy, cache.org.get("fuelOwner/"+(pilot?.profile?.system??0))?.pilot),
    depotOwner: (system) => cache.org.get("fuelOwner/"+system),
    station: (id) => cache.public.get("stations")?.[id],
    facility: (id) => facilityView(id, cache.public.get("facility_definitions"), cache.public.get("stations")),
    travel: (ship) => cache.public.get("travel")?.[ship],
    book: (station) => cache.public.get("book/" + station),
    exchange: (system, place) => cache.public.get(`book/${system}/${place}`),
    account: (system, place, pilot) => cache.org.get(`account/${system}/${place}/${pilot}`),
    order: (id) => cache.org.get("order/" + id),
    contract: (id) =>
      cache.org.get("contract/" + id) ?? cache.public.get("contract/" + id),
    orgStorage: (station) =>
      cache.org.get("storage/" + station + "/org/" + orgId) ?? {},
    personalStorage: (station, pilot) =>
      cache.org.get("storage/" + station + "/personal/" + pilot) ?? {},
    get orgId() { return orgId; },
    pilotIds: () => [...cache.org.keys()]
      .filter(key => key.startsWith("pilot/"))
      .map(key => Number(key.slice(6))),
    pilot: (id) => cache.org.get("pilot/" + id)?.state,
    queueMany,
    inspectQueue: (inspect) => send({ inspect }).then(checkQueue),
    editQueue: (edit) => send({ edit }).then(checkQueue),
    close() {
      closed = true;
      fresh = false;
      notify();
      socket.close();
    },
  };
}

// Decode a complete delivery before exposing any change to the local cache.
// A new decoder for every socket. Feed versions are independent and a
// replay never references data from the previous connection.
export function packetReader() {
  const history = { public: [], org: [] };
  return input => inspectPacket(input, history);
}

function applyRuns(bytes, basis) {
  const output = basis.slice();
  let p = 1, end = 0;
  while (p < bytes.length) {
    const word = bytes[p] | (bytes[p + 1] << 8);
    p += 2;
    const start = word & 8191, count = (word >> 13) + 1;
    if (start < end || start + count > output.length || p + count > bytes.length)
      throw Error("Invalid fleet byte range");
    end = start + count;
    for (let i = start; i < end; i++) output[i] = bytes[p++];
  }
  return output;
}

export function inspectPacket(input, history) {
  const packet = input instanceof Uint8Array ? input : new Uint8Array(input);
  const bytes = packet[0] === 2 ? unpack(packet) : packet;
  const records = [];
  function record(raw) {
    let b, source;
    if (raw[0] >= 10 && raw[0] <= 13) {
      source = raw[0] & 1 ? "org" : "public";
      const end = raw.length - (source === "public" ? 2 : 1);
      const slot = raw[end] | ((raw[end + 1] ?? 0) << 8);
      const basis = history?.[source][slot];
      if (!basis) throw Error("Missing fleet basis");
      const payload = raw.subarray(0, end);
      b = raw[0] >= 12 ? applyRuns(payload, basis) : unpack(payload, basis);
      if (b[0] !== 5) throw Error("Invalid relative record");
    } else b = unpack(raw);
    if (b[0] === 5) {
      const frame = decode(b);
      // Normalize the private login snapshot before callbacks or cache updates.
      // Replayed deltas keep their ordinary account/station/pilot keys.
      const groups = frame.snapshot?.account_groups;
      if (frame.feed === "org" && groups !== undefined) {
        for (const [station, rows] of Object.entries(groups)) {
          if (!Array.isArray(rows) || rows.length % 2) throw Error("Invalid account group");
          let pilot = 0;
          for (let i = 0; i < rows.length; i += 2) {
            const gap = rows[i];
            if (!Number.isSafeInteger(gap) || gap < 0 || (i && !gap) ||
                !Number.isSafeInteger(pilot + gap)) throw Error("Invalid account pilot");
            pilot += gap;
            frame.snapshot[`account/${station}/${pilot}`] = rows[i + 1];
          }
        }
        delete frame.snapshot.account_groups;
      }
      if (Array.isArray(frame.results)) expandReceipts(frame.results);
      if (source && frame.feed !== source) throw Error("Wrong fleet basis");
      if (history && (frame.feed === "public" || frame.feed === "org")) {
        const slots = history[frame.feed];
        const isPublic = frame.feed === "public";
        if (frame.snapshot) slots.length = 0;
        else if (b.length <= 8192 && frame.key.startsWith(isPublic ? "industry/" : "intel/")) {
          // Keep a private copy independent of the batch and observer callbacks.
          slots[frame.version % (isPublic ? 1024 : 256)] = new Uint8Array(b);
        }
      }
      records.push([frame, source ? b : raw]);
    } else if (b[0] < 2) {
      for (const pair of markets(b)) records.push(pair);
    } else throw Error("Unknown gameplay record");
  }
  if (bytes[0] === 6) {
    const r = reader(bytes);
    r.byte();
    while (!r.done()) record(r.take(r.length()));
  } else record(bytes);
  if (!records.length) throw Error("Empty delivery");
  return records;
}

// Share adjacent action arrays only within one captured submission. Preserve
// order, per-pilot request IDs, and normal validation of nonstandard input.
function encodeOrders(batches, planIds) {
  if (Array.isArray(batches) && batches.length > 1 && batches.length <= 100) {
    const runs = [];
    let last;
    for (const batch of batches) {
      const { actions, pilot, request_id } = batch;
      if (!Number.isSafeInteger(pilot) || pilot < 0 || typeof request_id !== "string" ||
          !Array.isArray(actions) || actions.length > 256 ||
          !Object.hasOwn(batch, "pilot") || !Object.hasOwn(batch, "actions") ||
          !Object.hasOwn(batch, "request_id") || Object.keys(batch).length !== 3)
        return encode({ batches });
      if (last && last[0] === actions && last[1] + last[2] === pilot &&
          (planIds || last[3] === request_id)) {
        if (last[3] !== request_id) {
          if (typeof last[3] === "string") last[3] = Array(last[2]).fill(last[3]);
          last[3].push(request_id);
        }
        last[2]++;
      } else {
        last = [actions, pilot, 1, request_id];
        runs.push(last);
      }
    }
    if (runs.length < batches.length) {
      const bytes = encode({ runs });
      if (bytes.length <= 65536) return bytes;
    }
  }
  return encode({ batches });
}

// An omitted plan refers only to the last full acceptance in this reply.
// Capture it before exposing any result, so mutating one pilot's actions
// cannot change another's. Accessing actions never needs a network request.
function expandReceipts(results) {
  let plan, descriptor, previous;
  for (let i = 0; i < results.length; i++) {
    const nextId = results[i]?.accepted;
    if (results[i] === null || typeof nextId === "string") {
      if (!previous || !Number.isSafeInteger(previous.cursor + 1) ||
          !Number.isSafeInteger(previous.pilot + 1)) throw Error("Missing prior acceptance");
      const { revision, first_id, type, cursor, at_ms, request_id, pilot } = previous;
      results[i] = { accepted: {
        revision, first_id, type, cursor: cursor + 1, at_ms, request_id: nextId ?? request_id, pilot: pilot + 1, actions: null,
      } };
    }
    const receipt = results[i]?.accepted;
    if (!receipt) continue;
    previous = receipt;
    if (receipt.actions !== null) {
      plan = receipt.actions;
      descriptor = undefined;
    } else {
      if (!Array.isArray(plan)) throw Error("Missing accepted plan");
      descriptor ??= lazyActions(encode(plan));
      Object.defineProperty(receipt, "actions", descriptor);
    }
  }
}

function lazyActions(bytes) {
  function assign(value) {
    Object.defineProperty(this, "actions", { value, enumerable: true, configurable: true, writable: true });
    return value;
  }
  return {
    enumerable: true, configurable: true,
    get() { return assign.call(this, decode(bytes)); },
    set: assign,
  };
}
