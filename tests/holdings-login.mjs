// Node 24, Linux. Run with an admission-timing or fleet-bench release server.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { fleet, packetReader } from "../examples/fleet.mjs";
import { encode } from "../examples/wire.mjs";
import { testKey } from "./intent.mjs";
import { routes, prepare, verifyHoldings } from "./soak-plans.mjs";
import { sample, server } from "./world.mjs";

const varied = process.argv.includes("--varied");
const storedAt = Number(process.env.STORED_AT ?? 10);
const dir = mkdtempSync("target/login-"), path = dir + "/world.sqlite";
const keys = Array.from({length:101}, () => randomBytes(24).toString("hex"));
const env = { AGENTIC_FIXTURE: JSON.stringify(keys) };
let host = server(path, env);
const clients = [];
let bytes = 0;

function measure() {
  const { user, sys, peakMiB } = sample(host);
  const status = readFileSync("/proc/" + host.pid + "/status", "utf8");
  return { cpu: user + sys, peakMiB, rssMiB: Number(status.match(/VmRSS:\s+(\d+)/)[1])/1024 };
}

// A separate connection can present an older cursor after a real trade.
async function readOrg(url, hello) {
  const ws = new WebSocket(url);
  ws.binaryType = "arraybuffer";
  const read = packetReader(), frames = [];
  const done = Promise.withResolvers();
  const timeout = setTimeout(() => done.reject(Error("login timeout")), 10000);
  ws.onopen = () => ws.send(encode({ token: keys[0], ...hello }));
  ws.onclose = () => done.reject(Error("login closed"));
  ws.onmessage = ({data}) => {
    if (new Uint8Array(data)[0] === 4) return;
    for (const [frame] of read(data)) {
      if (frame.feed === "org") frames.push(frame);
      if (frame.ready) done.resolve(frames);
    }
  };
  try { return await done.promise; }
  finally { clearTimeout(timeout); ws.close(); }
}

try {
  const scout = fleet(await host.ready, keys[0]);
  await scout.ready;
  const plans = routes(scout.galaxy, 100);
  scout.close();
  await host.stop();
  prepare(path, plans, 1, storedAt, varied);
  const start = performance.now();
  host = server(path, env);
  const url = await host.ready;
  const idle = measure(), bootMs = performance.now() - start;
  for (let org = 0; org < 100; org++) {
    clients.push(fleet(url, keys[org], {
      onWire(data) { bytes += data.byteLength; },
      onFrame({snapshot, feed}) {
        if (feed === "org" && snapshot) {
          for (const key of Object.keys(snapshot)) {
            if (key.startsWith("account/")) assert.equal(Math.floor(Number(key.split("/").at(-1))/100), org);
          }
        }
      },
    }));
  }
  await Promise.all(clients.map(c => c.ready));
  const openMs = performance.now() - start, connected = measure(), loginBytes = bytes;
  verifyHoldings(clients, plans, storedAt, varied);
  const [legacy] = await readOrg(url, {});
  const [grouped] = await readOrg(url, {account_groups:true});
  assert.deepEqual(grouped, legacy);
  const client = clients[0];
  const [generation, , pub, org] = client.syncStatus().cursor.split("/");
  await client.queueMany([{pilot:0, request_id:testKey("withdraw"), actions:[
    {Frontier:{Load:{item:"ore", units:1}}},
  ]}]);
  await client.waitFor(() => client.account(0,"Port",0).goods.ore === 39, 5000);
  const replay = await readOrg(url, {generation, org:Number(org), public:Number(pub), account_groups:true});
  assert.ok(replay.every(frame => !frame.snapshot));
  const key = "account/0/Port/0";
  assert.deepEqual(replay.findLast(frame => frame.key === key)?.value, client.account(0,"Port",0));
  const [fresh] = await readOrg(url, {account_groups:true});
  assert.deepEqual(fresh.snapshot[key], client.account(0,"Port",0));
  console.log(JSON.stringify({storedAt, varied, bootMs, idle, openMs, connected, bytes:loginBytes, replay:replay.length}));
} finally {
  for (const c of clients) c.close();
  await host.stop();
  rmSync(dir, {recursive:true, force:true});
}
