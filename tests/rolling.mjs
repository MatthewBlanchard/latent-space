// Independent queue refills with a single SDK request in flight per Org.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { fleet } from "../examples/fleet.mjs";
import { prepare, routes, verify } from "./soak-plans.mjs";
import { finishCheckpoint } from "./soak-checkpoint.mjs";
import { sample, server } from "./world.mjs";

const pilots = Number(process.argv[2] ?? 500);
const orgs = pilots / 100;
const cycles = Number(process.env.CYCLES ?? 2);
const seed = Number(process.env.SEED ?? 17);
const spread = Number(process.env.SPREAD_MS ?? 10000);
const batchMs = Number(process.env.BATCH_MS ?? 0);
const rate = Number(process.env.AGENTIC_BENCH_RATE ?? 1);
assert.ok([500, 5000, 10000].includes(pilots));
for (const [value, min, max] of [
  [cycles, 1, 5], [seed, 0, 0xffffffff], [spread, 0, 60000],
  [batchMs, 0, 1000], [rate, 1, 50],
]) assert.ok(Number.isSafeInteger(value) && min <= value && value <= max);
let rng = seed;
function offset() {
  rng = (Math.imul(rng, 1664525) + 1013904223) >>> 0;
  return Math.floor((rng / 2 ** 32) * spread);
}
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const env = { AGENTIC_FIXTURE: JSON.stringify(keys), AGENTIC_BENCH_RATE: String(rate) };
const dir = mkdtempSync("target/rolling-");
const path = dir + "/world.sqlite";
const clock = () => performance.now();
const done = Promise.withResolvers();
const timers = new Set();
const spent = new Float64Array(pilots);
const sent = new Uint32Array(pilots), completed = new Uint32Array(pilots);
const waiting = Array.from({ length: orgs }, () => new Map());
const busy = new Set();
const counts = {}, latencies = [], groupSizes = [], decisionMs = [];
let host, clients = [], plans, running = false;
let inbound = 0, outbound = 0, finished = 0, orders = 0, stale = 0, starved = 0;
let active = 0, peakActive = 0;
const pending = new Uint32Array(pilots);
function measure() {
  const stat = sample(host);
  const io = readFileSync("/proc/" + host.pid + "/io", "utf8");
  return {
    ...stat, controller: process.cpuUsage(), inbound, outbound,
    written: Number(io.match(/^write_bytes: (\d+)/m)[1]),
    writeChars: Number(io.match(/^wchar: (\d+)/m)[1]),
    size: statSync(path).size + (statSync(path + "-wal", { throwIfNoEntry: false })?.size ?? 0),
  };
}
function percentiles(values) {
  values.sort((a, b) => a - b);
  return [0.5, 0.95, 0.99, 1].map(p => +values[Math.ceil(values.length * p) - 1].toFixed(2));
}
function later(ms, fn) {
  const timer = setTimeout(() => {
    timers.delete(timer);
    if (running) fn();
  }, ms);
  timers.add(timer);
}
function request(id) {
  const org = Math.floor(id / 100);
  const queue = waiting[org];
  if (queue.has(id)) return;
  queue.set(id, clock());
  if (queue.size === 1 && !busy.has(org)) schedule(org);
}
function schedule(org) {
  const first = waiting[org].values().next().value;
  later(Math.max(0, first + batchMs - clock()), () => flush(org).catch(done.reject));
}
async function flush(org) {
  const queue = waiting[org], client = clients[org];
  assert.ok(!busy.has(org) && queue.size);
  busy.add(org);
  const revisions = [], expectedStarts = [];
  const decisions = [];
  const batches = [];
  for (const [pilot, ready] of queue) {
    const { role, actions } = plans[pilot];
    const state = client.pilot(pilot);
    assert.equal(state.queue_end, sent[pilot]);
    const start = state.queue_end % actions.length;
    // Split at each mining trip, factory order or patrol repair.
    const end = role === "miner" ? [6, 12, actions.length].find(n => n > start)
      : role === "patrol" ? (start === 0 ? 10 : actions.length) : start + 3;
    const request_id = Date.now().toString(16).padStart(12, "0") + ":rolling-" + state.queue_end;
    const part = actions.slice(start, end);
    assert.ok(part.length && sent[pilot] + part.length <= cycles * actions.length);
    expectedStarts.push(state.queue_end);
    sent[pilot] += part.length;
    decisions.push(ready);
    revisions.push(state.revision);
    batches.push({ pilot, actions: part, request_id });
  }
  queue.clear();
  const t = clock();
  const replies = await client.queueMany(batches);
  const now = clock();
  latencies.push(now - t);
  groupSizes.push(batches.length);
  orders += batches.length;
  assert.equal(replies.length, batches.length);
  for (const [j, { accepted }] of replies.entries()) {
    const b = batches[j];
    assert.equal(accepted?.pilot, b.pilot);
    assert.equal(accepted.request_id, b.request_id);
    assert.equal(accepted.first_id, expectedStarts[j]);
    assert.deepEqual(accepted.actions, b.actions);
    assert.ok(Number.isSafeInteger(revisions[j]) && accepted.revision > revisions[j]);
    // Completions can advance revision while queue_end remains unchanged.
    if (accepted.revision !== revisions[j] + 1) stale++;
    decisionMs.push(now - decisions[j]);
  }
  busy.delete(org);
  if (queue.size) schedule(org);
  else checkDone();
}
function checkDone() {
  if (finished === pilots && !busy.size && waiting.every(q => !q.size)) done.resolve();
}
function observe(org, frame) {
  if (!running || !frame.key?.startsWith("pilot/")) return;
  const id = Number(frame.key.slice(6));
  const { state, receipt: r } = frame.value;
  assert.equal(state.org, org);
  assert.equal(Math.floor(id / 100), org);
  active += Number(state.pending > 0) - Number(pending[id] > 0);
  pending[id] = state.pending;
  peakActive = Math.max(peakActive, active);
  if (!r) return;
  assert.equal(r.pilot, id);
  if (r.outcome.Ok !== null) assert.fail(JSON.stringify(r));
  const { actions, role } = plans[id];
  if (r.weapon) {
    assert.equal(role, "patrol");
    assert.ok(r.weapon.damage > 0);
    counts.weapon = (counts.weapon ?? 0) + 1;
    return;
  }
  assert.equal(r.action_id, completed[id]);
  assert.deepEqual(r.action, actions[completed[id] % actions.length]);
  const a = r.action.Frontier ?? r.action;
  const name = typeof a === "string" ? a : Object.keys(a)[0];
  counts[name] = (counts[name] ?? 0) + 1;
  if (r.refuel) spent[id] += r.refuel.credits;
  if (r.continuing) return;
  if (++completed[id] === cycles * actions.length) {
    assert.equal(state.pending, 0);
    finished++;
    checkDone();
    return;
  }
  if (!state.pending) starved++;
  if (state.pending <= 2 && state.queue_end === sent[id] && sent[id] < cycles * actions.length)
    request(id);
}
async function connect() {
  host = server(path, env);
  const url = await host.ready;
  clients = keys.slice(0, orgs).map((key, org) => fleet(url, key, {
    open() {
      const ws = new WebSocket(url);
      const send = ws.send.bind(ws);
      ws.send = bytes => { inbound += bytes.byteLength; send(bytes); };
      return ws;
    },
    onWire(bytes) { outbound += bytes.byteLength; },
    onFrame(frame) {
      try { observe(org, frame); } catch (err) { done.reject(err); }
    },
  }));
  await Promise.all(clients.map(c => c.ready));
}
async function close() {
  for (const c of clients) c.close();
  clients = [];
  await host?.stop();
  host = undefined;
}
try {
  host = server(path, env);
  const scout = fleet(await host.ready, keys[0]);
  try {
    await scout.ready;
    plans = routes(scout.galaxy, orgs);
  } finally { scout.close(); }
  await close();
  prepare(path, plans, cycles);
  await connect();
  const start = measure();
  running = true;
  later(spread + cycles * 180000, () => done.reject(Error("rolling workload timed out")));
  for (let id = 0; id < pilots; id++) later(offset(), () => request(id));
  await done.promise;
  running = false;
  const end = measure();
  assert.equal(active, 0);
  assert.equal(counts.weapon, cycles * plans.filter(p => p.role === "patrol").length);
  await verify(clients, plans, cycles, cycles, spent);
  await close();
  await connect();
  await verify(clients, plans, cycles, cycles, spent);
  const db = new DatabaseSync(path, { readOnly: true });
  const backlog = db.prepare("SELECT count(*) n FROM queue_batches").get().n;
  const receipts = db.prepare("SELECT count(*) n FROM receipts").get().n;
  db.close();
  assert.equal(backlog, 0);
  assert.equal(receipts, orders);
  assert.equal(orders, cycles * plans.reduce((n,p) =>
    n + (p.role === "miner" ? 3 : p.role === "patrol" ? 2 : 4), 0));
  await close();
  const elapsed = end.t - start.t;
  console.log(JSON.stringify({
    pilots, subscribers: orgs, cycles, rate, seed, spread, batchMs, elapsed,
    cpu: end.user + end.sys - start.user - start.sys, peakMiB: end.peakMiB,
    controllerCpu: (end.controller.user + end.controller.system - start.controller.user - start.controller.system) / 1e6,
    written: end.written - start.written, writeChars: end.writeChars - start.writeChars,
    growth: end.size - start.size, inbound: end.inbound - start.inbound,
    outbound: end.outbound - start.outbound, peakActive, orders, stale, starved,
    requests: latencies.length, groupSizes: percentiles(groupSizes),
    receiptMs: percentiles(latencies), decisionToReceiptMs: percentiles(decisionMs),
    counts, perSecond: Object.fromEntries(Object.entries(counts).map(([k,v])=>[k,v/elapsed])),
    backlog, receipts, verifiedAfterRestart: true, finalCheckpoint: finishCheckpoint(path),
  }));
} finally {
  running = false;
  for (const t of timers) clearTimeout(t);
  await close();
  rmSync(dir, { recursive: true, force: true });
}
