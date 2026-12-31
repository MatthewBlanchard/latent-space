// Offline test of the exported practice launcher in either Linux binary.
// Use --all with the language suite's toolchains for all starter controllers.
import assert from "node:assert/strict";
import {execFileSync, spawn, spawnSync} from "node:child_process";
import {once} from "node:events";
import {existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync} from "node:fs";
import {resolve} from "node:path";
import {createInterface} from "node:readline";
import {setTimeout as sleep} from "node:timers/promises";

const exe = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const root = mkdtempSync(resolve("target/practice tests "));
const archive = root+"/latent-space-sdk.zip";
const extract = cwd => execFileSync("python3",["-m","zipfile","-e",archive,"."],{cwd});
const home = root+"/user";
const saved = home+"/latent-space/world.sqlite";
mkdirSync(home+"/latent-space",{recursive:true});
symlinkSync(exe,home+"/latent-space/sdk-v1");
writeFileSync(saved,"untouched");
const env = {
  ...process.env, XDG_DATA_HOME:home, LATENT_CLIENT:undefined, CARGO_TARGET_DIR:undefined,
  AGENTIC_DB:saved, AGENTIC_PORT:"invalid", LATENT_WS:"invalid", LATENT_TOKEN:"invalid",
  LATENT_STEAM_PUBLISHER_KEY:undefined,
};
const absent = () => {
  const result = spawnSync(exe,["--sandbox-url"],{env,cwd:root,encoding:"utf8"});
  assert.equal(result.status,1);
  assert.equal(result.stdout,"");
  assert.match(result.stderr,/Open the local sandbox/);
};
async function check(language, interrupt=false) {
  const cwd = mkdtempSync(root+"/sdk ");
  extract(cwd);
  const tmp = cwd+"/temporary";
  mkdirSync(tmp);
  if (interrupt) {
    // Keep the controller alive just until its parent disappears.
    writeFileSync(cwd+"/trips/trip.py",`
import os, time
parent = os.getppid()
open("controller.ready", "w").close()
for i in range(3000):
    if os.getppid() != parent: break
    time.sleep(.02)
`);
  }
  const proc = spawn("bash",["trip.sh",language,"--practice"],{
    cwd,env:{...env,TMPDIR:tmp},timeout:150000
  });
  const done = once(proc,"exit");
  let stdout = "", stderr = "";
  proc.stdout.on("data",chunk=>stdout+=chunk);
  proc.stderr.on("data",chunk=>stderr+=chunk);
  const lines = createInterface({input:proc.stderr});
  try {
    const [line] = await Promise.race([once(lines,"line"),done]);
    const match = /^Temporary practice viewer at (http:\/\/127\.0\.0\.1:\d+\/)$/.exec(line);
    assert.ok(match,stderr);
    const page = await fetch(match[1]);
    assert.match(await page.text(),/Download SDK/);
    if (interrupt) {
      for (const file of ["viewer/start.mjs","viewer/access.mjs"]) {
        const resource = await fetch(match[1]+file);
        assert.equal(await resource.text(),readFileSync(file,"utf8"));
      }
    }
    assert.equal(readdirSync(tmp).filter(f=>f.startsWith("latent-practice-")).length,1);
    absent();
    if (interrupt) {
      // Wait for the actual controller before killing its launcher. Starting
      // all toolchains together can delay the first HTTP fetch by seconds.
      for (let i=0; i<400 && !existsSync(cwd+"/controller.ready"); i++) await sleep(25);
      assert.ok(existsSync(cwd+"/controller.ready"));
      assert.ok(proc.kill("SIGKILL"));
    }
    const [status,signal] = await done;
    if (interrupt) assert.equal(signal,"SIGKILL");
    else {
      assert.equal(status,0,stderr);
      assert.match(stdout.trim(),/(?:^|\n)2000\s+0(?:\s+true)?$/);
      assert.doesNotMatch(stderr,/websocket:|session failed/i);
    }
    for (let i=0; i<100 && readdirSync(tmp).some(f=>f.startsWith("latent-practice-")); i++)
      await sleep(25);
    assert.equal(readdirSync(tmp).filter(f=>f.startsWith("latent-practice-")).length,0);
    await assert.rejects(fetch(match[1]+"health",{signal:AbortSignal.timeout(2000)}));
    console.log("PASS",language,interrupt?"launcher killed":"practice settlement","and cleanup");
  } finally {
    proc.kill();
    await done;
  }
}
try {
  execFileSync(exe,["--export-sdk"],{cwd:root,env});
  extract(root);
  absent();
  const names = execFileSync("bash",["trip.sh","--help"],{cwd:root,encoding:"utf8"})
    .trim().split("\n").at(-1).split(" ");
  const selected = process.argv.includes("--all") ? names : ["python"];
  const results = await Promise.allSettled([check("python",true), ...selected.map(l=>check(l))]);
  for (const r of results) if (r.status==="rejected") {
    console.error(r.reason);
    process.exitCode=1;
  }
  absent();
  assert.equal(readFileSync(saved,"utf8"),"untouched");
  assert.deepEqual(readdirSync(home+"/latent-space").sort(),["sdk-v1","viewers-v1","world.sqlite"]);
} finally { rmSync(root,{recursive:true,force:true}); }
