import {openSession} from "../session.mjs";

const game = await openSession(process.argv[2]);
try {
  const pilot = await game.pilot(0);
  if (!await game.can_control(0) || !pilot.docked || pilot.pending || pilot.paused)
    throw Error("Expected an idle pilot at port");
  const done = await game.run(0, await game.mining_trip(), 60000);
  if (done.paused) throw Error(JSON.stringify(done.failure));
  console.log(done.credits, done.ore);
} finally {
  game.close();
}
