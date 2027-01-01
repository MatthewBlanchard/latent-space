// One submission. The ship waits for the station to finish refining, then loads the plates.
import { requestId, formatCredits, connect } from "./client.mjs";

const client = await connect(process.argv[2] ?? "ws://127.0.0.1:4317/ws", event => {
  if (event.job?.Produce) console.log("Refinery finished", event.job.Produce.recipe);
  if (event.receipt?.pilot !== 0) return;
  const { action, outcome } = event.receipt;
  console.log(action.Frontier ?? action);
  if (outcome.Err) {
    console.error("Queue paused", outcome.Err);
    process.exitCode = 1;
    client.close();
  } else if (!event.pilot_state.pending) {
    const pilot = client.pilot(0);
    console.log(formatCredits(pilot.credits), "credits remaining. Freight aboard", pilot.profile.freight);
    client.close();
  }
});
await client.request("subscribe");
const order = {item:"ore", buy:false, price:100, units:5};
await client.queue(0, requestId(), [
  "Undock", { Fly: "Field" }, "Gather", { Fly: "Port" }, "Dock",
  { Frontier: { Unload: {item:"ore", units:10} } },
  { Frontier: { Limit: order } },
  { Frontier: "Collect" },
  { Frontier: { Build:"refine" } },
  { Frontier: "WaitForIndustry" },
  { Frontier: { Load: {item:"plate", units:2} } },
]);
