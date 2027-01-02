// Exercise the actual downloadable SDK against an isolated local world.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { server } from "./world.mjs";

const cwd = mkdtempSync(resolve("target/steering-"));
const exe = resolve(process.env.AGENTIC_BIN ?? "target/release/astraorba");
const host = server(cwd + "/world.sqlite", { AGENTIC_BIN: exe });
let game;
try {
  execFileSync(exe, ["--export-sdk"], { cwd });
  execFileSync("python3", ["-m", "zipfile", "-e", "astraorba-sdk.zip", "."], { cwd });
  const { openSession } = await import(cwd + "/session.mjs");
  const { orbit, escort, steeringAction } = await import(cwd + "/steering.mjs");
  game = await openSession(await host.ready);
  await game.run(0, ["Undock"], 5000);
  await game.start_updates();
  const next = async (after = 0) => {
    for (;;) {
      const f = (await game.pilot(0)).profile?.flight;
      if (f && f.body.at_ms > after && !f.input) return f.body;
      await game.wait_updates(5000);
    }
  };
  await assert.rejects(game.steer(0, { turn: 2, thrust: 0 }), /Invalid steering/);
  const controls = { turn: -0.6, thrust: 0.85 };
  const ack = await game.steer(0, controls);
  assert.deepEqual(ack.actions, [steeringAction(controls)]);
  const a = await next();
  assert.equal(a.heading, 126000);
  assert.deepEqual([a.vx, a.vy], [-225, 309]);
  const b = await next(a.at_ms);
  assert.deepEqual([b.heading, b.vx, b.vy], [a.heading, a.vx, a.vy]);
  assert.equal(b.x, a.x + a.vx);
  assert.deepEqual(await game.asteroids(0, b.at_ms), []);
  const hull = (await game.catalog()).ships.kestrel;
  const leader = { ...b, x: b.x + 2400, vx: 100, vy: 0 };
  for (const policy of [orbit, escort]) {
    const me = (await game.pilot(0)).profile.flight.body;
    const input = policy(me, leader, hull);
    await game.steer(0, input);
    const updated = await next(me.at_ms);
    assert.equal(updated.heading, (me.heading + Math.round(input.turn * 90000) + 360000) % 360000);
  }
  console.log("PASS exported controls, single tick, drift, orbit and escort");
} finally {
  game?.close();
  await host.stop();
  rmSync(cwd, { recursive: true, force: true });
}
