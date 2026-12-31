// Run after tools/package-linux.sh. Use two isolated player clients.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { resolve } from "node:path";
import { fleet } from "../examples/fleet.mjs";
import { trip } from "../examples/client.mjs";
import { manager } from "./grants.mjs";
import { DatabaseSync } from "node:sqlite";
import { server } from "./world.mjs";

const bin = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const dir = mkdtempSync("target/bridge-");
const db = dir + "/game.sqlite";
const keys = JSON.parse(execFileSync(bin, ["create-shared", "a", "b"], {
  env: { ...process.env, AGENTIC_DB: db }
}));
// Two pilots for Alice, one for Bob. Exercise scope within an authorized Org.
const fixture = new DatabaseSync(db);
fixture.exec("INSERT INTO pilots(id,data) SELECT 2,data FROM pilots WHERE id=0");
fixture.close();
const host = server(db, { AGENTIC_BIN: bin });
const cleanup = [], clients = [];
const connect = game => { clients.push(game); return game; };
async function launch(token) {
  const child = spawn(bin, ["--headless"], {
    cwd: dir,
    env: { LATENT_WS: await host.ready, LATENT_TOKEN: token, AGENTIC_PORT: "0" },
  });
  const done = once(child, "exit");
  let path;
  cleanup.push(async () => {
    child.kill();
    await done;
    if (path) assert.throws(() => statSync(path), {code: "ENOENT"});
  });
  const lines = createInterface({ input: child.stderr });
  const [line] = await Promise.race([once(lines, "line"), done]);
  assert.match(line, /^Latent Space session \/proc\/\d+\/fd\/\d+$/);
  path = line.split(" ")[3];
  assert.equal(statSync(path).mode & 0o077, 0);
  const raw = readFileSync(path, "utf8");
  assert.ok(!raw.includes(token));
  const { url, viewer } = JSON.parse(raw);
  const watch = url.replace(/ws$/, "watch");
  const read = new URL(viewer).hash.slice(1).split(":")[0];
  assert.equal(JSON.parse(raw).token,undefined);
  const grants = manager(viewer);
  const tool = await grants.create("Controller");
  return { watch, read, url, viewer, path:tool.path, grants };
}
try {
  const a = await launch(keys.a), b = await launch(keys.b);
  const bad = await launch("0".repeat(64));
  await assert.rejects(fleet(bad.watch, bad.read).ready, /unauthorized/);
  const root = new URL(a.viewer).origin;
  const zip = await fetch(root + "/latent-space-sdk.zip");
  writeFileSync(dir + "/sdk.zip", Buffer.from(await zip.arrayBuffer()));
  execFileSync("python3", ["-m", "zipfile", "-e", dir + "/sdk.zip", dir + "/sdk"]);
  const { local } = await import(resolve(dir, "sdk/local.mjs"));
  await assert.rejects(local(bad.path).ready, /unauthorized/);
  const control = connect(local(a.path));
  const other = connect(local(b.path));
  let socket, updates = 0;
  const viewer = connect(fleet(a.watch, a.read, {
    open: url => socket = new WebSocket(url),
    onChange(fresh, changes) {
      if (fresh) updates += changes.filter(c => c.value && !c.value.receipt).length;
    }
  }));
  const second = connect(fleet(b.watch, b.read));
  await Promise.all(clients.map(c => c.ready));
  assert.deepEqual(viewer.pilotIds().sort(), [0,2]);
  assert.deepEqual(second.pilotIds(), [1]);
  await assert.rejects(fleet(a.url, a.read).ready, /unauthorized/);
  await assert.rejects(fleet(a.watch, b.read).ready, /unauthorized/);
  await assert.rejects(viewer.inspectQueue(1), /invalid fleet/);
  const {openSession} = await import(resolve(dir, "sdk/session.mjs"));
  const planner = await openSession(a.path);
  const actions = structuredClone(trip);
  const batch = await planner.call("prepare_batch", [0, actions]);
  actions[1].Fly = "Port";
  assert.deepEqual(batch.actions,trip);
  assert.match(batch.request_id,/^[a-f0-9]{32}$/);
  assert.notEqual((await planner.call("prepare_batch",[0,trip])).request_id,batch.request_id);
  writeFileSync(dir+"/intent.json",JSON.stringify(batch));
  planner.close();
  await assert.rejects(viewer.queueMany([batch]), /read_only/);
  await assert.rejects(viewer.editQueue({ pilot: 0, revision: 0, request_id: "x", change: "Pause" }), /read_only/);
  await assert.rejects(other.queueMany([batch]), /invalid fleet/);
  const restricted = await a.grants.create("Miner",{mode:"selected",pilots:[0]});
  const {token} = JSON.parse(readFileSync(restricted.path));
  for (const auth of [token,a.read,"wrong"]) {
    assert.equal((await a.grants.request("GET","",null,auth)).status,403);
    assert.equal((await a.grants.request("POST","",{name:"extra",scope:{mode:"org"}},auth)).status,403);
    assert.equal((await a.grants.request("DELETE","/"+restricted.id,null,auth)).status,403);
  }
  assert.equal((await a.grants.request("POST","",{name:"empty",scope:{mode:"selected",pilots:[]}})).status,400);
  const report = await a.grants.create("Report",{mode:"observe"});
  const readOnly = connect(local(report.path)), miner = connect(local(restricted.path));
  const duplicate = connect(local(restricted.path));
  await Promise.all([miner.ready,duplicate.ready,readOnly.ready]);
  assert.ok(miner.canControl(0) && !miner.canControl(2) && !miner.canControl(1));
  assert.ok(control.canControl(2) && !control.canControl(1));
  assert.ok(!readOnly.canControl(0));
  assert.equal((await readOnly.inspectQueue(2)).pilot,2);
  await assert.rejects(readOnly.queueMany([batch]), /read_only/);
  await assert.rejects(readOnly.editQueue({pilot:0,request_id:"bad",revision:0,change:"Pause"}), /read_only/);
  await assert.rejects(miner.editQueue({pilot:2,request_id:"bad",revision:0,change:"Pause"}), /pilot_not_granted/);
  await assert.rejects(miner.queueMany([batch,{...batch,pilot:2}]), /pilot_not_granted/);
  assert.equal((await control.inspectQueue(0)).entries.length,0);
  assert.equal((await control.inspectQueue(2)).entries.length,0);
  const [reply] = await miner.queueMany([batch]);
  assert.ok(reply.accepted);
  await viewer.waitFor(() => viewer.pilot(0).pending === trip.length, 2000);
  assert.deepEqual((await viewer.inspectQueue(0)).entries.map(e => e.action), trip);
  const closed = [miner,duplicate].map(c => assert.rejects(c.waitFor(()=>false,2000),/Fleet closed/));
  await a.grants.revoke(restricted);
  await Promise.all(closed);
  assert.equal(miner.canControl(0),false);
  assert.deepEqual(duplicate.pilotIds(),[]);
  assert.throws(()=>local(restricted.path),/revoked/);
  await assert.rejects(fleet(a.url,token).ready,/unauthorized/);
  const fresh = await a.grants.create("Replacement");
  assert.notEqual(restricted.path,fresh.path);
  assert.ok(viewer.fresh && control.fresh && readOnly.fresh);
  assert.deepEqual(await control.queueMany([batch]), [reply]);
  await viewer.inspectQueue(0);
  assert.equal(updates, 1);
  socket.close();
  await once(socket, "close");
  await viewer.waitFor(() => viewer.fresh);
  assert.equal(updates, 1);
  assert.equal(second.pilot(1).pending, 0);
  assert.equal(second.pilot(0), undefined);
  await cleanup.shift()();
  await assert.rejects(control.waitFor(() => !control.pilot(0).pending, 300), /timed out/);
  const again = await launch(keys.a);
  await assert.rejects(fleet(again.watch, a.read).ready, /unauthorized/);
  const recovered = connect(fleet(again.watch, again.read));
  await recovered.ready;
  await recovered.waitFor(() => recovered.pilot(0).credits === 2000);
  assert.equal(recovered.pilot(0).pending, 0);
  // A different controller process has only the saved intent and a new grant.
  // Retrying a settled trip must return the exact original receipt.
  const replay = execFileSync("/usr/bin/python3", ["-c", `
import json, sys
from latent_space import Client
with Client(sys.argv[1]) as c:
    with open("../intent.json") as f:
        batch = json.load(f)
    print(json.dumps(c.queue_many([batch])))
    assert c.inspect_queue(0)["entries"] == []
    assert c.pilot(0)["credits"] == 2000
`,again.path],{cwd:dir+"/sdk",env:{LATENT_CLIENT:bin},timeout:10000});
  assert.deepEqual(JSON.parse(replay),[reply]);
  console.log("PASS saved SDK intent across viewer restart, fresh grant and language change");
  console.log("PASS private sessions, separate Orgs, read-only viewer, order delivery, retry, client restart and settlement");
} finally {
  for (const client of clients) client.close();
  for (const stop of cleanup) await stop();
  await host.stop();
  rmSync(dir, { recursive: true, force: true });
}
