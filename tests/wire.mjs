// Node 24. Run with a release server built with --features fleet-bench.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { encode, decode } from "../examples/wire.mjs";
import { inspectPacket, packetReader } from "../examples/fleet.mjs";
import { unpack } from "../examples/block.mjs";
import { fields } from "../examples/fields.mjs";
import { server } from "./world.mjs";

const values = [
  "", "0123456789abcdef", "0123456789abcdefg", "abc🚀", "abcé",
  null, false, true, 0, 246, 247, 16383, 16384, 65536, 2097151, 2097152, 2**49, Number.MAX_SAFE_INTEGER,
  1n<<53n, (1n<<64n)-1n, -(1n<<63n), -1, 1.25, "é", "🚀", "\ufeff",
  { pilot: 7, ["__proto__"]: 8, "dynamic/1": [], empty: {} },
  // Same lengths and endpoint bytes, including a multibyte interior.
  { issued: 1, ixxued: 2, iéued: 3, part_remainder: 4, sales: 5, saves: 6 },
  Object.fromEntries(fields.map((k, i) => [k, i])),
];
const plan = ["Undock", { Fly:"Field" }, "Gather"];
const frame = { batches: [0,1].map(pilot => ({ pilot, actions: plan })) };
assert.deepEqual(decode(encode(frame)),frame);
plan[0] = "Dock";
assert.deepEqual(decode(encode(frame)),frame);
const wire = encode(values);
assert.deepEqual(decode(wire), values);
const python = execFileSync("python3", ["-B", "-c", `
import sys
sys.path.insert(0, "examples")
from wire import encode, decode
from fields import FIELDS
items = decode(sys.stdin.buffer.read())
assert list(items[-1]) == FIELDS
sys.stdout.buffer.write(encode(items))
`], { input: wire });
assert.deepEqual(python, Buffer.from(wire));
for (let n = 0; n < wire.length; n++) assert.throws(() => decode(wire.subarray(0, n)));
for (const bad of [
  [5,7,1,0,5,115,255,108,101,115,0], // malformed literal resembling "sales"
  [5,7,2,0,5,115,97,108,101,115,0,0,5,115,97,108,101,115,0],
  [5,6,2,65,255], [5,6,2,65],
  [5,7,2,1,0,1,0], [5,6,1,255], [5,0,0], [5,3,128,0],
  [5,3,255,0], [5,3,255,255,0], [5,3,128,128],
  [5,3,...Array(9).fill(255),2], [5,7,1,255,127,0],
  [5,...Array(65).fill([8,1]).flat(),0],
]) assert.throws(() => decode(Uint8Array.from(bad)));
assert.throws(() => encode(Number.MAX_SAFE_INTEGER+1));
assert.throws(() => encode(1n<<64n));
assert.throws(() => encode(-(1n<<63n)-1n));
const batch = Uint8Array.from([6, 2, 5, 9, 2, 5, 10]);
assert.deepEqual(inspectPacket(batch).map(([v]) => v), [0,1]);
assert.throws(() => inspectPacket(batch.slice(0,-1)));
// Grouped full snapshots preserve sparse pilot IDs, station ownership and
// every field of a private account. Deltas still use the regular key.
{
  const account = { credits: 42, goods: { plate: 3 }, orders: [1], line: { busy: true } };
  const snapshot = rows => encode({feed:"org", version:7, snapshot:{
    account_groups: {"9/Port":rows, "0/Port":[1, account]}, "pilot/0":{id:0},
  }});
  const read = packetReader();
  assert.deepEqual(read(snapshot([0,account,301,account,1,account]))[0][0].snapshot, {
    "account/9/Port/0":account, "account/9/Port/301":account, "account/9/Port/302":account,
    "account/0/Port/1":account, "pilot/0":{id:0},
  });
  for (const rows of [[0],[-1,account],[1,account,0,account],[Number.MAX_SAFE_INTEGER,account,1,account]])
    assert.throws(() => read(snapshot(rows)), /Invalid account/);
}
// Copy a complete record from a dictionary with one LZ4 match.
for (const [feed, key, tag, slot] of [
  ["public", "industry/7", 10, [1, 1]],
  ["org", "intel/7", 11, [1]],
]) {
  const frame = { feed, key, version: 257, value: { at: 42 } };
  const full = encode(frame), n = full.length;
  const patch = Uint8Array.from([tag, n, 0, 0, 0, 15, n, 0, n - 19, ...slot]);
  const read = packetReader();
  read(full);
  assert.deepEqual(read(patch)[0][0], frame);
  assert.throws(() => packetReader()(patch), /Missing fleet basis/);
  const runs = (...bytes) => Uint8Array.of(tag + 2, ...bytes, ...slot);
  assert.deepEqual(read(runs(n - 1, 0, full[n - 1] + 1))[0][0],
    { ...frame, value: { at: 43 } });
  for (const bad of [runs(n, 0, 1), runs(1, 0), runs(1, 0, 1, 1, 0, 2)])
    assert.throws(() => read(bad), /Invalid fleet byte range/);
  read(encode({ feed, version: 258, snapshot: {} }));
  assert.throws(() => read(patch), /Missing fleet basis/);
}
// A match can begin in the dictionary and overlap the output.
assert.deepEqual([...unpack(Uint8Array.of(11, 6,0,0,0, 2,2,0), Uint8Array.of(1,2))],
  [1,2,1,2,1,2]);
