// Run after tools/package-linux.sh. No shared credentials or world required.
import assert from "node:assert/strict";
import {execFileSync, spawn, spawnSync} from "node:child_process";
import {once} from "node:events";
import {DatabaseSync} from "node:sqlite";
import {mkdtempSync, readFileSync, readdirSync, rmSync} from "node:fs";
import {resolve} from "node:path";
import {createInterface} from "node:readline";

const exe = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const cwd = mkdtempSync(resolve("target/discovery "));
const env = {PATH:process.env.PATH,XDG_DATA_HOME:cwd,AGENTIC_PORT:"0"};
const options = {env,cwd,timeout:10000,encoding:"utf8"};
const discover = () => execFileSync(exe,["--sandbox-url"],options).trim();
const stops = [];
async function launch(extra) {
  const child = spawn(exe,["--headless"],{cwd,env:{...env,...extra}});
  const done = once(child,"exit");
  const stop = async () => { child.kill("SIGKILL"); await done; };
  stops.push(stop);
  const lines = createInterface({input:child.stderr});
  const [line] = await Promise.race([once(lines,"line"),done]);
  assert.match(line,/^Latent Space (ws:|session )/);
  return {stop,url:line.split(" ")[2]};
}
function unavailable(pattern) {
  for (const [cmd,args] of [[exe,["--sandbox-url"]],["bash",["trip.sh","python"]]]) {
    const result = spawnSync(cmd,args,options);
    assert.equal(result.status,1);
    assert.equal(result.stdout,"");
    assert.match(result.stderr,pattern);
  }
}
try {
  execFileSync(exe,["--export-sdk"],options);
  execFileSync("python3",["-m","zipfile","-e","latent-space-sdk.zip","."],options);
  const a = await launch({AGENTIC_DB:"a.sqlite"});
  assert.equal(discover(),a.url);
  const b = await launch({AGENTIC_DB:"b.sqlite"});
  unavailable(/Multiple viewers/);
  // With two viewers only an explicit URL can start a trip.
  const trip = execFileSync("bash",["trip.sh","python",b.url],{...options,timeout:75000});
  assert.equal(trip.trim(),"2000 0");
  for (const [name,count] of [["a",0],["b",1]]) {
    const db = new DatabaseSync(cwd+"/"+name+".sqlite",{readOnly:true});
    assert.equal(db.prepare("SELECT count(*) n FROM receipts").get().n,count);
    db.close();
  }
  await a.stop();
  assert.equal(discover(),b.url);
  const shared = await launch({LATENT_WS:"ws://127.0.0.1:1/ws",LATENT_TOKEN:"a".repeat(64)});
  unavailable(/Multiple viewers/);
  await b.stop();
  unavailable(/private tool session/);
  const dir = cwd+"/latent-space/viewers-v1";
  const markers = readdirSync(dir);
  assert.equal(markers.length,1);
  assert.deepEqual(readFileSync(dir+"/"+markers[0]),Buffer.from("LSV1\0\0"));
  await shared.stop();
  unavailable(/Open the local sandbox/);
  assert.deepEqual(readdirSync(dir),[]);
  const again = await launch({AGENTIC_DB:"a.sqlite"});
  assert.equal(discover(),again.url);
  const other = spawnSync(exe,["--sandbox-url"],{...options,env:{XDG_DATA_HOME:cwd+"/other"}});
  assert.equal(other.status,1);
  assert.equal(other.stdout,"");
  console.log("PASS live ports, multiple worlds, shared sessions, forced exits, restart and separate data homes");
} finally {
  for (const stop of stops) await stop();
  rmSync(cwd,{recursive:true,force:true});
}
