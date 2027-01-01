import { testKey } from "./intent.mjs";
// Two Orgs share position updates at a gate, with independent private orders.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { fleet } from "../examples/fleet.mjs";
import { server } from "./world.mjs";

const dir = mkdtempSync("target/maneuvers-"),
  path = dir + "/world.sqlite";
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const env = { AGENTIC_FIXTURE: JSON.stringify(keys), AGENTIC_BENCH_RATE: "5" };
let host = server(path),
  a,
  b;
const intel = () => b.galaxy.systems.get(100).intelligence;
const orbit = {
  pilot: 0,
  request_id: testKey("orbit"),
  actions: [
    { Frontier: { Maneuver: { mode: "Orbit", target: 1, distance: 3000 } } },
  ],
};
async function open() {
  host = server(path, env);
  const url = await host.ready;
  const response = await fetch(
    url.replace(/^ws/, "http").replace(/ws$/, "drill"),
  );
  assert.equal(response.status, 404);
  a = fleet(url, keys[0]);
  b = fleet(url, keys[1]);
  await Promise.all([a.ready, b.ready]);
}
try {
  await host.ready;
  await host.stop();
  const db = new DatabaseSync(path);
  db.exec(
    "UPDATE pilots SET data=json_set(data,'$.org',id,'$.profile.system',100,'$.docked',json('false'))",
  );
  db.close();
  await open();
  const ack = await a.queueMany([orbit]);
  await b.waitFor(
    () =>
      intel()?.tracks?.[0]?.[0].vx !== undefined &&
      intel().tracks[0][0].vx !== 0,
    5000,
  );
  const [body, damage] = intel().tracks[0];
  assert.deepEqual(Object.keys(body).sort(), [
    "at_ms",
    "heading",
    "vx",
    "vy",
    "x",
    "y",
  ]);
  assert.equal(damage, 0);
  assert.equal(b.pilot(0), undefined);
  assert.equal(a.pilot(0).pending, 0);
  assert.equal(a.pilot(0).profile.flight.course.mode, "Orbit");
  a.close();
  b.close();
  await host.stop();
  await open();
  assert.deepEqual(await a.queueMany([orbit]), ack);
  await b.waitFor(() => intel()?.tracks?.[0]?.[0].at_ms > body.at_ms, 5000);
  assert.notEqual(intel().tracks[0][0].x, body.x);
  await a.queueMany([
    { pilot: 0, request_id: testKey("leave"), actions: [{ Fly: "Field" }] },
  ]);
  await a.waitFor(() => a.pilot(0).place === "Field", 5000);
  await b.waitFor(() => !intel()?.tracks?.[0], 5000);
  assert.equal(a.pilot(0).profile.flight, undefined);
  assert.equal(a.pilot(0).queue_cursor, 2);
  console.log(
    "PASS maneuver, public pose, private helm, restart, duplicate and departure",
  );
} finally {
  a?.close();
  b?.close();
  await host.stop();
  rmSync(dir, { recursive: true, force: true });
}
