import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";
import { finishCheckpoint } from "./soak-checkpoint.mjs";

test("report outstanding WAL work and refuse a partial checkpoint", () => {
  const dir = mkdtempSync(join(tmpdir(), "checkpoint-"));
  const path = join(dir, "world.sqlite");
  const writer = new DatabaseSync(path);
  const reader = new DatabaseSync(path);
  try {
    writer.exec("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE t(x)");
    reader.exec("BEGIN; SELECT * FROM t");
    writer.exec("INSERT INTO t VALUES(zeroblob(64000))");
    assert.throws(() => finishCheckpoint(path), /final checkpoint blocked/);
    reader.exec("ROLLBACK");
    const result = finishCheckpoint(path);
    assert.ok(result.frames > 0);
    assert.ok(result.writeChars >= 64000);
    assert.ok(result.written >= 0 && result.cpu >= 0 && result.elapsed >= 0);
    assert.equal(reader.prepare("SELECT length(x) AS n FROM t").get().n, 64000);
    const { log, checkpointed } = writer.prepare("PRAGMA wal_checkpoint(NOOP)").get();
    assert.equal(log, checkpointed);
  } finally {
    reader.close();
    writer.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
