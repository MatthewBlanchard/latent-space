import { testKey } from "./intent.mjs";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { once } from "node:events";
import { fleet, packetReader } from "../examples/fleet.mjs";
import { trip } from "../examples/client.mjs";
import { server, sample } from "./world.mjs";

const root = mkdtempSync("target/shared-");
const path = root + "/world.sqlite";
const bin = process.env.AGENTIC_BIN ?? "target/release/agentic-space";
function run(...args) {
  return spawnSync(bin, args, { encoding:"utf8", env:{...process.env, AGENTIC_DB:path} });
}
function issue(...args) {
  const result = run(...args);
  assert.equal(result.status, 0, result.stderr);
  return JSON.parse(result.stdout);
}
let host, clients = [];
async function stop() {
  for (const client of clients) client.close();
  clients = [];
  await host.stop();
}
async function open(keys) {
  host = server(path);
  const url = await host.ready;
  clients = keys.map(key => fleet(url, key));
  await Promise.all(clients.map(c => c.ready));
  for (const [i,c] of clients.entries()) {
    assert.ok(c.pilot(i));
    assert.equal(c.pilot(1-i),undefined);
    await assert.rejects(c.inspectQueue(1-i),/invalid fleet/);
    await assert.rejects(c.editQueue({pilot:1-i,revision:0,request_id:testKey("bad"),change:"Pause"}),/invalid fleet/);
  }
  assert.equal((await fetch(url.replace("ws:", "http:").replace("/ws","/watch"))).status,404);
  return url;
}
const batch = pilot => ({pilot,request_id:testKey("race"),actions:trip});
try {
  assert.notEqual(run("create-shared","a","a").status,0);
  const {a,b} = issue("create-shared","a","b");
  assert.notEqual(run("create-shared","x").status,0);
  const first = await open([a,b]);
  let socket;
  const peer = fleet(first, a, {open: () => socket = new WebSocket(first)});
  await peer.ready;
  const disconnected = once(socket, "close");
  socket.close();
  await disconnected;
  assert.equal(peer.fresh,false);
  let checks = 0;
  const resumed = peer.waitFor(() => { checks++; return peer.pilot(0); });
  assert.equal(checks,0);
  assert.ok(await resumed);
  assert.equal(peer.fresh,true);
  await assert.rejects(peer.waitFor(() => false,10), /timed out/);
  await assert.rejects(peer.waitFor(() => { throw Error("decision failed"); }), /decision failed/);
  const pending = peer.waitFor(() => false);
  peer.close();
  await assert.rejects(pending,/Fleet closed/);
  const status = spawnSync("./ops",["status"],{
    encoding:"utf8",env:{...process.env,AGENTIC_WS:first,LATENT_TOKEN:b},
  });
  assert.equal(status.status,0,status.stderr);
  const view = JSON.parse(status.stdout);
  assert.equal(view.org,1);
  assert.deepEqual(view.pilots.map(p=>p.pilot),[1]);
  assert.notEqual(run("rotate-key","a").status,0);
  await assert.rejects(clients[0].queueMany([batch(0),batch(1)]),/invalid fleet/);
  // Drop one actual committed acceptance before the SDK can receive it.
  // A retry must preserve the original bytes even if the caller edits its plan.
  const original = batch(0);
  let lost;
  const interrupted = fleet(first,a,{open() {
    const ws = new WebSocket(first);
    const inspect = packetReader();
    ws.addEventListener("message",event => {
      if (lost || new Uint8Array(event.data)[0] === 4) return;
      const reply = inspect(event.data).find(([frame]) => frame.results);
      if (!reply) return;
      lost = reply[0].results;
      event.stopImmediatePropagation();
      original.actions = ["Dock"];
      ws.close();
    });
    return ws;
  }});
  await interrupted.ready;
  const recovered = await interrupted.queueMany([original], { retryDisconnect:true });
  interrupted.close();
  assert.ok(lost?.[0].accepted);
  assert.deepEqual(recovered,lost);
  const submit = () => Promise.all(clients.map((c,i)=>c.queueMany([batch(i)])));
  const receipts = await submit();
  assert.ok(receipts.every(([r])=>r.accepted));
  await stop();
  const replacement = issue("rotate-key","a").a;
  const url = await open([replacement,b]);
  await assert.rejects(fleet(url,a).ready,/unauthorized/);
  assert.deepEqual(await submit(),receipts);
  await Promise.all(clients.map((c,i) => c.waitFor(() => {
    const p = c.pilot(i);
    return p.paused || !p.pending;
  })));
  const results = clients.map((c,i)=>c.pilot(i));
  console.log(results.map(({ore,credits,paused,failure})=>({ore,credits,paused,failure})),sample(host));
  assert.deepEqual(results.map(p=>Number(p.credits)).sort((a,b)=>a-b),[0,2000]);
  assert.ok(results.find(p=>p.paused).failure.DemandChanged);
  assert.equal(results.find(p=>p.paused).ore,10);
  assert.equal(results.find(p=>!p.paused).ore,0);
} finally {
  if (host) await stop();
  rmSync(root,{recursive:true,force:true});
}
