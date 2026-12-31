// Run after tools/package-linux.sh with the toolchains in viewer/sdk.md.
// Pass language names to check a subset. Each example gets a new world.
import assert from "node:assert/strict";
import {execFile, execFileSync, spawn} from "node:child_process";
import {once} from "node:events";
import {mkdtempSync, readFileSync, rmSync} from "node:fs";
import {resolve} from "node:path";
import {createInterface} from "node:readline";
import {promisify} from "node:util";
import {connect} from "../examples/client.mjs";

const run = promisify(execFile);
const exe = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const root = mkdtempSync(resolve("target/first trip "));
const extract = cwd => execFileSync("python3", ["-m","zipfile","-e",root+"/latent-space-sdk.zip","."], {cwd});

async function viewer(cwd, test) {
  const child = spawn(exe,["--headless"],{cwd,env:{XDG_DATA_HOME:cwd,AGENTIC_PORT:"0"}});
  const done = once(child,"exit");
  try {
    const lines = createInterface({input:child.stderr});
    const [line] = await Promise.race([once(lines,"line"),done]);
    assert.match(line,/^Latent Space ws:/);
    await test(line.split(" ")[2]);
  } finally {
    child.kill();
    await done;
  }
}

async function verify(language) {
  const cwd = mkdtempSync(root+"/sandbox ");
  extract(cwd);
  const env = {...process.env,XDG_DATA_HOME:cwd,LATENT_CLIENT:undefined,CARGO_TARGET_DIR:undefined};
  await viewer(cwd,async url => {
    assert.equal(execFileSync(exe,["--sandbox-url"],{cwd,env,encoding:"utf8"}).trim(),url);
    const {stdout} = await run("bash",["trip.sh",language],{cwd,env,timeout:150000});
    assert.match(stdout.trim(),/(?:^|\n)2000\s+0(?:\s+true)?$/);
  });
  await viewer(cwd,async url => {
    const observer = await connect(url.replace(/ws$/,"watch"),()=>{});
    try {
      const {pilots} = await observer.request("subscribe");
      const p = pilots[0];
      assert.equal(p.credits,2000);
      assert.equal(p.ore,0);
      assert.equal(p.pending,0);
      assert.equal(p.paused,false);
      assert.equal(p.docked,true);
    } finally { observer.close(); }
  });
  console.log("PASS",language,"trip and restart");
}

try {
  execFileSync(exe,["--export-sdk"],{cwd:root});
  extract(root);
  const catalog = JSON.parse(readFileSync(root+"/languages.json"));
  const languages = Object.keys(catalog).filter(name => catalog[name].tier === "first-class");
  assert.deepEqual(languages.toSorted(),["C#","Go","JavaScript","Python","Rust","TypeScript"]);
  await assert.rejects(run("bash",["trip.sh","java","--practice"],{cwd:root}), {code:2});
  const starters = JSON.parse(readFileSync(root+"/starters.json"));
  assert.deepEqual(Object.keys(starters).sort(),languages.toSorted());
  for (const [language,starter] of Object.entries(starters)) {
    const token = language.toLowerCase();
    assert.ok(readFileSync(root+"/"+starter.source,"utf8").length);
    assert.deepEqual(starter.sandbox,["bash","trip.sh",token]);
    assert.deepEqual(starter.practice,[...starter.sandbox,"--practice"]);
  }
  const help = execFileSync("bash",["trip.sh","--help"],{cwd:root,encoding:"utf8"});
  const names = help.trim().split("\n").at(-1).split(" ");
  assert.deepEqual(names.toSorted(),languages.map(l=>l.toLowerCase()).sort());
  for (const target of ["/proc/1/fd/1","ws://127.0.0.1:4317/watch","ws://example.com/ws"]) {
    await assert.rejects(run("bash",["trip.sh","python",target],{cwd:root}), {code:2});
  }
  const selected = process.argv.length > 2 ? process.argv.slice(2) : names;
  const results = await Promise.allSettled(selected.map(verify));
  for (const [i,r] of results.entries()) {
    if (r.status === "rejected") {
      console.error("FAIL",selected[i],r.reason);
      process.exitCode = 1;
    }
  }
} finally { rmSync(root,{recursive:true,force:true}); }
