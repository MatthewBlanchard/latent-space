import { testKey } from "./intent.mjs";
// Linux, Node 24. Run with the release fleet-bench server.
import { fleet } from "../examples/fleet.mjs";
import { server, sample } from "./world.mjs";
import { randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, readFileSync, statSync, rmSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import assert from "node:assert/strict";

const root = mkdtempSync("target/exchange-");
const path = root + "/world.sqlite";
const keys = Array.from({length:101}, () => randomBytes(24).toString("hex"));
const env = {AGENTIC_FIXTURE: JSON.stringify(keys)};
let host = server(path), peer;
const clients = [], sockets = [], latency = [];
let messages = 0, packed = 0, binary = 0, incremental = 0, bytes = 0, sent = 0, publicFrames = 0, completions = 0;
const spread = process.argv.includes("paced") ? 10 : 0;
const metrics = () => ({
  ...sample(host), bytes,
  writes: Number(readFileSync("/proc/"+host.pid+"/io","utf8").match(/^write_bytes: (\d+)/m)[1]),
  size: statSync(path).size + statSync(path+"-wal").size,
});
async function until(test) {
  const end = performance.now()+60000;
  while (!test()) {
    assert.ok(performance.now()<end, "feed timeout at "+completions);
    await sleep(5);
  }
}
const owner = id => 2*Math.floor(id/200)+id%2;
const action = Frontier => ({Frontier});
function connect(url,i) {
  return fleet(url,keys[i],{
    open(){
      const socket = sockets[i] = new WebSocket(url);
      const send = socket.send.bind(socket);
      socket.send = data => {sent++;send(data);};
      return socket;
    },
    onWire(raw) {
      messages++;
      assert.ok(raw instanceof ArrayBuffer);
      const tag = new Uint8Array(raw)[0];
      if (tag === 2 || tag === 3) packed+=raw.byteLength;
      bytes+=Buffer.byteLength(raw);
    },
    onFrame(frame, record) {
      if(frame.key?.startsWith("book/")){
        assert.ok(record[0] === 0 || record[0] === 1);
        binary += record.byteLength;
        publicFrames++;

        if (frame.value.changes) {
          incremental++;
          assert.ok(frame.value.changes.every(row => row.length === 1 || row.length === 6));
          assert.ok(frame.value.trades.every(row => row.length === 4));
          assert.ok(!("orders" in frame.value) && !("history" in frame.value));
        } else assert.ok(frame.value.orders.every(o => !("owner" in o)));
        assert.ok(!("accounts" in frame.value));
      }
      if(frame.key?.startsWith("account/")) assert.equal(owner(Number(frame.key.split("/").at(-1))),i);
      if(frame.key?.startsWith("pilot/")){
        if (!frame.value.receipt) { assert.equal(frame.value.state.org,i); return; }
        assert.equal(owner(frame.value.receipt.pilot),i);
        assert.deepEqual(frame.value.receipt.outcome,{Ok:null});
        completions++;
      }
    }
  });
}
async function submit(buy) {
  const start=performance.now();
  await Promise.all(clients.map(async(c,org)=>{
    if (Boolean(org%2)!==buy) return;
    const batches=Array.from({length:100},(_,j)=>{
      const pilot=200*Math.floor(org/2)+j*2+org%2;
      const limit={Limit:{item:"ore",buy,units:5,price:1000}};
      const plan=buy?[limit,{Build:"refine"},"WaitForIndustry",{Load:{item:"plate",units:2}}]
                    :[{Unload:{item:"ore",units:5}},limit];
      return {pilot,request_id:testKey("market"),actions:plan.map(action)};
    });
    if(spread) await sleep(Math.max(0,start+spread*Math.floor(org/2)-performance.now()));
    const t=performance.now();
    const replies=await c.queueMany(batches);
    latency.push(performance.now()-t);
    assert.equal(replies.filter(r=>r.accepted).length,100);
  }));
}
try {
  await host.ready;
  await host.stop();
  const db=new DatabaseSync(path);
  const template=db.prepare("SELECT data FROM pilots WHERE id=0").get().data;
  db.exec(`BEGIN;
    UPDATE definitions SET catalog=json_set(catalog,'$.items.ore.field_stock',25000,'$.frontier.recipes.refine.ms',60);
    UPDATE materials SET field=0 WHERE item='ore';
    DELETE FROM pilots;`);
  const seed=db.prepare("INSERT INTO pilots(id,data) VALUES(?,json_set(?, '$.org', cast(? as integer), '$.profile.system', cast(? as integer), '$.credits', cast(? as integer), '$.cargo', json(?)))");
  for(let id=0;id<10000;id++) seed.run(id,template,owner(id),Math.floor(id/100),id%2?5100:0,id%2?"{}":'{"ore":5}');
  db.exec("COMMIT");
  db.close();
  host=server(path,env);
  let url=await host.ready;
  for(let i=0;i<100;i++) clients.push(connect(url,i));
  await Promise.all(clients.map(c=>c.ready));
  await assert.rejects(clients[0].inspectQueue(1),/invalid fleet/);
  const a=metrics();
  messages = binary = packed = 0;
  await submit(false);
  await until(()=>completions===10000 && clients.every(c=>c.exchange(99,"Port")?.orders.length===63));
  const before=sent;
  for(const c of clients) {
    const cached=c.exchange(0,"Port");
    for(let i=0;i<100;i++) assert.equal(c.exchange(0,"Port"),cached);
  }
  assert.equal(sent,before);
  sockets[0].close();
  await submit(true);
  await until(()=>completions===30000 && clients.every(c=>c.fresh && c.exchange(99,"Port")?.history.length===50));
  const b=metrics();
  latency.sort((x,y)=>x-y);
  console.log({spread,wall:b.t-a.t,cpu:b.user+b.sys-a.user-a.sys,peakMiB:b.peakMiB,
    writes:b.writes-a.writes,growth:b.size-a.size,payload:b.bytes-a.bytes,publicFrames,incremental,messages,decodedMarketBytes:binary,compressedMessageBytes:packed,
    admissionMs:[latency[94],latency[98]]});
  assert.ok(incremental > 0);
  assert.ok(binary > 0);

  for(let id=0;id<10000;id++){
    const org=owner(id), system=Math.floor(id/100), c=clients[org], pilot=c.pilot(id);
    assert.equal(pilot.pending,0);
    assert.equal(pilot.paused,false);
    assert.equal(c.exchange(system,"Port").history.length,50);
    assert.equal(c.exchange(system,"Port").orders.length,system===0?6:13);
    const account=c.account(system,"Port",id);
    assert.deepEqual(account.orders,[]);
    assert.equal(account.credits,id%2?0:5000);
    if(id%2) assert.equal(pilot.profile.freight.plate,2);
    assert.equal(clients[org^1].account(system,"Port",id),undefined);
    assert.equal(clients[org^1].pilot(id),undefined);
  }
  // Outside the measured interval, cross a partial maker and cancel the rest.
  async function queue(pilot, request_id, ...plan) {
    const [result] = await clients[owner(pilot)].queueMany([
      {pilot, request_id: testKey(request_id), actions:plan.map(action)}
    ]);
    assert.ok(result.accepted);
  }
  const plate = c => c.exchange(0,"Port").orders.find(o => o.item === "plate");
  // Hold a reconnect handshake across three changes to force a short replay.
  let peerSocket, release, replayed = 0;
  peer = fleet(url, keys[2], {
    open() {
      const retry = !!peerSocket;
      peerSocket = new WebSocket(url);
      const send = peerSocket.send.bind(peerSocket);
      if (retry) peerSocket.send = hello => { release = () => send(hello); };
      return peerSocket;
    },
    onFrame(frame) {
      if (frame.key === "book/0/Port") replayed++;
    }
  });
  await peer.ready;
  peerSocket.close();
  await until(()=>release);
  const count = incremental;
  await queue(1, "offer", {Unload:{item:"plate",units:2}},
    {Limit:{item:"plate",buy:false,units:2,price:800}});
  await until(()=>clients.every(c=>plate(c)?.units===2));
  const original = plate(clients[0]);
  await queue(0, "partial", "Collect", {Limit:{item:"plate",buy:true,units:1,price:1000}});
  await until(()=>clients.every(c=>plate(c)?.units===1));
  assert.equal(original.units,2);
  assert.equal(plate(clients[0]).id,original.id);
  await queue(1, "release", {Cancel:original.id});
  await until(()=>clients.every(c=>!plate(c)) && clients[1].account(0,"Port",1).goods.plate===1);
  assert.equal(incremental-count,300);
  const baseline = clients[0].exchange(0,"Port");
  release();
  await until(()=>peer.fresh);
  assert.equal(replayed,3);
  assert.deepEqual(peer.exchange(0,"Port"),baseline);
  peer.close();
  assert.equal(baseline.history.length,51);
  assert.equal(baseline.history.at(-1).price,800);
  const books = Array.from({length:100}, (_,i)=>clients[0].exchange(i,"Port"));
  clients.forEach(c=>c.close());
  await host.stop();
  host=server(path,env);
  url=await host.ready;
  const restored=connect(url,0);
  clients.push(restored);
  await restored.ready;
  assert.equal(restored.account(0,"Port",0).credits,200);
  assert.equal(restored.account(0,"Port",1),undefined);
  books.forEach((book,i)=>assert.deepEqual(restored.exchange(i,"Port"),book));
  console.log("PASS real fills, private settlements, production, reconnect and restart");
} finally {
  peer?.close();
  clients.forEach(c=>c.close());
  await host.stop();
  rmSync(root,{recursive:true,force:true});
}
