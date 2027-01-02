// node trips/helm.mjs ws://127.0.0.1:4318/ws orbit 0 1
// Replace orbit with escort, or write your own policy in steering.mjs.
import { openSession } from "../session.mjs";
import { arrivalBody } from "../galaxy.mjs";
import { orbit, escort } from "../steering.mjs";

const [url, mode = "orbit", pilot = "0", other = "1"] = process.argv.slice(2);
const fly = mode === "orbit" ? orbit : mode === "escort" ? escort : null;
const id = Number(pilot), target = Number(other);
if (!fly || id === target) throw Error("Choose orbit or escort and two distinct pilots");
const game = await openSession(url);
try {
  const hulls = (await game.catalog()).ships;
  let last;
  await game.start_updates();
  for (;;) {
    const p = await game.pilot(id);
    if (!p || p.docked || p.paused || !await game.can_control(id)) break;
    const flight = p.profile?.flight;
    const intel = await game.intel(p.profile?.system ?? 0);
    const contact = intel?.contacts?.find(([n]) => n === target);
    if (!intel?.live || !contact || JSON.stringify(contact[1]) !== JSON.stringify(p.place)) break;
    const me = flight?.body ?? arrivalBody(id);
    if (!p.pending && !flight?.input && me.at_ms !== last) {
      const q = intel.tracks?.[target]?.[0] ?? arrivalBody(target);
      const dt = Math.max(0, me.at_ms - q.at_ms) / 1000;
      const aim = { ...q, x: q.x + q.vx * dt, y: q.y + q.vy * dt };
      const controls = fly(me, aim, hulls[p.ship]);
      await game.steer(id, controls);
      last = me.at_ms;
      console.log(last, controls);
    }
    await game.wait_updates(5000);
  }
} finally {
  game.close();
}
