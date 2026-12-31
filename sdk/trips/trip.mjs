import {openSession} from "../session.mjs";

const game = await openSession(process.argv[2]);
const call = (method, ...args) => game.call(method, args);
try {
  const pilot = await call("pilot", 0);
  if (!await call("can_control", 0) || !pilot.docked || pilot.pending || pilot.paused)
    throw Error("Expected an idle pilot at port");
  const batch = await call("prepare_batch", 0, await call("mining_trip"));
  const [reply] = await call("queue_many", [batch]);
  if (!reply.accepted) throw Error(JSON.stringify(reply));
  const done = await call("wait_idle", 0, reply.accepted.revision, 60000);
  if (done.paused) throw Error(JSON.stringify(done.failure));
  console.log(done.credits, done.ore);
} finally {
  game.close();
}
