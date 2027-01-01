import { requestId } from "./client.mjs";
// One independent controller per Org on a fresh two-player shared world.
const frontier = (Frontier) => ({ Frontier });
async function queue(game, pilot, label, actions) {
  const [reply] = await game.queueMany([{ pilot, request_id: requestId(), actions }], {
    retryDisconnect: true,
  });
  if (!reply.accepted) throw Error(JSON.stringify(reply));
  await game.waitFor(() => {
    const state = game.pilot(pilot);
    if (state.revision < reply.accepted.revision) return false;
    if (state.paused)
      throw Error(label + " " + JSON.stringify(state.failure));
    return !state.pending;
  });
}

export async function operate(
  game,
  cycles,
  { report = console.log, alwaysMine = false, wave = 0 } = {},
) {
  await game.ready;
  const [pilot] = game.pilotIds();
  if (game.orgId > 1 || pilot !== game.orgId || game.pilotIds().length !== 1)
    throw Error("Expected a fresh two-player shared world");
  const account = () => game.account(0, "Port", pilot);
  const book = () => game.exchange(0, "Port");
  for (let round = 0; round < cycles; round++) {
    const sell = (round + game.orgId) % 2 === 0;
    const id = "partners-" + wave + "-" + round;
    // Give this round's fabricator priority over the last five units.
    const bid = book().orders.find(
      (o) => o.npc && o.buy && o.item === "ore" && o.units >= (sell ? 5 : 10),
    );
    const mine = alwaysMine || (account()?.goods.ore ?? 0) < (bid ? 10 : 5);
    // A glut can exhaust the opening order. Keep the surplus in storage
    // and fund production from earlier earnings until demand returns.
    const reserve = sell ? 200 : 400;
    if (!bid && game.pilot(pilot).credits < reserve)
      throw Error("Insufficient working capital for " + id);
    // Leave enough fuel to reach the pump after the next round trip.
    if (mine && game.pilot(pilot).fuel <= 80) {
      await queue(game, pilot, id + "-fuel", [
        "Undock",
        { Fly: "FuelDepot" },
        "Dock",
        "Refuel",
        "Undock",
        { Fly: "Port" },
        "Dock",
      ]);
    }
    const actions = mine
      ? [
          "Undock",
          { Fly: "Field" },
          "Gather",
          { Fly: "Port" },
          "Dock",
          frontier({ Unload: { item: "ore", units: 10 } }),
        ]
      : [];
    if (bid)
      actions.push(
        frontier({
          Limit: { item: "ore", units: 5, buy: false, price: bid.price },
        }),
      );
    actions.push(
      frontier("Collect"),
      frontier({ Build: "refine" }),
      frontier("WaitForIndustry"),
    );
    if (sell)
      actions.push(frontier({ Build: "parts" }), frontier("WaitForIndustry"));
    await queue(game, pilot, id, actions);
    const offer = () =>
      book().orders.find(
        (o) =>
          !o.npc &&
          !o.buy &&
          o.item === "parts" &&
          o.units === 3 &&
          o.price <= 100,
      );
    const price = sell ? 100 : (await game.waitFor(offer)).price;
    await queue(game, pilot, id + "-trade", [
      frontier({ Limit: { item: "parts", units: 3, buy: !sell, price } }),
    ]);
    if (sell) {
      await game.waitFor(() => account().credits >= 3 * price);
      await queue(game, pilot, id + "-collect", [frontier("Collect")]);
    }
    const state = game.pilot(pilot);
    report({
      round,
      pilot,
      mine,
      sell,
      oreBid: bid?.price ?? null,
      credits: state.credits,
      fuel: state.fuel,
      goods: account().goods,
    });
  }
}

// Offer only finished stock. Escrowed goods remain on the book if the
// station cannot afford them. A subsequent Collect sweeps settled proceeds.
export async function offerSurplus(game, wave = 0, platePrice = 800) {
  const pilot = game.orgId;
  const goods = game.account(0, "Port", pilot).goods;
  const actions = ["parts", "plate"]
    .filter((item) => goods[item])
    .map((item) =>
      frontier({
        Limit: {
          item,
          units: goods[item],
          price: item === "plate" ? platePrice : 80,
          buy: false,
        },
      }),
    );
  if (!actions.length) return;
  await queue(game, pilot, "partners-surplus-" + wave, actions);
}

if (import.meta.main) {
  const { fleet } = await import("./fleet.mjs");
  if (!process.env.LATENT_TOKEN) throw Error("Set LATENT_TOKEN for one player");
  const game = fleet(
    process.env.AGENTIC_WS ?? "ws://127.0.0.1:4317/ws",
    process.env.LATENT_TOKEN,
  );
  try {
    await operate(game, 4);
    await offerSurplus(game);
    console.log("Station account", game.account(0, "Port", game.orgId));
  } finally {
    game.close();
  }
}
