// Linux, Node 24. Run after cargo build --release. All clients run outside the server.
import { DatabaseSync } from "node:sqlite";
import { spawn, execFileSync } from "node:child_process";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";

import assert from "node:assert/strict";

const ticks = Number(execFileSync("getconf", ["CLK_TCK"]));
const clock = () => performance.now() / 1000;
export function server(path, extra = {}) {
  const proc = spawn(
    extra.AGENTIC_BIN ?? process.env.AGENTIC_BIN ?? "target/release/agentic-space",
    ["serve"],
    {
      env: { ...process.env, AGENTIC_PORT: "0", ...extra, AGENTIC_DB: path },
    },
  );
  const done = once(proc, "exit");
  const lines = createInterface({ input: proc.stderr });
  lines.on("line", (line) => {
    if (!line.startsWith("Latent Space")) console.error(line);
  });
  const ready = Promise.race([once(lines, "line"), done]).then(([line]) => {
    assert.match(line, /^Latent Space ws:/);
    return line.split(" ")[2];
  });
  return {
    ready,
    pid: proc.pid,
    stop: async (signal = "SIGTERM") => {
      proc.kill(signal);
      await done;
    },
  };
}
export function seed(path, count) {
  const db = new DatabaseSync(path);
  const catalog = JSON.parse(
    db.prepare("SELECT catalog FROM definitions").get().catalog,
  );
  catalog.items.ore.field_stock = catalog.items.ore.depot_demand = count * 10;
  const yard = catalog.stations?.facilities?.find((f) => f.id === "repair_yard");
  if (yard) yard.funded_cycles = count;
  const manager = catalog.stations?.managers?.find((m) => m.station === "NewSol");
  if (manager) {
    manager.bids.ore.target = count * 10;
    manager.credits = count * 2000;
  }
  db.exec("BEGIN");
  db.prepare("UPDATE definitions SET catalog=?").run(JSON.stringify(catalog));
  db.prepare("UPDATE materials SET field=? WHERE item='ore'").run(count * 10);
  const insert = db.prepare(
    "INSERT INTO pilots(id,data) SELECT ?,data FROM pilots WHERE id=0",
  );
  for (let i = 2; i < count; i++) insert.run(i);
  db.exec("UPDATE pilots SET data=json_set(data, '$.org', id / 100)");
  db.exec("COMMIT");
  db.close();
}
export function sample(running) {
  const stat = readFileSync("/proc/" + running.pid + "/stat", "utf8").split(
    " ",
  );
  const status = readFileSync("/proc/" + running.pid + "/status", "utf8");
  return {
    t: clock(),
    user: Number(stat[13]) / ticks,
    sys: Number(stat[14]) / ticks,
    peakMiB: Number(status.match(/VmHWM:\s+(\d+)/)[1]) / 1024,
  };
}
