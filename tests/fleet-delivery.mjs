import { testKey } from "./intent.mjs";
// Node 24 and a fleet-bench server. Compare identical commits on live sockets.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { once, on } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { fleet, packetReader } from "../examples/fleet.mjs";
import { decode, encode } from "../examples/wire.mjs";
import { server } from "./world.mjs";

const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const root = mkdtempSync("target/delivery-");
const host = server(root + "/world.sqlite", { AGENTIC_FIXTURE: JSON.stringify(keys) });
const sockets = [];
const signal = AbortSignal.timeout(15000);

async function connect(hello) {
  const ws = new WebSocket(await host.ready);
  sockets.push(ws);
  ws.binaryType = "arraybuffer";
  await once(ws, "open", { signal });
  const messages = on(ws, "message", { signal });
  const inspect = packetReader();
  ws.send(encode(hello));
  const rows = [];
  let bytes = 0;
  async function read(until) {
    while (!until(rows)) {
      const [event] = (await messages.next()).value;
      bytes += event.data.byteLength;
      for (const [frame] of inspect(event.data)) rows.push(frame);
    }
    return { rows: rows.splice(0), bytes };
  }
  return { ws, read };
}

try {
  const control = await connect({ token: keys[100] });
  await control.read(rows => rows.length);
  const hello = { token: keys[0], relative_v2: true };
  const plain = await connect({ token: keys[0] });
  const packed = await connect(hello);
  const ready = rows => rows.at(-1)?.ready;
  const start = await packed.read(ready);
  assert.deepEqual(start.rows, (await plain.read(ready)).rows);
  const cursor = { generation: start.rows.at(-1).generation };
  for (const row of start.rows) if (row.feed) cursor[row.feed] = row.version;

  const rows = Array.from({ length: 100 }, (_, i) => [i, "merchant"]);
  for (let at = 1; at <= 12; at++) {
    const value = { at, rows, remaining: 200 - at };
    control.ws.send(encode({ key: "industry/7/Port", value }));
    control.ws.send(encode({ key: "intel/7", org: 0, value }));
  }
  const complete = rows => rows.length >= 24;
  const a = await plain.read(complete), b = await packed.read(complete);
  // Public and private feeds can wake in either order.
  const replay = await connect({ ...hello, ...cursor });
  const c = await replay.read(ready);
  for (const feed of ["public", "org"]) {
    const records = result => result.rows.filter(r => r.feed === feed);
    assert.equal(records(a).length, 12);
    assert.deepEqual(records(b), records(a));
    assert.deepEqual(records(c), records(a));
  }
  assert.ok(b.bytes < a.bytes);
  const plans = await connect({ ...hello, plans_v1: true });
  assert.equal((await plans.read(ready)).rows.at(-1).plans_v1, true);
  const request = async (client, runs) => {
    client.ws.send(encode({ runs }));
    return (await client.read(rows => rows.at(-1)?.error || rows.at(-1)?.results)).rows.at(-1);
  };
  const run = (first, count) => [["Undock"], first, count, testKey("plans")];
  assert.equal((await request(plain, [run(0, 2)])).error, "invalid fleet batch");
  for (const runs of [[run(99, 2)], [run(0, 0)], [run(0, 100), run(0, 1)]])
    assert.equal((await request(plans, runs)).error, "invalid fleet batch");
  const result = await request(plans, [run(0, 2)]);
  assert.deepEqual(result.results.map(r => r.accepted.pilot), [0, 1]);
  plain.ws.send(encode({ batches: [0, 1].map(pilot =>
    ({ pilot, actions: ["Undock"], request_id: testKey("plans") })) }));
  assert.deepEqual((await plain.read(rows => rows.at(-1)?.results)).rows.at(-1), result);
  const distinct = await connect({ ...hello, plans_v1: true, plans_v2: true });
  assert.equal((await distinct.read(ready)).rows.at(-1).plans_v2, true);
  const many = ids => [[["Undock"], 0, 2, ids]];
  const ids = ["a", "b"].map(testKey);
  assert.equal((await request(plans, many(ids))).error, "invalid fleet batch");
  for (const bad of [[], ids.slice(0, 1), [...ids, "c"], ["a", null]])
    assert.equal((await request(distinct, many(bad))).error, "invalid fleet batch");
  const each = await request(distinct, many(ids));
  assert.deepEqual(each.results.map(r => r.accepted.request_id), ids);
  assert.deepEqual(each.results.map(r => r.accepted.pilot), [0, 1]);
  plain.ws.send(encode({ batches: ids.map((request_id, i) =>
    ({ pilot: i, actions: ["Undock"], request_id })) }));
  assert.deepEqual((await plain.read(rows => rows.at(-1)?.results)).rows.at(-1), each);
  console.log("PASS independent, compressed and replayed fleet records agree");
} finally {
  for (const ws of sockets) ws.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}

// Capture the client request and check expansion independently of the server.
for (const version of [1, 2]) {
  let socket, sent;
  const client = fleet("", "test", {
    open() {
      socket = { send(raw) { sent = decode(raw); }, close() {} };
      queueMicrotask(() => socket.onopen());
      return socket;
    }
  });
  await Promise.resolve();
  assert.equal(sent.plans_v2, true);
  const deliver = frame => socket.onmessage({ data: encode(frame).buffer });
  deliver({ ready: true, orgId: 0, plans_v1: true, plans_v2: version === 2 });
  await client.ready;
  const actions = ["Undock"];
  const ids = ["same", "same", "new", "other"];
  const reply = client.queueMany(ids.map((request_id, pilot) => ({ pilot, request_id, actions })));
  if (version === 1) {
    assert.deepEqual(sent.runs, [[actions, 0, 2, "same"], [actions, 2, 1, "new"], [actions, 3, 1, "other"]]);
    deliver({ results: ids.map(() => "conflict") });
    assert.deepEqual(await reply, ids.map(() => "conflict"));
  } else {
    assert.deepEqual(sent.runs, [[actions, 0, 4, ids]]);
    const first = { pilot: 0, request_id: "same", actions, cursor: 8, at_ms: 1, first_id: 0, revision: 1, type: "accepted" };
    deliver({ results: [{ accepted: first }, null, { accepted: "new" }, { accepted: "other" }] });
    const results = await reply;
    results[0].accepted.actions.push("Dock");
    for (let i = 1; i < ids.length; i++)
      assert.deepEqual(results[i].accepted, { ...first, cursor: 8 + i, pilot: i, request_id: ids[i] });
  }
  const mixed = client.queueMany(ids.slice(0, 2).map((request_id, pilot) => ({ pilot, request_id, actions })));
  const original = [{invalid:"receipt_expired"}, {invalid:"unknown pilot"}];
  deliver({results:original});
  await Promise.resolve();
  client.close();
  assert.deepEqual(await mixed, original);
  assert.equal(client.syncStatus().state, "closed");
}
