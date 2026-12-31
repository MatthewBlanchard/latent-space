import { encode, decode } from "../examples/wire.mjs";
import { unpack } from "../examples/block.mjs";
// Tiny protocol vectors independent of the Rust encoder.
import assert from "node:assert/strict";
import { markets } from "../examples/market.mjs";
import { fleet } from "../examples/fleet.mjs";
import { setTimeout as sleep } from "node:timers/promises";

const key = "book/7/Port";
const header = [key.length, ...new TextEncoder().encode(key)];
const add = [1, 128, 1, ...header, 1, 7, 129, 1, 0, 2, 0xc3, 0xa9, 42, 3, 0];
const fill = [0, 129, 1, ...header, 1, 0, 129, 1, 2,
  7, 0, 2, 0xc3, 0xa9, 42, 1, 8, 1, 42, 2];
const [first, second] = Array.from(markets(Uint8Array.from([...add, ...fill])));
assert.equal(first[0].version, 128);
assert.equal(first[0].key, key);
assert.deepEqual(first[0].value.orders, [
  { id:129, item:"é", price:42, units:3, buy:true, npc:true }
]);
assert.deepEqual(second[0].value, {
  changes:[[129]], trades:[[7,"é",42,1],[8,"é",42,2]]
});
for (let i = 1; i < fill.length; i++)
  assert.throws(() => Array.from(markets(Uint8Array.from(fill.slice(0,i)))));

let socket, hello;
const client = fleet("", "test", {
  open() {
    socket = {
      send(raw) { hello = decode(raw); },
      close() { socket.onclose(); },
    };
    queueMicrotask(() => socket.onopen());
    return socket;
  }
});
await sleep(0);
assert.equal(hello.token, "test");
const deliver = frame => socket.onmessage({data: encode(frame).buffer});
deliver({feed:"public", version:127, snapshot:{}});
deliver({ready:true, orgId:0, generation:"one"});
await client.ready;
socket.onmessage({data:Uint8Array.from([...add,...fill.slice(0,-1)]).buffer});
assert.equal(client.fresh,false);
assert.equal(client.exchange(7,"Port"),undefined);
await sleep(150);
assert.equal(hello.token,"test");
assert.equal(hello.public,undefined);
deliver({feed:"public", version:128, snapshot:{[key]:first[0].value}});
deliver({ready:true, orgId:0, generation:"one"});
deliver(second[0]); deliver(second[0]);
assert.equal(client.exchange(7,"Port").orders.length,0);
assert.equal(client.exchange(7,"Port").history.length,2);
client.close();
console.log("PASS market codec, truncation, atomic recovery and replay deduplication");

// The repeated run overlaps its own source. A plain slice copy loses bytes.
const block = (...bytes) => Uint8Array.from(bytes).buffer;
assert.equal(new TextDecoder().decode(unpack(block(2,10,0,0,0,0x11,65,1,0,0x40,66,67,68,69))), "AAAAAABCDE");
assert.throws(()=>unpack(block(2,10,0,0,0,0x11,65,0,0)));
assert.throws(()=>unpack(block(3,0,0,32,0)));
assert.throws(()=>unpack(block(2,6,0,0,0,0x50,65)));
assert.throws(()=>unpack(block(2,6,0,0,0,0xf0,255)));
assert.ok(!("lz4_v1" in hello));
console.log("PASS overlapping LZ4 copies, invalid offsets, truncation and size limits");
