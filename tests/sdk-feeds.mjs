// Run tools/package-linux.sh and cargo build --features fleet-bench first.
// Two real desktop clients, two external JSON Lines tools, one synthetic publisher.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import { encode } from "../examples/wire.mjs";
import { manager } from "./grants.mjs";
import { server } from "./world.mjs";

const bin = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const cwd = mkdtempSync(resolve("target/sdk-feed-"));
const keys = Array.from({length:101}, () => randomBytes(32).toString("hex"));
const host = server(cwd+"/db.sqlite", {
  AGENTIC_BIN:process.env.FLEET_BIN ?? "target/debug/agentic-space",
  AGENTIC_FIXTURE:JSON.stringify(keys)
});
const children = [];
function launch(args, env={}) {
  const child = spawn(bin,args,{cwd,env:{XDG_DATA_HOME:cwd,...env}});
  const done = once(child,"exit");
  children.push({child,done});
  return child;
}

async function connect(org) {
  const app = launch(["--headless"],{LATENT_WS:await host.ready,LATENT_TOKEN:keys[org]});
  const [line] = await once(createInterface({input:app.stderr}),"line");
  const {viewer} = JSON.parse(readFileSync(line.split(" ")[3]));
  const grant = await manager(viewer).create("Observer",{mode:"observe"});
  const tool = launch(["--sdk",grant.path]);
  const output = createInterface({input:tool.stdout})[Symbol.asyncIterator]();
  const call = async (method,...args) => {
    tool.stdin.write(JSON.stringify({method,args})+"\n");
    const reply = await output.next();
    assert.ok(!reply.done,"unexpected end of SDK output");
    const {result,error} = JSON.parse(reply.value);
    assert.equal(error,undefined);
    return result;
  };
  const status = await call("sync_status");
  assert.equal(status.org_id,org);
  assert.equal(status.state,"fresh");
  return {call, status};
}

let publisher;
const timeout = setTimeout(() => {
  for (const {child} of children) child.kill();
  publisher?.close();
},20000);
try {
  publisher = new WebSocket(await host.ready);
  await once(publisher,"open");
  publisher.send(encode({token:keys[100]}));
  await once(publisher,"message");
  const publish = (key,value,org) => publisher.send(encode({key,value,org}));
  const [owner,other] = await Promise.all([connect(0),connect(1)]);
  const waiting = owner.call("wait_change",owner.status.cursor,5000);
  publish("order/my-trade",{price:125},0);
  assert.notEqual((await waiting).cursor,owner.status.cursor);
  assert.deepEqual(await owner.call("order","my-trade"),{price:125});
  assert.deepEqual(await other.call("sync_status"),other.status);
  assert.equal(await other.call("order","my-trade"),null);
  publish("storage/Port/org/0",{ore:31},0);
  publish("storage/Port/personal/0",{plate:2},0);
  publish("account/0/Port/0",{credits:450},0);
  publish("fuelOwner/0",{credits:900},0);
  publish("discovery/100",{deposits:[],wormhole:2399},0);
  publish("contract/secret",{units:3},0);
  publish("book/test",{price:40});
  publish("contract/open",{units:7});
  // Only wait for notifications. Check the last entry on each independent feed.
  for (const tool of [owner,other]) {
    let {cursor} = tool.status;
    while (!await tool.call("contract","open") ||
           (tool===owner && !await tool.call("contract","secret"))) {
      ({cursor} = await tool.call("wait_change",cursor,5000));
    }
    assert.deepEqual(await tool.call("book","test"),{price:40});
    assert.deepEqual(await tool.call("contract","open"),{units:7});
    assert.deepEqual(await tool.call("contract","secret"),tool===owner ? {units:3} : null);
    const discovery = tool===owner ? {deposits:[],wormhole:2399} : null;
    assert.deepEqual(await tool.call("discovery",100),discovery);
    assert.deepEqual((await tool.call("systems",[100]))[0].discovery ?? null,discovery);
    assert.deepEqual(await tool.call("account",0,"Port",0),tool===owner ? {credits:450} : null);
    assert.deepEqual(await tool.call("depot_owner",0),tool===owner ? {credits:900} : null);
    assert.deepEqual(await tool.call("org_storage","Port"),tool===owner ? {ore:31} : {});
    assert.deepEqual(await tool.call("personal_storage","Port",0),tool===owner ? {plate:2} : {});
  }
  let {cursor} = await owner.call("start_updates");
  for (let revision=1;revision<=257;revision++)
    publish("pilot/0",{state:{revision}},0);
  publish("order/fence",{done:true},0);
  while (!await owner.call("order","fence"))
    ({cursor} = await owner.call("wait_change",cursor,5000));
  const overflow = await owner.call("wait_updates",5000);
  assert.ok(overflow.reset);
  assert.ok(overflow.events.length <= 256);
  assert.equal((await owner.call("pilot",0)).revision,257);
  assert.equal(await other.call("pilot",0),null);
  console.log("PASS packaged SDK public updates, private cache isolation and scoped change notifications");
} finally {
  clearTimeout(timeout);
  publisher?.close();
  for (const {child} of children) child.kill();
  await Promise.all(children.map(c=>c.done));
  await host.stop();
  rmSync(cwd,{recursive:true,force:true});
}
