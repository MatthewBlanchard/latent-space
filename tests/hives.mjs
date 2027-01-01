import { testKey } from "./intent.mjs";
// Node 24 with a fleet-bench server. The bundled seed has buried bots in
// system 104 and a dormant spore in 110. No hive state is injected.
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { fleet } from "../examples/fleet.mjs";
import { server } from "./world.mjs";

const root = mkdtempSync("target/hives-");
const path = root + "/world.sqlite";
const keys = Array.from({length:101}, () => randomBytes(24).toString("hex"));
const env = {AGENTIC_FIXTURE:JSON.stringify(keys), AGENTIC_BENCH_RATE:"20"};
let host = server(path), game;
const phases = [];
async function open() {
  host = server(path, env);
  game = fleet(await host.ready, keys[0], {
    onFrame({value}) {
      const e = value?.receipt?.encounter;
      if (e?.kind === "Bots") phases.push(e.phase);
    }
  });
  await game.ready;
}
const intel = id => game.galaxy.systems.get(id).intelligence;
const order = (pilot, request_id, actions) => game.queueMany([{pilot,request_id: testKey(request_id),actions}]);
const target = name => ({Frontier:{Target:name}});
try {
  await host.ready;
  await host.stop();
  const db = new DatabaseSync(path);
  db.exec(`UPDATE pilots SET data=json_set(data,'$.profile.system',104,'$.place','Field',
    '$.docked',json('false'),'$.profile.fitted','scanner') WHERE id=0;
    UPDATE pilots SET data=json_set(data,'$.profile.system',110,'$.place','Field',
    '$.docked',json('false')) WHERE id=1;`);
  db.close();
  await open();
  assert.equal(intel(104).hive, undefined);
  await order(0, "survey", [{Frontier:"Survey"}]);
  await game.waitFor(() => intel(104).hive?.phase === "buried", 3000);
  await order(0, "mine", [{GatherTarget:"ore"}]);
  await game.waitFor(() => intel(104).hive?.phase === "power", 5000);
  assert.deepEqual(phases, ["anomaly","power"]);
  assert.equal(game.pilot(0).profile.damage, 0);
  await order(0, "shutdown", [target("Bots")]);
  await game.waitFor(() => intel(104).hive?.phase === "cleared", 3000);
  assert.equal(intel(104).containers[0].items.circuit, 2);
  const ore = intel(110).stock.ore;
  await order(1, "wake", [{Fly:"Port"}]);
  await game.waitFor(() => intel(110).hive?.phase === "germinating", 3000);
  game.close();
  await host.stop();
  await open();
  assert.equal(intel(104).hive.phase, "cleared");
  await game.waitFor(() => intel(110).hive.biomass >= 10, 6000);
  assert.equal(intel(110).stock.ore, ore - 10);
  await game.waitFor(() => intel(110).hive.seeder > 0, 20000);
  await order(1, "intercept", [target("Seeder")]);
  await game.waitFor(() => intel(110).hive.seeder === 0 && !game.pilot(1).pending, 3000);
  assert.equal(intel(110).hive.route, null);
  console.log("PASS bot warning, survey, shutdown, spore growth across restart and Seeder intercept");
} finally {
  game?.close();
  await host.stop();
  rmSync(root, {recursive:true,force:true});
}
