// Node 24, release fleet-bench. Age only the intent, never the server clock.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as sleep } from "node:timers/promises";
import { server, seed } from "./world.mjs";
import { fleet } from "../examples/fleet.mjs";
import { connect, requestId } from "../examples/client.mjs";

const dir = mkdtempSync("target/receipt-expiry-");
const path = dir + "/world.sqlite";
const keys = Array.from({length:101}, () => randomBytes(24).toString("hex"));
const start = () => server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
let host = start(), client;
try {
  client = fleet(await host.ready, keys[0]);
  await client.ready;
  const first = Date.now();
  const stamp = (first - 897000).toString(16).padStart(12,"0");
  const order = { pilot:0, request_id:stamp+":order", actions:["Undock",{Fly:"Field"}] };
  const [reply] = await client.queueMany([order]);
  assert.ok(reply.accepted);
  const edit = { pilot:0, revision:reply.accepted.revision, change:"Pause", request_id:stamp+":pause" };
  const paused = await client.editQueue(edit);
  assert.deepEqual((await client.queueMany([order]))[0], reply);
  assert.deepEqual(await client.editQueue(edit), paused);
  await sleep(Math.max(0, first+4500-Date.now()));
  const db = new DatabaseSync(path, {readOnly:true});
  assert.equal(db.prepare("SELECT count(*) n FROM receipts").get().n,0);
  db.close();
  client.close();
  await host.stop();
  host = start();
  client = fleet(await host.ready, keys[0]);
  await client.ready;
  const before = await client.inspectQueue(0);
  const cursor = client.syncStatus().cursor;
  const next = {pilot:1, request_id:requestId(), actions:["Undock"]};
  const answers = await client.queueMany([order,next],{retryDisconnect:true});
  assert.deepEqual(answers[0],{invalid:"receipt_expired"});
  assert.ok(answers[1].accepted);
  assert.ok(client.fresh);
  assert.notEqual(client.syncStatus().cursor,cursor);
  await assert.rejects(client.editQueue(edit),{code:"receipt_expired"});
  assert.ok(client.fresh);
  assert.deepEqual(await client.inspectQueue(0),before);
  assert.deepEqual((await client.queueMany([next]))[0],answers[1]);
  assert.deepEqual((await client.queueMany([{...order,request_id:"untimed"}]))[0], {invalid:"invalid_request_id"});
  client.close();
  await host.stop();
  host = server(dir+"/sandbox.sqlite");
  client = await connect(await host.ready,()=>{});
  await client.request("subscribe");
  await assert.rejects(client.queue(0,order.request_id,order.actions),{code:"receipt_expired"});
  await assert.rejects(client.editQueue(edit),{code:"receipt_expired"});
  assert.equal(client.pilot(0).pending,0);
  console.log("PASS expiry, mixed retries, fresh snapshots, cleanup and restart");
} finally {
  client?.close();
  await host.stop();
  rmSync(dir,{recursive:true,force:true});
}

// Expire a complete synchronized wave while the pilots are still in flight.
const root = mkdtempSync("target/receipt-wave-");
const world = root + "/world.sqlite";
const clients = [];
host = server(world);
try {
  await host.ready;
  await host.stop();
  seed(world, 10000);
  host = server(world, { AGENTIC_FIXTURE: JSON.stringify(keys) });
  const url = await host.ready;
  for (const key of keys.slice(0, 100)) clients.push(fleet(url, key));
  await Promise.all(clients.map(c => c.ready));
  const deadline = Date.now() + 5000;
  const id = (deadline - 900000).toString(16).padStart(12, "0") + ":wave";
  const wave = clients.map((_, org) => Array.from({length:100}, (_, i) => ({
    pilot: 100 * org + i,
    request_id: id,
    actions: ["Undock", {Fly:"Field"}, {Fly:"Port"}, "Dock"],
  })));
  const replies = await Promise.all(clients.map((c, org) => c.queueMany(wave[org])));
  assert.equal(replies.flat().filter(r => r.accepted).length, 10000);
  const audit = new DatabaseSync(world, {readOnly:true});
  try {
    const count = audit.prepare("SELECT count(*) n FROM receipts");
    // A burst can be acknowledged from the durable log before indexing finishes.
    while (count.get().n < 10000 && Date.now() < deadline) await sleep(20);
    assert.equal(count.get().n, 10000);
    const aliases = audit.prepare("SELECT count(*) n FROM receipt_keys");
    assert.equal(aliases.get().n, 1);
    await sleep(Math.max(0, deadline - Date.now()));
    while (count.get().n && Date.now() < deadline + 5000) await sleep(50);
    assert.equal(count.get().n, 0);
    assert.equal(aliases.get().n, 0);
    assert.equal(audit.prepare("SELECT count(*) n FROM queue_batches").get().n, 10000);
    assert.deepEqual(audit.prepare("PRAGMA foreign_key_check").all(), []);
    const elapsed = Date.now() - deadline;
    const retry = await clients[0].queueMany(wave[0]);
    assert.equal(retry.filter(r => r.invalid === "receipt_expired").length, 100);
    console.log("PASS 10,000 expired receipts with live queues, cleanup lag ms", elapsed);
  } finally {
    audit.close();
  }
} finally {
  for (const c of clients) c.close();
  await host.stop();
  rmSync(root, {recursive:true, force:true});
}
