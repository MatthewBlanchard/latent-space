// Node 24 and a fleet-bench server. Compare identical commits on live sockets.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { once, on } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { packetReader } from "../examples/fleet.mjs";
import { encode } from "../examples/wire.mjs";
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
  const run = (first, count) => [["Undock"], first, count, "plans"];
  assert.equal((await request(plain, [run(0, 2)])).error, "invalid fleet batch");
  for (const runs of [[run(99, 2)], [run(0, 0)], [run(0, 100), run(0, 1)]])
    assert.equal((await request(plans, runs)).error, "invalid fleet batch");
  const result = await request(plans, [run(0, 2)]);
  assert.deepEqual(result.results.map(r => r.accepted.pilot), [0, 1]);
  plain.ws.send(encode({ batches: [0, 1].map(pilot =>
    ({ pilot, actions: ["Undock"], request_id: "plans" })) }));
  assert.deepEqual((await plain.read(rows => rows.at(-1)?.results)).rows.at(-1), result);
  console.log("PASS independent, compressed and replayed fleet records agree");
} finally {
  for (const ws of sockets) ws.close();
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
