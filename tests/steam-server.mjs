// Offline packaging checks. No valid ticket, publisher key or remote requests.
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, existsSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import assert from "node:assert/strict";
import { server } from "./world.mjs";
import { fleet } from "../examples/fleet.mjs";
import { encode,decode } from "../examples/wire.mjs";
import { once } from "node:events";

const bin = process.env.AGENTIC_BIN ?? "target/steam-server/astraorba-server";
const local = "target/steam-linux/AstraOrba";
const dir = mkdtempSync("target/steam-login-");
const db = dir + "/steam.sqlite";
function run(exe, path, args, key) {
  const env = { AGENTIC_DB:path, AGENTIC_PORT:"0" };
  if (key) env.LATENT_STEAM_PUBLISHER_KEY=key;
  const result = spawnSync(exe,args,{ env,encoding:"utf8",timeout:4000 });
  assert.ifError(result.error);
  return result;
}
let host;
try {
  assert.notEqual(run(bin,db,["create-steam","0","2"]).status,0);
  assert.equal(run(bin,db,["create-steam","123","2"]).status,0);
  assert.notEqual(run(bin,db,["create-steam","456","2"]).status,0);
  assert.notEqual(run(bin,db,["serve"]).status,0);
  assert.notEqual(run(bin,db,["rotate-key","someone"]).status,0);
  assert.notEqual(run(local,db,["serve"]).status,0);
  assert.notEqual(run(local,db,["--headless"]).status,0);
  const wrong = dir+"/other.sqlite";
  assert.notEqual(run(bin,wrong,["serve"],"fixture").status,0);
  assert.equal(existsSync(wrong),false);
  assert.equal(run(bin,wrong,["create-shared","alice"]).status,0);
  assert.notEqual(run(bin,wrong,["serve"],"fixture").status,0);
  host = server(db, { AGENTIC_BIN:bin, LATENT_STEAM_PUBLISHER_KEY:"fixture" });
  const url = await host.ready;
  await assert.rejects(fleet(url,"alice").ready,/unauthorized/);
  for (const msg of [{steamid:"76561198000000001"}, {appid:456, steam_ticket:"ab"}, {appid:123, steam_ticket:"xyz"}]) {
    const ws = new WebSocket(url);
    ws.binaryType="arraybuffer";
    await once(ws,"open");
    ws.send(encode(msg));
    const [frame] = await once(ws,"message");
    assert.deepEqual(decode(frame.data), {error:"unauthorized"});
    ws.close();
  }
  const store = new DatabaseSync(db, {readOnly:true});
  assert.equal(store.prepare("SELECT count(steamid) n FROM steam_players").get().n,0);
  assert.equal(store.prepare("SELECT id FROM steam_app").get().id,123);
  store.close();
  console.log("PASS Steam save isolation, missing key, wrong save, spoofed IDs, malformed tickets and wrong AppID");
} finally {
  if (host) await host.stop();
  rmSync(dir,{recursive:true,force:true});
}
