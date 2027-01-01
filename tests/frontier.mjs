import { testKey } from "./intent.mjs";
// Run after cargo build --locked --release, Node 24 on Linux.
import { connect } from "../examples/client.mjs";
import { server, sample } from "./world.mjs";
import { mkdtempSync, rmSync, readFileSync, statSync } from "node:fs";
import assert from "node:assert/strict";
const root = mkdtempSync("target/frontier-");
const path = root + "/save.sqlite";
let host = server(path), client;
const done = Promise.withResolvers();
const timer = setTimeout(() => done.reject(new Error("timed out")), 60000);
const actions = [
  "Undock", { Fly: "Field" }, "Gather", { Fly: "Port" }, "Dock",
  { Frontier: { Unload: {item:"ore", units:10} } },
  { Frontier: { Limit: {item:"ore", buy:false, price:100, units:5} } },
  { Frontier: "Collect" },
  { Frontier: { Build:"refine" } },
  { Frontier: "WaitForIndustry" },
];
try {
  let frames=0, bytes=0;
  const url=await host.ready;
  client=await connect(url,event=>{
    frames++;
    bytes+=Buffer.byteLength(JSON.stringify(event));
    if(event.job?.Produce) assert.deepEqual(event.ore_balance,{
      gathered:10, consumed:10, circulating:0, stored_at_depot:0
    });
    if(event.receipt) assert.deepEqual(event.receipt.outcome,{Ok:null});
    if(event.receipt?.action?.Frontier==="WaitForIndustry") done.resolve();
  });
  await client.request("subscribe");
  assert.equal(client.rules().systems,2500);
  assert.deepEqual((await client.star(0)).lanes,client.galaxy.systems.get(0).lanes);
  const writes=()=>Number(readFileSync("/proc/"+host.pid+"/io","utf8").match(/^write_bytes: (\d+)/m)[1]);
  const size=()=>statSync(path).size+statSync(path+"-wal").size;
  const start=sample(host), w=writes(), initial=size();
  const accepted=await client.queue(0,testKey("expedition"),actions);
  await done.promise;
  const end=sample(host);
  assert.equal(client.pilot(0).pending,0);
  const book=client.exchange(0,"Port");
  assert.equal(book.accounts[0].goods.plate,2);
  assert.equal(book.history.at(-1).units,5);
  assert.equal(client.pilot(0).credits,book.history.at(-1).price*5-100);
  console.log({frames,decodedBytes:bytes,wall:end.t-start.t,cpu:end.user+end.sys-start.user-start.sys,peakMiB:end.peakMiB,writes:writes()-w,growth:size()-initial});
  client.close(); await host.stop();
  host=server(path);
  client=await connect(await host.ready,()=>{});
  await client.request("subscribe");
  assert.deepEqual(client.exchange(0,"Port"),book);
  assert.deepEqual(await client.queue(0,testKey("expedition"),actions),accepted);
  console.log("PASS trade, production, restart and idempotent retry");
} finally {
  clearTimeout(timer); client?.close(); await host.stop(); rmSync(root,{recursive:true,force:true});
}
