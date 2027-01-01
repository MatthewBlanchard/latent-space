// Run after tools/package-linux.sh with Node 24, Python 3 and Cargo.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import { manager } from "./grants.mjs";
import { contract } from "./contract.mjs";
import { bindings } from "./bindings.mjs";
import { server } from "./world.mjs";

const bin = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const cwd = mkdtempSync(resolve("target/languages-"));
const run = (cmd,...args) => execFileSync(cmd,args,{cwd,timeout:60000,stdio:"pipe"}).toString();
// No Node, shell utilities, project assets, Steam credentials or display.
const clean = {PATH:cwd+"/empty",XDG_DATA_HOME:cwd+"/player data"};
const link = clean.XDG_DATA_HOME+"/latent-space/sdk-v1";
const native = (cmd,...args) => execFileSync(cmd,args,{
  cwd,env:clean,timeout:75000,stdio:"pipe"
}).toString();
const db = cwd+"/shared.sqlite";
const keys = JSON.parse(execFileSync(bin,["create-shared","one","two"],{
  env:{...process.env,AGENTIC_DB:db}
}));
const host = server(db,{AGENTIC_BIN:bin});
const clients = [];
async function launch(extra, exe=bin) {
  const child = spawn(exe,["--headless"],{
    cwd,env:{...clean,AGENTIC_PORT:"0",...extra}
  });
  const done = once(child,"exit");
  clients.push(async () => { child.kill(); await done; });
  const lines = createInterface({input:child.stderr});
  const [line] = await Promise.race([once(lines,"line"),done]);
  return line.split(" ")[extra.LATENT_WS ? 3 : 2];
}
try {
  run(bin,"--export-sdk");
  run("python3","-m","zipfile","-e","latent-space-sdk.zip",".");
  const read = name => JSON.parse(readFileSync(cwd+"/"+name));
  const api = read("api.json");
  const methods = read("methods.json");
  assert.equal(api.version,1);
  assert.deepEqual(Object.keys(methods).sort(),Object.keys(api.methods).sort());
  const catalog = read("languages.json");
  const files = {};
  for (const [name,entry] of Object.entries(catalog)) {
    assert.ok(["first-class","generated"].includes(entry.tier));
    files[name] = readFileSync(cwd+"/"+entry.binding,"utf8");
  }
  assert.equal(catalog.Java.tier,"generated");
  for (const [name, spellings] of Object.entries(methods)) {
    assert.deepEqual(Object.keys(spellings).sort(),Object.keys(files).sort());
    for (const [language,source] of Object.entries(files)) {
      if (language === "JavaScript") continue;
      assert.ok(source.includes(spellings[language]+(language==="Nim" ? "*(" : language==="Bash" ? "()" : language==="Perl" ? " {" : language==="TypeScript" ? ":" : "(")),
        language+" missing "+name);
    }
    assert.equal(spellings.JavaScript,'call("'+name+'", args)');
  }
  const schema = read("results.schema.json");
  assert.deepEqual(Object.keys(schema.properties).sort(),Object.keys(api.methods).sort());
  const queueSchema = read("queue_many.schema.json");
  const editSchema = read("edit_queue.schema.json");
  const failureSchema = read("failure.schema.json");
  assert.ok(queueSchema.$defs.Command);
  assert.ok(editSchema.$defs.Change);
  assert.equal(failureSchema.title,"Failure");
  assert.ok(JSON.stringify(failureSchema).includes("DemandChanged"));
  assert.ok(JSON.stringify(failureSchema).includes("Emergency propulsion needs an empty hold"));
  const expectedDefs = new Set([
    ...Object.keys(api.models),
    ...Object.keys(api.unions),
    ...Object.keys(queueSchema.$defs ?? {}),
    ...Object.keys(editSchema.$defs ?? {}),
    ...Object.keys(failureSchema.$defs ?? {}),
    "Failure",
  ]);
  assert.deepEqual(Object.keys(schema.$defs).sort(),[...expectedDefs].sort());
  const sharedUrl = await host.ready;
  const file = await launch({LATENT_WS:sharedUrl,LATENT_TOKEN:keys.one});
  assert.equal(readlinkSync(link),bin);
  const grants = manager(JSON.parse(readFileSync(file)).viewer);
  const reader = await grants.create("Observer",{mode:"observe"});
  const writer = await grants.create("Python",{mode:"selected",pilots:[0]});
  // Moving the installation must not change which world a tool targets.
  const moved = cwd+"/New Steam Library $game";
  copyFileSync(bin,moved);
  const sandbox = await launch({},moved);
  assert.equal(readlinkSync(link),moved);
  await contract(cwd,api,reader.path,false);
  await contract(cwd,api,sandbox,true);
  const inspect = (env, target=reader.path) => execFileSync("/usr/bin/python3",["-c",`
from latent_space import Client
import sys
with Client(sys.argv[1]) as c:
    print(c.pilot_ids())
`,target], {cwd,env,stdio:"pipe",timeout:10000,encoding:"utf8"}).trim();
  assert.equal(inspect(clean),"[0]");
  const home = cwd+"/other home";
  mkdirSync(home+"/.local/share", {recursive:true});
  const homeTarget = await launch({XDG_DATA_HOME:undefined,HOME:home});
  assert.equal(readlinkSync(home+"/.local/share/latent-space/sdk-v1"),bin);
  assert.match(inspect({HOME:home,PATH:""},homeTarget),/^\[0/);
  // The override wins even with a working registration and a fallback PATH.
  assert.throws(()=>inspect({...clean,LATENT_CLIENT:cwd+"/missing"}),/FileNotFoundError/);
  const fallback = cwd+"/fallback";
  mkdirSync(fallback);
  symlinkSync(bin,fallback+"/LatentSpace");
  assert.equal(inspect({PATH:fallback}),"[0]");
  assert.equal(inspect({PATH:"",LATENT_CLIENT:moved}),"[0]");
  console.log("PASS automatic launcher, moved executable, separate worlds, explicit override and PATH fallback");
  const ids = new Set();
  for (const [cmd,adapter] of [[bin,"--sdk"],[process.execPath,"stdio.mjs"]]) {
    const raw = execFileSync(cmd,[adapter,reader.path],{
      env:clean,
      cwd,timeout:10000,input:[
        "bad json",
        '{"method":"constructor"}',
        '{"method":"pilot","args":["0"]}',
        '{"method":"pilot_ids"}',
        '{"method":"prepare_batch","args":[0,[]]}',
        '{"method":"prepare_edit","args":[0,1,[]]}',
        '{"method":"prepare_batch","args":[0,["Undock"]]}',
        '{"method":"prepare_edit","args":[0,1,"Pause"]}',
        '{"method":"prepare_edit","args":[0,1,{"Cancel":2}]}',
        ""
      ].join("\n")
    }).toString().trim().split("\n").map(line=>JSON.parse(line));
    assert.equal(raw.length,9);
    for (const reply of raw.slice(0,3)) assert.ok(reply.error);
    assert.deepEqual(raw[3],{result:[0]});
    assert.ok(raw[4].error && raw[5].error);
    assert.deepEqual(raw.slice(6).map(({result})=>{
      const {request_id,...fields} = result;
      assert.match(request_id,/^[a-f0-9]{32}$/);
      assert.ok(!ids.has(request_id));
      ids.add(request_id);
      return fields;
    }),[{pilot:0,actions:["Undock"]},{pilot:0,revision:1,change:"Pause"},
        {pilot:0,revision:1,change:{Cancel:2}}]);
  }
  writeFileSync(cwd+"/inspect.mts",`
    import {connect} from "./client.mts";
    const c = await connect(process.argv[2]);
    try { console.log(await c.can_control(0), await c.pilot_ids()); }
    finally { c.close(); }
  `);
  writeFileSync(cwd+"/typed.mts",`
    import assert from "node:assert/strict";
    import {connect, Actions, Frontier, Places, Changes} from "./client.mts";
    const c = await connect(process.argv[2], { token: process.argv[3] });
    try {
      const status = await c.sync_status();
      assert.equal(status.mode, "shared");
      assert.equal(status.state, "fresh");
      assert.equal(status.org_id, 1);
      const ids = await c.pilot_ids();
      assert.deepEqual(ids, [1]);
      assert.equal(await c.can_control(1), true);
      assert.deepEqual(await c.org_storage("Port"), {});
      await assert.rejects(c.frontier(), /sandbox/i);
      const bad = await c.prepare_batch(1, [Actions.sell]);
      const res = await c.queue_many([bad]);
      const acc = typeof res[0] === "object" && res[0].accepted;
      assert.ok(acc);
      const failed = await c.wait_idle(1, acc.revision, 10000);
      assert.equal(failed.failure, "InsufficientCargo");
      assert.equal(failed.paused, true);
      const q = await c.inspect_queue(1);
      assert.equal(q.failure, "InsufficientCargo");
      const clear = await c.prepare_edit(1, q.revision, Changes.clear);
      const r1 = await c.edit_queue(clear);
      const clean = await c.wait_idle(1, r1.revision, 10000);
      assert.equal(clean.failure ?? null, null);
      assert.equal(clean.paused, false);
      const failed2 = await c.run(1, [Actions.sell], 10000);
      assert.equal(failed2.failure, "InsufficientCargo");
      assert.equal(failed2.paused, true);
      const r2 = await c.change_queue(1, Changes.clear);
      const clean2 = await c.wait_idle(1, r2.revision, 10000);
      assert.equal(clean2.failure ?? null, null);
      assert.equal(clean2.paused, false);
      const acc2 = await c.submit(1, [Actions.sell]);
      assert.equal(acc2.pilot, 1);
      const r3 = await c.change_queue(1, Changes.clear);
      const clean3 = await c.wait_idle(1, r3.revision, 10000);
      assert.equal(clean3.failure ?? null, null);
      assert.equal(clean3.paused, false);
      await assert.rejects(c.submit(999, [Actions.undock]));
      assert.deepEqual(Actions.fly(Places.orbit(2)), { Fly: { Orbit: 2 } });
      assert.deepEqual(Actions.frontier(Frontier.jump(3)), { Frontier: { Jump: 3 } });
    } finally { c.close(); }
  `);
  writeFileSync(cwd+"/rust/src/main.rs",`
    use latent_space_sdk::{Action, Change, Client, Command, Failure, Outcome, Place};
    fn main() -> std::io::Result<()> {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(|s| s.as_str()) == Some("--headless-shared") {
            let mut game = Client::with_token(&args[2], &args[3])?;
            let status = game.sync_status_typed()?;
            assert_eq!(status.mode, "shared");
            assert_eq!(status.org_id, Some(1));
            assert_eq!(game.pilot_ids_typed()?, vec![1]);
            assert_eq!(game.can_control_typed(1)?, true);
            let trip = game.mining_trip_typed()?;
            assert_eq!(trip[0], Action::Undock);
            let pilot = game.pilot_typed(1)?.unwrap();
            assert_eq!(pilot.place, Place::Port);
            let batch = game.prepare_batch_typed(1, &[Action::Undock, Action::Fly(Place::Field), Action::Frontier(Command::Survey)])?;
            assert_eq!(batch.actions[1], Action::Fly(Place::Field));
            let edit = game.prepare_edit_typed(1, pilot.revision, &Change::Replace(vec![Action::Dock]))?;
            assert_eq!(edit.change, Change::Replace(vec![Action::Dock]));
            let fail_batch = game.prepare_batch_typed(1, &[Action::Sell])?;
            let outcomes = game.queue_many_typed(&[fail_batch])?;
            let rev = match &outcomes[0] {
                Outcome::Submission(s) => s.accepted.as_ref().unwrap().revision,
                other => panic!("unexpected outcome {other:?}"),
            };
            let paused = game.wait_idle_typed(1, rev, 10_000)?;
            assert_eq!(paused.failure, Some(Failure::InsufficientCargo));
            let q = game.inspect_queue_typed(1)?;
            assert_eq!(q.failure, Some(Failure::InsufficientCargo));
            let clear = game.prepare_edit_typed(1, q.revision, &Change::Clear)?;
            let r1 = game.edit_queue_typed(&clear)?;
            let idle = game.wait_idle_typed(1, r1.revision, 10_000)?;
            assert_eq!(idle.failure, None);
            let paused2 = game.run_typed(1, &[Action::Sell], 10_000)?;
            assert_eq!(paused2.failure, Some(Failure::InsufficientCargo));
            let r2 = game.change_queue_typed(1, &Change::Clear)?;
            let idle2 = game.wait_idle_typed(1, r2.revision, 10_000)?;
            assert_eq!(idle2.failure, None);
            let acc2 = game.submit_typed(1, &[Action::Sell])?;
            assert_eq!(acc2.pilot, 1);
            let r3 = game.change_queue_typed(1, &Change::Clear)?;
            assert_eq!(game.wait_idle_typed(1, r3.revision, 10_000)?.failure, None);
            return Ok(());
        }
        let mut game = Client::new(&args[1])?;
        assert_eq!(game.system(0)?["name"], "New Sol");
        assert_eq!(game.route(0, 0)?, serde_json::json!([0]));
        assert_eq!(game.catalog()?["frontier"]["systems"], 2500);
        assert_eq!(game.inspect_queue(0)?["pilot"], 0);
        assert_eq!(game.can_control(0)?, false);
        assert!(game.queue_many(serde_json::json!([{"pilot":0,"request_id":"denied","actions":["Undock"]}])).is_err());
        assert!(game.submit(0, serde_json::json!(["Undock"])).is_err());
        Ok(())
    }
  `);
  run("cargo","build","--offline","--quiet","--manifest-path","rust/Cargo.toml","--target-dir","compiled");
  for (const target of [reader.path,sandbox.replace(/ws$/,"watch")]) {
    assert.match(run("node","inspect.mts",target),/^false \[ 0/);
    native(cwd+"/compiled/debug/latent-space-sdk",target);
  }
  // Headless shared-world authentication (no desktop client launched for account two).
  for (const [cmd,adapter] of [[bin,"--sdk"],[process.execPath,"stdio.mjs"]]) {
    const out = execFileSync(cmd,[adapter,sharedUrl],{
      env:{...clean,LATENT_TOKEN:keys.two},
      cwd,timeout:10000,input:'{"method":"sync_status"}\n{"method":"pilot_ids"}\n{"method":"can_control","args":[1]}\n'
    }).toString().trim().split("\n").map(line=>JSON.parse(line));
    assert.equal(out[0].result.mode,"shared");
    assert.equal(out[0].result.org_id,1);
    assert.deepEqual(out[1],{result:[1]});
    assert.deepEqual(out[2],{result:true});
  }
  // TypeScript connect(url, { token }) + typed actions/builders/failures.
  run("node","typed.mts",sharedUrl,keys.two);
  // Rust Client::with_token + typed actions/edits/failures.
  native(cwd+"/compiled/debug/latent-space-sdk","--headless-shared",sharedUrl,keys.two);
  // Python Client(url) with LATENT_TOKEN and Client(url, token=...) + typed builders.
  execFileSync("/usr/bin/python3",["-c",`
import sys, typing
from latent_space import Client, Actions, Frontier, Places, Changes, Pilot, Queue, Batch, Edit
for cls in (Pilot, Queue, Batch, Edit):
    assert typing.get_type_hints(cls)
assert Actions.fly(Places.orbit(4)) == {"Fly": {"Orbit": 4}}
assert Actions.frontier(Frontier.jump(2)) == {"Frontier": {"Jump": 2}}
assert Actions.cycle("iron") == {"Gather": "iron"}
assert Changes.replace([Actions.dock]) == {"Replace": ["Dock"]}
url, tok = sys.argv[1], sys.argv[2]
with Client(url) as c:
    assert c.sync_status()["mode"] == "shared" and c.pilot_ids() == [1] and c.can_control(1)
with Client(url, token=tok) as c:
    assert c.sync_status()["org_id"] == 1 and c.org_storage("Port") == {}
    failed = c.run(1, [Actions.sell], 10000)
    assert failed["failure"] == "InsufficientCargo" and failed["paused"]
    r = c.change_queue(1, Changes.clear)
    assert not c.wait_idle(1, r["revision"], 10000)["paused"]
`,sharedUrl,keys.two],{cwd,env:{...clean,LATENT_TOKEN:keys.two},stdio:"pipe",timeout:15000});
  // Session file ignores LATENT_TOKEN; explicit token rejects file targets; /watch and bad tokens fail cleanly.
  assert.equal(inspect({...clean,LATENT_TOKEN:"invalid"},reader.path),"[0]");
  assert.throws(()=>execFileSync(bin,["--sdk",sharedUrl],{
    env:{...clean,LATENT_TOKEN:"invalid"},cwd,timeout:10000,input:'{"method":"pilot_ids"}\n',stdio:"pipe"
  }),/unauthorized/i);
  assert.throws(()=>execFileSync(bin,["--sdk",sandbox],{
    env:{...clean,LATENT_TOKEN:keys.two},cwd,timeout:10000,input:'{"method":"pilot_ids"}\n',stdio:"pipe"
  }),/shared world/i);
  assert.throws(()=>execFileSync(bin,["--sdk",sandbox.replace(/ws$/,"watch")],{
    env:{...clean,LATENT_TOKEN:keys.two},cwd,timeout:10000,input:'{"method":"pilot_ids"}\n',stdio:"pipe"
  }),/watch/i);
  const { openSession } = await import(cwd+"/session.mjs");
  await assert.rejects(openSession(reader.path,{token:keys.two}),/shared world URL/i);
  await assert.rejects(openSession(sharedUrl,{token:""}),/Invalid account token/i);
  console.log("PASS headless shared-world auth (LATENT_TOKEN + token option) and typed actions/edits/failures across JS, TS, Python and Rust");
  if (process.argv.includes("--all")) bindings(cwd,clean.XDG_DATA_HOME,reader.path,writer.path);
  for (const target of [sandbox,writer.path]) {
    native("/usr/bin/python3","-c",`
import sys
from latent_space import Client, Actions, Places, Changes
with Client(sys.argv[1]) as c:
    assert c.can_control(0)
    home = c.system(0)
    assert home["name"] == "New Sol" and home["lanes"] == c.lanes(0)
    assert any(p["fly"] == Actions.fly(Places.field) for p in home["pois"])
    assert c.route(0, home["lanes"][0]) == [0, home["lanes"][0]]
    path = c.route(0, 2499)
    assert path[0] == 0 and path[-1] == 2499
    assert all(b in c.lanes(a) for a,b in zip(path,path[1:]))
    assert c.system(2500) is None and c.route(2500,0) is None
    assert c.lanes(2500) is None and c.intel(2499) is None
    assert c.catalog()["ships"]["kestrel"]["jump_fuel"] == c.travel("kestrel")["jump_fuel"]
    try:
        c.wait_idle(0, 1000, 10)
        raise AssertionError("Expected timeout")
    except RuntimeError as error:
        assert "timed out" in str(error).lower()
    assert c.mining_trip()[0] == Actions.undock
    assert c.pilot(0) is not None
    trip = sys.argv[2] == "trip"
    before = c.sync_status()
    assert before["state"] == "fresh" and before["cursor"]
    if trip:
        assert before["mode"] == "shared" and before["org_id"] == 0
        assert c.org_storage("Port") == {} and c.personal_storage("Port",0) == {}
        assert c.book("0/Port") == c.exchange(0,"Port")
        assert c.account(0,"Port",1) is None
        assert c.order("missing") is None and c.contract("missing") is None
        assert c.depot_owner(100) is None
    else:
        assert before["mode"] == "sandbox" and before["org_id"] is None
        try:
            c.org_storage("Port")
            raise AssertionError("Sandbox does not have an Org feed")
        except RuntimeError as error:
            assert "shared world" in str(error)
    actions = c.mining_trip() if trip else [Actions.undock]
    batch = [{"pilot":0,"request_id":"lang-1","actions":actions}]
    if not trip:
        c.start_updates()
    accepted = c.queue_many(batch)
    assert c.queue_many(batch) == accepted
    if not trip:
        changed = c.wait_change(before["cursor"],5000)
        assert changed["state"] == "fresh" and changed["cursor"] != before["cursor"]
    pilot = c.wait_idle(0, accepted[0]["accepted"]["revision"], 60000)
    assert not pilot["pending"] and not pilot["paused"]
    assert pilot["docked"] == trip
    if trip:
        assert pilot["ore"] == 0 and pilot["credits"] == 2000
    else:
        assert c.intel(0)["live"]
        updates = c.wait_updates(5000)
        assert not updates["reset"] and updates["events"]
        assert c.queue(0, "lang-1", actions) == accepted[0]["accepted"]
        revision = c.inspect_queue(0)["revision"]
        edit = c.prepare_edit(0, revision, Changes.replace([Actions.dock]))
        assert c.inspect_queue(0)["entries"] == []
        reply = c.edit_queue(edit)
        assert reply["edit"] == edit
        assert c.edit_queue(edit) == reply
        try:
            c.edit_queue(dict(edit, change=Changes.clear))
            raise AssertionError("expected request conflict")
        except RuntimeError as error:
            assert "request_conflict" in str(error)
        assert c.wait_idle(0, reply["revision"], 5000)["docked"]
        assert not c.intel(0)["live"]
`,target,target===writer.path ? "trip" : "undock");
  }
  const live = spawn(bin,["--sdk",writer.path],{cwd,env:clean});
  const done = once(live,"exit");
  const replies = createInterface({input:live.stdout});
  live.stdin.write('{"method":"pilot_ids"}\n');
  assert.deepEqual(JSON.parse((await once(replies,"line"))[0]),{result:[0]});
  live.stdin.write('{"method":"wait_idle","args":[0,9999,5000]}\n');
  await grants.revoke(writer);
  assert.match(JSON.parse((await once(replies,"line"))[0]).error,/closed/i);
  live.stdin.write('{"method":"sync_status"}\n');
  assert.deepEqual(JSON.parse((await once(replies,"line"))[0]).result,
    {mode:"shared",state:"closed",org_id:null,cursor:null});
  live.stdin.end();
  assert.equal((await done)[0],0);
  assert.throws(()=>native(bin,"--sdk",writer.path),/revoked/);
  assert.throws(()=>inspect(clean, writer.path),/revoked/);
  assert.throws(()=>run("node","inspect.mts",writer.path),/revoked/);
  console.log("PASS exported TypeScript and Node-free Python and Rust, sandbox and shared permissions, retry, timeout, event wait and revocation");
} finally {
  for (const stop of clients) await stop();
  await host.stop();
  rmSync(cwd,{recursive:true,force:true});
}
