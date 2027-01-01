import { requestId, formatCredits, connect, trip } from "./client.mjs";

const client = await connect(process.argv[2] ?? "ws://127.0.0.1:4317/ws", event => {
  if (event.receipt?.pilot !== 0) return;
  console.log(event.receipt.action);
  check(event.pilot_state);
});

function check(pilot) {
  if (!pilot.paused && pilot.pending) return;
  if (pilot.paused) { console.error("Queue paused"); process.exitCode = 1; }
  console.log(`${formatCredits(pilot.credits)} credits, ${pilot.ore} ore aboard`);
  client.close();
}

await client.request("queue", { batch: { pilot: 0, request_id: requestId(), actions: trip } });
check((await client.request("subscribe")).pilots[0]);
