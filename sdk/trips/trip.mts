import {connect} from "../client.mts";

type Pilot = {docked: boolean, pending: number, paused: boolean, credits: number, ore: number};
const game = await connect(process.argv[2]);
try {
  const pilot = await game.pilot(0) as Pilot;
  if (!await game.can_control(0) || !pilot.docked || pilot.pending || pilot.paused)
    throw Error("Expected an idle pilot at port");
  const actions = await game.mining_trip() as unknown[];
  const batch = await game.prepare_batch(0, actions);
  const [reply] = await game.queue_many([batch]) as {accepted?: {revision: number}}[];
  if (!reply.accepted) throw Error(JSON.stringify(reply));
  const done = await game.wait_idle(0, reply.accepted.revision, 60000) as Pilot;
  if (done.paused) throw Error("Trip interrupted");
  console.log(done.credits, done.ore);
} finally {
  game.close();
}
