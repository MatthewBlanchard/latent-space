import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";

function io() {
  const text = readFileSync("/proc/self/io", "utf8");
  return {
    written: Number(text.match(/^write_bytes: (\d+)/m)[1]),
    writeChars: Number(text.match(/^wchar: (\d+)/m)[1]),
  };
}

// Run synchronously after the restart audit and after stopping both servers.
// The private benchmark database would otherwise be deleted with WAL work pending.
export function finishCheckpoint(path) {
  const before = io();
  const cpu = process.cpuUsage();
  const start = performance.now();
  const db = new DatabaseSync(path);
  let result;
  try {
    db.exec("PRAGMA synchronous=FULL");
    assert.equal(db.prepare("PRAGMA journal_mode").get().journal_mode, "wal");
    result = db.prepare("PRAGMA wal_checkpoint(FULL)").get();
    assert.equal(result.busy, 0, "final checkpoint blocked");
    assert.ok(result.log >= 0 && result.log === result.checkpointed);
  } finally {
    db.close();
  }
  const elapsed = (performance.now() - start) / 1000;
  const used = process.cpuUsage(cpu);
  const after = io();
  return {
    frames: result.log,
    elapsed,
    cpu: (used.user + used.system) / 1e6,
    written: after.written - before.written,
    writeChars: after.writeChars - before.writeChars,
  };
}
