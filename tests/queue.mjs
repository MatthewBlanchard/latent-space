import { testKey } from "./intent.mjs";
// Node 24. Exercise both SDK transports against the same saved queue.
import { server } from "./world.mjs";
import { connect } from "../examples/client.mjs";
import { fleet } from "../examples/fleet.mjs";
import { randomBytes } from "node:crypto";
import {
  cpSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
  rmSync,
} from "node:fs";
import assert from "node:assert/strict";

const dir = mkdtempSync("target/queue-");
cpSync("data", dir, { recursive: true });
const ships = JSON.parse(readFileSync(dir + "/ships.json"));
for (const s of ships) {
  s.gather_ms = 100;
  s.speed = 5200;
}
writeFileSync(dir + "/ships.json", JSON.stringify(ships));
const start = (extra) =>
  server(dir + "/world.sqlite", { AGENTIC_DATA: dir, ...extra });
let running = start({ AGENTIC_BIN: "target/debug/agentic-space" }),
  client,
  other;
const timeout = setTimeout(() => {
  running.stop();
  console.error("queue test timed out");
  process.exit(1);
}, 15000);
try {
  const failure = Promise.withResolvers(),
    events = [];
  client = await connect(await running.ready, (event) => {
    events.push(event);
    if (event.receipt?.outcome.Err) failure.resolve(event);
  });
  await client.request("subscribe");
  const plan = {
    pilot: 0,
    request_id: testKey("start"),
    actions: [
      { Swap: "burrower" },
      "Undock",
      { Fly: "Field" },
      { GatherTarget: "ore" },
      "Gather",
      { Fly: "Outpost" },
      "Dock",
    ],
  };
  const ack = await client.request("queue", { batch: plan });
  const q = await client.inspectQueue(0);
  assert.equal(q.revision, ack.revision);
  const edit = {
    pilot: 0,
    revision: q.revision,
    request_id: testKey("cancel-dock"),
    change: { Cancel: 6 },
  };
  const cancelled = await client.editQueue(edit);
  assert.deepEqual(await client.editQueue(edit), cancelled);
  await assert.rejects(client.editQueue({ ...edit, change: "Clear" }), {
    code: "request_conflict",
  });
  await assert.rejects(
    client.editQueue({ ...edit, request_id: testKey("stale"), change: "Clear" }),
    { code: "stale_revision", revision: cancelled.revision },
  );
  const failed = await failure.promise;
  assert.deepEqual(failed.receipt.outcome.Err, {
    MissingModule: { required: "ore_filter" },
  });
  assert.equal(events.filter((e) => e.type === "queue_edited").length, 1);
  client.close();
  await running.stop();
  const keys = Array.from({ length: 101 }, () =>
    randomBytes(24).toString("hex"),
  );
  running = start({ AGENTIC_FIXTURE: JSON.stringify(keys) });
  const url = await running.ready,
    done = Promise.withResolvers(),
    cycles = [];
  client = fleet(url, keys[0], {
    onFrame: ({ value }) => {
      if (value?.receipt?.action === "Gather") cycles.push(value.receipt.moved);
      if (value?.state?.pending === 0) done.resolve();
    },
  });
  other = fleet(url, keys[1]);
  await Promise.all([client.ready, other.ready]);
  await assert.rejects(other.inspectQueue(0), /invalid fleet/);
  await assert.rejects(other.editQueue(edit), /invalid fleet/);
  const paused = await client.inspectQueue(0);
  assert.equal(paused.paused, true);
  assert.deepEqual(
    paused.entries.map((e) => e.id),
    [3, 4, 5],
  );
  assert.deepEqual(await client.editQueue(edit), cancelled);
  const skip = await client.editQueue({
    pilot: 0,
    request_id: testKey("recover"),
    revision: paused.revision,
    change: "Skip",
  });
  assert.equal(skip.pilot_state.paused, false);
  await done.promise;
  assert.deepEqual(cycles, [{ ore: 5 }, { prism: 1 }, { ore: 1 }]);
  assert.deepEqual(client.pilot(0).cargo, { ore: 6, prism: 1 });
  assert.equal(client.pilot(0).place, "Outpost");
  assert.equal(client.pilot(0).docked, false);
  console.log(
    "PASS cancel, stale edit, restart, isolation, skip and mixed hold",
  );
} finally {
  clearTimeout(timeout);
  client?.close();
  other?.close();
  await running.stop();
  rmSync(dir, { recursive: true, force: true });
}