assert.throws(() => unpack(Uint8Array.of(11, 6,0,0,0, 2,3,0), Uint8Array.of(1,2)));
const root = mkdtempSync("target/binary-");
const host = server(root+"/world.sqlite");
let ws;
try {
  ws = new WebSocket(await host.ready);
  ws.binaryType = "arraybuffer";
  await once(ws, "open");
  async function call(bytes) {
    const message = once(ws,"message");
    ws.send(bytes);
    const [{data}] = await message;
    assert.ok(data instanceof ArrayBuffer);
    return decode(data);
  }
  const legacy = '{"id":"a","op":"queue","batch":{"pilot":0,"request_id":"one","actions":["Undock"]}}';
  assert.equal((await call(legacy)).code, "binary_required");
  assert.equal((await call(new TextEncoder().encode(legacy))).code, "invalid_packet");
  assert.equal((await call(encode({id:"a",op:"subscribe"}))).data.cursor, 0);
  assert.equal((await call(wire.slice(0,-1))).code, "invalid_packet");
  const state = await call(encode({id:"b",op:"state"}));
  assert.equal(state.data.pilots[0].pending,0);
  assert.equal(state.data.cursor,0);
} finally {
  ws?.close();
  await host.stop();
  rmSync(root,{recursive:true,force:true});
}
console.log("PASS binary vectors, Python interoperability, malformed packets and JSON rejection");

// Plan references are local to one reply, even across a rejected order.
{
  const accepted = actions => ({ accepted: { actions } });
  const [[{ results }]] = inspectPacket(encode({ results: [
    accepted([{ Fly: 7 }]), "conflict", accepted(null), accepted(null),
    accepted(["Dock"]), accepted(null),
  ] }));
  results[0].accepted.actions[0].Fly = 2;
  results[2].accepted.actions[0].Fly = 3;
  assert.deepEqual(results[3].accepted.actions, [{ Fly: 7 }]);
  assert.deepEqual(results[5].accepted.actions, ["Dock"]);
  results[5].accepted.actions = [];
  assert.deepEqual(results[5].accepted.actions, []);
  assert.throws(() => inspectPacket(encode({ results: [accepted(null)] })), /Missing accepted plan/);
}
{
  const first = { pilot: 98, cursor: 250, request_id: "run", at_ms: 10, first_id: 8,
    revision: 4, type: "accepted", actions: [{ Fly: 1 }] };
  const [[{ results }]] = inspectPacket(encode({ results: [{ accepted: first }, null, null] }));
  assert.deepEqual(results[2].accepted, { ...first, pilot: 100, cursor: 252 });
  results[2].accepted.actions[0].Fly = 2;
  assert.deepEqual(results[1].accepted.actions, first.actions);
  assert.throws(() => inspectPacket(encode({ results: [null] })), /Missing prior acceptance/);
}
