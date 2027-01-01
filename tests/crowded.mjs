// Run against a release build with fleet-bench or admission-timing enabled.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { fleet } from "../examples/fleet.mjs";
import { testKey } from "./intent.mjs";
import { seed, server } from "./world.mjs";

const size = Number(process.argv[2] ?? 1000);
assert.ok(Number.isInteger(size) && size >= 100 && size <= 10000);
const last = size - 1;
const root = mkdtempSync("target/crowded-");
const path = root + "/world.sqlite";
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
let host = server(path);
try {
  await host.ready;
  await host.stop();
  seed(path, size);
  const db = new DatabaseSync(path);
  db.exec("UPDATE pilots SET data=json_set(data,'$.docked',json('false'),'$.profile.damage',7)");
  db.prepare("UPDATE pilots SET data=json_set(data,'$.place','Field') WHERE id=?").run(last);
  db.close();
  host = server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
  const url = await host.ready;
  const clients = [0, Math.floor((last - 1) / 100)].map(org => fleet(url, keys[org]));
  try {
    for (const client of clients) {
      await client.ready;
      const intel = client.galaxy.systems.get(0).intelligence;
      assert.equal(intel.count, size);
      assert.deepEqual(intel.contacts.map(([id]) => id), Array.from({ length: size }, (_, i) => i));
      assert.equal(intel.contacts[last][1], "Field");
      assert.equal(Object.keys(intel.tracks).length, size);
      assert.equal(intel.tracks[last][1], 7);
    }
    const [observer, visitor] = clients;
    const view = () => observer.galaxy.systems.get(0).intelligence;
    if (last > 100) assert.equal(observer.pilot(last - 1), undefined);
    for (const action of ["Dock", "Undock"]) {
      await visitor.queueMany([{ pilot: last - 1, request_id: testKey(action), actions: [action] }]);
      const count = action === "Dock" ? size - 1 : size;
      await observer.waitFor(() => view().count === count, 5000);
      assert.equal(view().contacts.length, count);
      assert.equal(view().contacts.at(-2)[0], count - 2);
      assert.equal(view().contacts.at(-1)[0], last);
    }
  } finally {
    for (const client of clients) client.close();
  }
} finally {
  await host.stop();
  rmSync(root, { recursive: true, force: true });
}
