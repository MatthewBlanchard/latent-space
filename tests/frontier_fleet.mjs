// Real cross-Org combat and recruited pilots on the fleet WebSocket.
import { fleet } from "../examples/fleet.mjs";
import { server } from "./world.mjs";
import { randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { mkdtempSync, rmSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import assert from "node:assert/strict";

const root = mkdtempSync("target/wild-");
const path = root + "/world.sqlite";
const keys = Array.from({length:101},()=>randomBytes(24).toString("hex"));
const env = {AGENTIC_FIXTURE: JSON.stringify(keys)};
let host = server(path), a, b;
const action = Frontier => ({Frontier});
async function until(predicate){
  const end = performance.now()+35000;
  while(!predicate()){
    assert.ok(performance.now()<end,"event timeout");
    await sleep(10);
  }
}
async function open() {
  host = server(path,env);
  const url = await host.ready;
  a = fleet(url,keys[0],{onFrame(frame){
    assert.notEqual(frame.key,"pilot/1");
    assert.notEqual(frame.value?.inventory?.key,"pilot/1");
  }});
  b = fleet(url,keys[1],{onFrame(frame){
    assert.notEqual(frame.key,"pilot/0");
    assert.notEqual(frame.key,"pilot/2");
  }});
  await Promise.all([a.ready,b.ready]);
}
try {
  await host.ready;
  await host.stop();
  const db=new DatabaseSync(path);
  db.exec("UPDATE pilots SET data=json_set(data,'$.org',id,'$.profile.system',100,'$.credits',10000,'$.docked',json('false'));UPDATE pilots SET data=json_set(data,'$.ship','burrower','$.profile.freight.plate',8,'$.profile.freight.circuit',3) WHERE id=0; UPDATE pilots SET data=json_set(data,'$.profile.freight.circuit',3) WHERE id=1");
  db.close();
  await open();
  const destination=a.galaxy.systems.get(100).lanes[0];
  const site = a.galaxy.systems.get(100);
  assert.equal(site.stations.length,0);
  const scoop = source => ({Scoop:{source,item:"circuit",units:1}});
  await b.queueMany([{pilot:1,request_id:"drop",actions:["Jettison",scoop("jettison")]}]);
  await a.waitFor(() => site.intelligence?.containers?.[0].items.circuit === 2, 5000);
  assert.deepEqual(site.intelligence.containers, [{place:"Port",source:"jettison",items:{circuit:2}}]);
  await a.queueMany([{pilot:0,request_id:"settle",actions:[scoop("jettison"),action("EstablishStation"),"Dock"]}]);
  await until(()=>site.stations.length===1 && b.galaxy.systems.get(100).stations.length===1 && a.pilot(0).docked);
  assert.deepEqual(site.stations[0].market.orders, []);
  assert.deepEqual(a.pilot(0).profile.freight, {});
  assert.equal(a.pilot(0).credits, 8000);
  await b.queueMany([{pilot:1,request_id:"escape",actions:[action({Jump:destination})]}]);
  await a.queueMany([{pilot:0,request_id:"raid",actions:[
    action({Recruit:"kestrel"}),"Undock",action({Target:1}),
  ]}]);
  await until(()=>b.pilot(1).profile.clones===1);
  await a.queueMany([{pilot:0,request_id:"salvage",actions:[
    scoop("wreck"),{Fly:"Field"},action({Target:"Pirates"}),
  ]}]);
  await a.waitFor(()=>site.intelligence?.hive?.phase==="cleared",25000);
  await a.queueMany([{pilot:0,request_id:"recover",actions:[action("Salvage")]}]);
  await until(()=>a.pilot(2));
  await assert.rejects(b.inspectQueue(2),/invalid fleet/);
  await a.queueMany([{pilot:2,request_id:"travel",actions:["Undock",action({Jump:destination}),action({Jump:100}),"Dock"]}]);
  await until(()=>b.pilot(1).profile.clones===1 && a.pilot(2).profile.system===100 && a.pilot(2).fuel===1000 &&
    a.pilot(2).docked && a.pilot(0).profile.freight.plate===1);
  const verify=async()=>{
    assert.equal(a.galaxy.systems.get(100).stations.length,1);
    assert.equal(a.pilot(1),undefined);
    assert.equal(b.pilot(0),undefined);
    assert.equal(b.pilot(2),undefined);
    assert.equal(b.pilot(1).paused,true);
    assert.equal(b.pilot(1).profile.system,0);
    assert.equal(b.pilot(1).fuel,0);
    assert.equal(b.pilot(1).credits,10000);
    assert.equal(a.galaxy.systems.get(100).intelligence.hive.phase,"cleared");
    assert.equal(a.pilot(0).profile.skills.combat,0);
    assert.ok(a.pilot(0).profile.practice.gunnery.work_ms > 0);
    assert.equal(a.pilot(0).profile.freight.plate,1);
    assert.equal(a.pilot(0).profile.freight.circuit,1);
    assert.deepEqual(a.galaxy.systems.get(100).intelligence.containers,
      [{place:"Port",source:"jettison",items:{circuit:1}}]);
    assert.deepEqual(b.pilot(1).profile.freight,{});
    assert.equal(a.pilot(2).profile.system,100);
    assert.equal(a.pilot(2).fuel,1000);
    assert.equal((await a.inspectQueue(2)).entries.length,0);
    await assert.rejects(b.inspectQueue(2),/invalid fleet/);
  };
  await verify();
  a.close();b.close();await host.stop();
  await open();
  await verify();
  console.log("PASS public drops, cross-Org pickup, wreck cargo, recruit ownership, jump, PvP, clone pause, pirate salvage and restart");
}finally{
  a?.close();b?.close();await host.stop();rmSync(root,{recursive:true,force:true});
}
