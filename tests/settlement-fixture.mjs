// Create a fresh mixed-workload seed for the settlements release example.
import { randomBytes } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fleet } from "../examples/fleet.mjs";
import { routes, prepare } from "./soak-plans.mjs";
import { server } from "./world.mjs";

const dir = process.argv[2];
mkdirSync(dir);
const path = join(dir, "seed.sqlite");
const keys = Array.from({ length: 101 }, () => randomBytes(24).toString("hex"));
const host = server(path, { AGENTIC_FIXTURE: JSON.stringify(keys) });
let plans, scout;
try {
  scout = fleet(await host.ready, keys[0]);
  await scout.ready;
  plans = routes(scout.galaxy, 100);
} finally {
  scout?.close();
  await host.stop();
}
prepare(path, plans, 1441);
writeFileSync(join(dir, "actions.json"), JSON.stringify(plans.map(p => p.actions)));
