import { requestId, formatCredits, connect } from "./client.mjs";

type Action = "Undock" | "Gather" | "Dock" | "Sell" | { Fly: "Field" | "Port" };
type Pilot = { pending: number; paused: boolean; credits: number | bigint; ore: number };
type Update = { receipt?: { pilot: number; action: Action }; pilot_state: Pilot };

const actions: Action[] = ["Undock", { Fly: "Field" }, "Gather", { Fly: "Port" }, "Dock", "Sell"];
const client = await connect(process.argv[2] ?? "ws://127.0.0.1:4317/ws", (event: Update) => {
  if (event.receipt?.pilot !== 0) return;
  console.log(event.receipt.action);
  check(event.pilot_state);
});

function check(pilot: Pilot) {
  if (pilot.paused || !pilot.pending) {
    if (pilot.paused) { console.error("Queue paused"); process.exitCode = 1; }
    console.log(`${formatCredits(pilot.credits)} credits, ${pilot.ore} ore aboard`);
    client.close();
  }
}

await client.request("queue", { batch: { pilot: 0, request_id: requestId(), actions } });
check((await client.request("subscribe")).pilots[0]);
