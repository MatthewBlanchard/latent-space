// Run after tools/package-linux.sh with Node 24 and Python 3.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { createInterface } from "node:readline";

const cwd = mkdtempSync(tmpdir() + "/astraorba-");
const exe = cwd + "/AstraOrba";
const env = { PATH: process.env.PATH, XDG_DATA_HOME: cwd, AGENTIC_PORT: "0" };
const run = (cmd, ...args) => execFileSync(cmd, args, { cwd, env, timeout: 90000 });
async function launch(test) {
  const child = spawn(exe, ["--headless"], { cwd, env });
  const done = once(child, "exit");
  try {
    const lines = createInterface({ input: child.stderr });
    const [line] = await Promise.race([once(lines, "line"), done]);
    assert.match(line, /^AstraOrba ws:/);
    await test(line.split(" ")[1]);
  } finally {
    child.kill();
    await done;
  }
}
try {
  copyFileSync((process.env.CARGO_TARGET_DIR ?? "target") + "/steam-linux/AstraOrba", exe);
  const terms = run(exe, "--license").toString();
  assert.ok(terms.includes(readFileSync("LICENSE", "utf8")));
  assert.ok(terms.includes(readFileSync("sdk/LICENSE", "utf8")));
  assert.match(terms, /AGPL-3.0-only/);
  await launch(async url => {
    const root = new URL(url.replace(/^ws:/, "http:")).origin;
    const page = await (await fetch(root)).text();
    assert.match(page, /<title>Astra Orba<\/title>/);
    assert.match(page, /href="\/astraorba-sdk\.zip"/);
    assert.match(page, /Ask an agent/);
    assert.match(page, /Download SDK/);
    const zip = await fetch(root + "/astraorba-sdk.zip");
    assert.match(zip.headers.get("content-disposition"), /attachment/);
    run(exe, "--export-sdk");
    assert.throws(() => run(exe, "--export-sdk"), /Unable to export/);
    const bytes = Buffer.from(await zip.arrayBuffer());
    assert.deepEqual(bytes, readFileSync(cwd + "/astraorba-sdk.zip"));
    writeFileSync(cwd + "/download.zip", bytes);
    run("python3", "-m", "zipfile", "-e", "download.zip", "sdk");
    for (const path of ["LICENSE", "rust/LICENSE"]) {
      assert.deepEqual(readFileSync(cwd + "/sdk/" + path), readFileSync("sdk/LICENSE"));
    }
    assert.match(readFileSync(cwd + "/sdk/rust/Cargo.toml", "utf8"), /^license = "MIT"$/m);
    assert.match(run(process.execPath, "sdk/trip.mjs", url).toString(), /20.00 credits, 0 ore aboard/);
  });
  await launch(async url => {
    const { connect } = await import(cwd + "/sdk/client.mjs");
    const observer = await connect(url.replace(/ws$/, "watch"), () => {});
    try {
      const { pilots } = await observer.request("subscribe");
      assert.equal(pilots[0].credits, 2000);
      assert.equal(pilots[0].pending, 0);
    } finally {
      observer.close();
    }
  });
  console.log("PASS isolated client, SDK export, external controller and restart");
} finally {
  rmSync(cwd, { recursive: true, force: true });
}
