import { server } from "./world.mjs";
import { connect } from "../examples/client.mjs";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { promisify } from "node:util";
import { execFile } from "node:child_process";
import assert from "node:assert/strict";
import { pages } from "../viewer/lists.mjs";
import { berths } from "../viewer/traffic.mjs";
import { planeCamera } from "../viewer/map.mjs";

for (const [name, size, count] of [["orders", 30, 4096], ["queue", 30, 61], ["ships", 100, 10000]]) {
  const list = pages(name, size);
  const items = Array.from({length:count}, (_, id) => id);
  const seen = [];
  for (let i = 0; i < count; i += size) {
    const page = list.read(items, "first");
    assert.equal(page.start, i + 1);
    assert.ok(page.controls.includes("of " + count));
    seen.push(...page.rows);
    list.move(1);
  }
  assert.deepEqual(seen, items);
  assert.equal(list.read(items, "first").rows.at(-1), count - 1);
  list.move(-1);
  assert.equal(list.read(items, "first").start, (Math.ceil(count / size) - 2) * size + 1);
  assert.equal(list.read(items, "second").start, 1);
  list.move(1);
  assert.deepEqual(list.read([42], "second"), {rows:[42], start:1, controls:""});
}

for (const count of [1, 2, 100, 500]) {
  const ships = Array.from({ length: count }, (_, pilot) => ({
    pilot,
    hull: ["kestrel", "burrower", "longhaul", "atlas"][pilot % 4],
  }));
  const slots = berths(ships, 1, 0.73);
  assert.deepEqual(
    slots.map((s) => s.value),
    ships,
  );
  assert.equal(
    new Set(slots.map((s) => [s.radius, s.angle].join("/"))).size,
    count,
  );
  for (const slot of slots) {
    assert.ok(slot.speed > 0 && slot.radius * slot.squash > slot.r + 9);
    assert.ok(slot.label.includes("Pilot " + slot.value.pilot));
  }
}

// A grabbed point must follow the cursor under pitch, yaw and zoom.
for (const [pitch, distance] of [
  [0.06, 3.55],
  [0.61, 3.55],
  [0.29, 3.6],
  [1.2, 3.6],
  [Math.PI / 2, Infinity],
]) {
  for (const yaw of [0, 1.31, -2.6]) {
    const origin = { x: 0.3, y: -0.2 };
    const camera = (center, radius) =>
      planeCamera(460, 360, radius, yaw, pitch, distance, center);
    const view = camera(origin, 420);
    const start = view.project(0.1, 0.15);
    const point = view.offset(start.x, start.y);
    const x = start.x + 40,
      y = start.y + 8;
    const end = camera(origin, 670).offset(x, y);
    const moved = camera(
      { x: origin.x + point.x - end.x, y: origin.y + point.y - end.y },
      670,
    );
    const p = moved.project(0.1, 0.15);
    assert.ok(Math.hypot(p.x - x, p.y - y) < 1e-8);
    const raised = view.project(0.1, 0.15, 0.015);
    const pivot = view.offset(raised.x, raised.y, 0.015);
    assert.ok(
      Math.hypot(pivot.x + origin.x - 0.1, pivot.y + origin.y - 0.15) < 1e-8,
    );
    assert.ok(Number.isFinite(view.offset(0, -1000).y));
  }
}

const dir = mkdtempSync("target/observer-"),
  host = server(dir + "/world.sqlite");
let observer;
try {
  const url = await host.ready,
    watcher = url.replace(/ws$/, "watch");
  const run = async (...args) =>
    JSON.parse(
      (
        await promisify(execFile)("./ops", args, {
          env: { ...process.env, AGENTIC_WS: url },
        })
      ).stdout,
    );
  const home = await fetch(url.replace(/^ws/, "http").replace(/ws$/, ""));
  const html = await home.text();
  assert.match(html, /viewer\/main.mjs/);
  const tabs = [...html.matchAll(/role="tab" id="(.*?)" aria-controls="(.*?)" aria-selected="(.*?)"[^>]*>(.*?)</g)];
  assert.deepEqual(tabs.map(match => match[4]), ["Map", "Market", "Battles"]);
  for (const [, button, panel, selected] of tabs) {
    assert.equal(selected, panel === "map" ? "true" : "false");
    assert.ok(html.includes(`role="tabpanel" id="${panel}" aria-labelledby="${button}"`));
  }
  for (const module of ["money", "wire", "fields", "block", "client", "galaxy"]) {
    assert.ok((await fetch(new URL("/examples/" + module + ".mjs", home.url))).ok);
  }
  for (const module of ["main", "lists", "map", "orbit", "skybox", "traffic", "start", "access"]) {
    const asset = await fetch(new URL("/viewer/" + module + ".mjs", home.url));
    assert.ok(asset.ok);
    const file = dir + "/" + module + ".mjs";
    writeFileSync(file, await asset.text());
    await promisify(execFile)(process.execPath, ["--check", file]);
  }
  const events = [];
  observer = await connect(watcher, (e) => events.push(e));
  const state = await observer.request("subscribe");
  assert.equal(state.pilots[0].pending, 0);
  const batch = { pilot: 0, request_id: "view", actions: ["Undock"] };
  const denied = (e) => e.code === "read_only";
  await assert.rejects(observer.request("queue", { batch }), denied);
  await assert.rejects(
    observer.request("queue_many", { batches: [batch] }),
    denied,
  );
  await assert.rejects(
    observer.editQueue({
      pilot: 0,
      request_id: "view",
      revision: 0,
      change: "Pause",
    }),
    denied,
  );
  assert.equal((await run("status")).cursor, state.cursor);
  const actions = JSON.stringify(["Undock", { Fly: "Field" }, "Gather"]);
  const accepted = await run("queue", "0", "demo", actions);
  assert.deepEqual(await run("queue", "0", "demo", actions), accepted);
  const q = await run("inspect", "0");
  assert.equal(q.entries.length, 3);
  await run(
    "edit",
    "0",
    "cancel",
    JSON.stringify({
      revision: q.revision,
      change: { Cancel: q.entries[1].id },
    }),
  );
  const deadline = Date.now() + 5000;
  while (!events.some((e) => e.type === "queue_edited")) {
    assert.ok(Date.now() < deadline);
    await new Promise((r) => setTimeout(r, 10));
  }
  assert.equal(events.filter((e) => e.type === "accepted").length, 1);
  assert.equal(
    events.find((e) => e.type === "queue_edited").pilot_state.pending,
    2,
  );
  observer.close();
  // The terminal is already gone. The canceled flight leaves Gather at Port.
  await new Promise((r) => setTimeout(r, 11500));
  observer = await connect(watcher, () => {});
  const recovered = await observer.request("subscribe");
  assert.equal(recovered.pilots[0].docked, false);
  assert.equal(recovered.pilots[0].paused, true);
  assert.equal(recovered.pilots[0].pending, 1);
  assert.deepEqual(await run("queue", "0", "demo", actions), accepted);
  console.log(
    "PASS browser assets, read-only enforcement, terminal submission, retry, queue edit and observer events",
  );
} finally {
  observer?.close();
  await host.stop();
  rmSync(dir, { recursive: true, force: true });
}
