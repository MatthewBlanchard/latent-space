// Node 24, Linux. Run after tools/package-linux.sh.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { createServer, connect } from "node:net";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as sleep } from "node:timers/promises";
import { server, sample } from "./world.mjs";
import { fleet } from "../examples/fleet.mjs";
import { manager } from "./grants.mjs";
import { local } from "../examples/local.mjs";

const baseline = process.argv.includes("--baseline");
const bin = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const root = mkdtempSync("target/multiplex-");
const db = root + "/world.sqlite";
const { player } = JSON.parse(execFileSync(bin, ["create-shared","player"], {
  env: { ...process.env, AGENTIC_DB: db }
}));
let host = server(db, { AGENTIC_BIN: bin });
let port = Number(new URL(await host.ready).port);
// Count real connections and bytes between the desktop client and game server.
const links = new Set();
let opens = 0, received = 0, sent = 0;
const meter = createServer(peer => {
  const remote = connect(port,"127.0.0.1");
  links.add(peer);
  opens++;
  peer.on("close", () => { links.delete(peer); remote.destroy(); });
  remote.on("close", () => peer.destroy());
  for (const socket of [remote,peer]) {
    socket.setNoDelay();
    socket.on("error", () => socket.destroy());
  }
  peer.on("data", b => sent += b.length).pipe(remote);
  remote.on("data", b => received += b.length).pipe(peer);
});
meter.listen(0, "127.0.0.1");
await once(meter, "listening");
const child = spawn(bin, ["--headless"], { cwd: root, env: {
  LATENT_WS: "ws://127.0.0.1:" + meter.address().port + "/ws",
  LATENT_TOKEN: player
}});
const done = once(child, "exit");
const clients = [];
let adapter;
async function join(client) {
  clients.push(client);
  await client.ready;
  return client;
}
async function until(predicate) {
  const end = performance.now()+5000;
  while (!predicate()) {
    assert.ok(performance.now()<end,"timed out waiting for link state");
    await sleep(10);
  }
}
function metrics() {
  const size = name => statSync(name).size;
  const io = readFileSync("/proc/" + host.pid + "/io", "utf8");
  return { written: Number(io.match(/^write_bytes: (\d+)/m)[1]), db: size(db) + size(db+"-wal") };
}
function latency(values) {
  const sorted = values.slice().sort((a,b) => a-b);
  return [50,95,99].map(p => Number(sorted[Math.ceil(p*sorted.length/100)-1].toFixed(3)));
}
const timeout = setTimeout(() => child.kill(), 30000);
try {
  const lines = createInterface({input: child.stderr});
  const [line] = await Promise.race([once(lines, "line"), done]);
  const owner = line.split(" ")[3];
  const {url, viewer} = JSON.parse(readFileSync(owner));
  const access = manager(viewer);
  // The historical control file predates per-tool permissions.
  const openTool = baseline ? p => fleet(url,JSON.parse(readFileSync(p)).token) : local;
  const paths = [];
  for (let i=0;i<10;i++) paths.push(baseline ? owner : (await access.create("Tool "+i)).path);
  const path = paths[0];
  const watch = url.replace(/ws$/, "watch");
  const read = new URL(viewer).hash.slice(1).split(":")[0];
  let ready = 0, admissions = 0;
  const start = performance.now(), first = metrics();
  const observer = await join(fleet(watch,read, { onChange(fresh, changes) {
    if (!fresh) return;
    for (const event of changes) {
      if (event.ready) ready++;
      else if (!event.value.receipt) admissions++;
    }
  }}));
  const initial = { received, sent };
  const tools = await Promise.all(paths.slice(0,8).map(p => join(openTool(p))));
  assert.equal(opens,baseline ? 9 : 1);
  const joins = { sent:sent-initial.sent, received:received-initial.received };
  if (!baseline) assert.deepEqual(joins, {sent:0, received:0});
  const burst = [], paced = [];
  const batch = i => ({pilot:0, request_id:"order-"+i, actions:["Sell"]});
  const submit = async (tool, i) => {
    const t = performance.now();
    const [res] = await tool.queueMany([batch(i)]);
    (i < 8 ? burst : paced).push(performance.now()-t);
    assert.equal(res.accepted.request_id, "order-"+i);
  };
  // Distinct replies and a read-only inspection compete for one connection.
  const [info] = await Promise.all([observer.inspectQueue(0), ...tools.map(submit)]);
  assert.equal(info.pilot,0);
  await observer.waitFor(() => observer.pilot(0).paused && observer.pilot(0).pending===8);
  const beforeJoin = sent;
  const late = await join(openTool(paths[8]));
  if (!baseline) assert.equal(sent, beforeJoin);
  assert.deepEqual(late.pilot(0),observer.pilot(0));
  tools[1].close();
  // Force separate deliveries, including a tail longer than the replay bound.
  for (let i=8; i<140; i++) {
    await submit(tools[0],i);
    await observer.waitFor(() => observer.pilot(0).pending === i+1);
  }
  const beforeRefresh = sent;
  const refreshed = await join(openTool(paths[9]));
  assert.ok(sent > beforeRefresh);
  assert.deepEqual(refreshed.pilot(0), observer.pilot(0));
  assert.equal(opens,baseline ? 11 : 1);
  assert.equal(admissions,140);
  assert.equal(ready,1);
  const active = clients.filter(c => c!==tools[1]);
  const steady = {received, sent};
  for (const link of links) link.destroy();
  await until(() => ready===2 && active.every(c => c.fresh));
  assert.equal(opens,baseline ? 21 : 2);
  // A reconnect should validate the existing chart, never fetch it again.
  if (!baseline) assert.ok(received - steady.received < initial.received / 2);
  assert.equal(links.size,baseline ? 10 : 1);
  for (const c of active) assert.equal(c.pilot(0).pending,140);
  assert.equal(admissions,140);
  await submit(refreshed,139);
  await submit(late,140);
  await observer.waitFor(() => observer.pilot(0).pending===141);
  assert.equal(admissions,141);
  assert.equal((await observer.inspectQueue(0)).entries.length,141);
  for (const c of clients) c.close();
  await until(() => links.size===0);
  const end = metrics();
  console.log(JSON.stringify({ baseline, elapsed: (performance.now()-start)/1000,
    initial, joins, steady, received, sent, burst:latency(burst), paced:latency(paced.slice(0,132)),
    written:end.written-first.written, growth:end.db-first.db, server:sample(host), client:sample(child) }));
  // A replacement key must invalidate every formerly authorized local view.
  const sessions = await Promise.all([join(fleet(watch, read)),join(openTool(path))]);
  for (const c of sessions) assert.equal(c.pilot(0).pending,141);
  if (!baseline) {
    // Keep an SDK wait alive across a real upstream outage. No Node in PATH.
    const grant = await access.create("Native observer", {mode:"observe"});
    const before = opens;
    adapter = spawn(bin,["--sdk",grant.path],{cwd:root,env:{PATH:""}});
    const exited = once(adapter,"exit");
    const replies = createInterface({input:adapter.stdout});
    const call = async (method,...args) => {
      const answer = Promise.race([once(replies,"line"),exited]);
      adapter.stdin.write(JSON.stringify({method,args})+"\n");
      const [raw] = await answer;
      const reply = JSON.parse(raw);
      assert.equal(reply.error,undefined);
      return reply.result;
    };
    const pilot = await call("pilot",0);
    assert.deepEqual(pilot,sessions[0].pilot(0));
    assert.equal(opens,before);
    const status = await call("sync_status");
    assert.equal(status.state,"fresh");
    assert.equal(status.org_id,0);
    await call("start_updates");
    const wake = call("wait_change",status.cursor,5000);
    for (const link of links) link.destroy();
    const rejoined = await wake;
    assert.equal(rejoined.state,"fresh");
    assert.notEqual(rejoined.cursor,status.cursor);
    await until(() => opens === before+1 && sessions.every(c => c.fresh));
    assert.equal((await call("wait_updates",5000)).reset,true);
    const waiting = call("wait_idle",0,pilot.revision+1,5000);
    for (const link of links) link.destroy();
    await until(() => opens === before+2 && sessions.every(c => c.fresh));
    await submit(sessions[1],141);
    const updated = await waiting;
    assert.equal(updated.pending,142);
    assert.equal(updated.paused,true);
    assert.equal(opens,before+2);
    const actionStatus = await call("wait_change",rejoined.cursor,5000);
    assert.notEqual(actionStatus.cursor,rejoined.cursor);
    await call("start_updates");
    const feed = call("wait_change",actionStatus.cursor,5000);
    await submit(sessions[1],142);
    assert.notEqual((await feed).cursor,actionStatus.cursor);
    const batch = await call("wait_updates",5000);
    assert.equal(batch.reset,false);
    assert.equal(batch.events.at(-1).value.state.pending,143);
    assert.equal((await call("inspect_queue",0)).entries.length,143);
    adapter.stdin.end();
    assert.deepEqual(await exited,[0,null]);
    adapter = undefined;
    console.log("PASS embedded adapter resumes a pending wait on the shared connection");
  }
  await host.stop();
  execFileSync(bin, ["rotate-key","player"], { env: { ...process.env, AGENTIC_DB:db } });
  host = server(db, { AGENTIC_BIN:bin });
  port = Number(new URL(await host.ready).port);
  await until(() => sessions.every(c => c.orgId === undefined));
  for (const c of sessions) {
    assert.equal(c.fresh, false);
    assert.deepEqual(c.pilotIds(), []);
    assert.equal(c.station("NewSol"), undefined);
  }
  const revoked = opens;
  await assert.rejects(openTool(path).ready,/unauthorized/);
  if (!baseline) assert.equal(opens, revoked);
  console.log("PASS connection counts, private replies, replay, snapshot refresh, recovery, idle teardown and revocation");
} finally {
  clearTimeout(timeout);
  adapter?.kill();
  for (const c of clients) c.close();
  child.kill();
  await done;
  for (const link of links) link.destroy();
  meter.close();
  await host.stop();
  rmSync(root,{recursive:true,force:true});
}
