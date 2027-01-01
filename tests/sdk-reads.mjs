// Linux, Node 24. Run with a release desktop,fleet-bench build.
// Compare equivalent local plans through the exported JSON Lines dispatcher.
import {execFileSync} from "node:child_process";
import {randomBytes} from "node:crypto";
import {mkdtempSync, writeFileSync, rmSync} from "node:fs";
import {resolve} from "node:path";
import {server, seed, sample} from "./world.mjs";
import assert from "node:assert/strict";

const bin = resolve(process.env.AGENTIC_BIN ?? "target/release/agentic-space");
const cwd = mkdtempSync(resolve("target/sdk-reads-"));
const db = cwd+"/world.sqlite";
const keys = Array.from({length:101}, () => randomBytes(24).toString("hex"));
let host = server(db,{AGENTIC_BIN:bin});
const clients = [];
let sends = 0;
globalThis.WebSocket = class extends WebSocket {
  send(data) { sends++; super.send(data); }
};
try {
  await host.ready;
  await host.stop();
  seed(db,10000);
  host = server(db,{AGENTIC_BIN:bin,AGENTIC_FIXTURE:JSON.stringify(keys)});
  const url = await host.ready;
  execFileSync(bin,["--export-sdk"],{cwd});
  execFileSync("python3",["-m","zipfile","-e","latent-space-sdk.zip","."],{cwd});
  const {openSession} = await import(cwd+"/session.mjs");
  const {handleLine} = await import(cwd+"/line.mjs");
  for (let i=0;i<100;i++) {
    const path = cwd+"/grant"+i;
    writeFileSync(path,JSON.stringify({url,token:keys[i],scope:{mode:"observe"}}),{mode:0o600});
    clients.push(await openSession(path));
  }
  const before = sends;
  async function measure(name, read) {
    const start = sample(host), cpu = process.cpuUsage(), latencies = [];
    let calls=0, bytes=0;
    for (const session of clients) {
      const t = performance.now();
      await read(async (method,...args) => {
        const line = await handleLine(session,JSON.stringify({method,args}));
        calls++;
        bytes+=Buffer.byteLength(line)+1;
        const {result,error} = JSON.parse(line);
        assert.equal(error,undefined);
        return result;
      });
      latencies.push(performance.now()-t);
    }
    latencies.sort((a,b)=>a-b);
    const used = process.cpuUsage(cpu), end = sample(host);
    assert.equal(sends,before);
    console.log(JSON.stringify({name,calls,bytes,wall:end.t-start.t,
      controllerCpu:(used.user+used.system)/1e6,controllerPeakMiB:process.resourceUsage().maxRSS/1024,
      serverCpu:end.user+end.sys-start.user-start.sys,serverPeakMiB:end.peakMiB,
      perOrgMs:[latencies[49],latencies[94],latencies[98]],networkRequests:sends-before}));
  }
  for (const bulk of [false,true]) await measure(bulk?"bulk":"individual",async call=>{
    const ids = await call("pilot_ids");
    assert.equal(ids.length,100);
    const pilots = bulk ? await call("pilots",ids) : await Promise.all(ids.map(id=>call("pilot",id)));
    assert.ok(pilots.every(p=>p.docked && p.ship==="kestrel"));
  });
  await measure("chart and planning",async call=>{
    const chart = await call("chart");
    assert.equal(chart.length,2500);
    const near = await call("within_jumps",0,2);
    const systems = await call("systems",near);
    assert.deepEqual(systems.map(s=>s.name),near.map(id=>chart[id].name));
    assert.equal((await call("route",0,2499)).at(-1),2499);
  });
} finally {
  for (const c of clients) c.close();
  await host.stop();
  rmSync(cwd,{recursive:true,force:true});
}
