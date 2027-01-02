// One independent controller per Org on a fresh two-player shared world.
const frontier = (Frontier) => ({ Frontier });
async function queue(game, pilot, request_id, actions) {
  const [reply] = await game.queueMany([{ pilot, request_id, actions }], {
    retryDisconnect: true,
  });
  if (!reply.accepted) throw Error(JSON.stringify(reply));
  await game.waitFor(() => {
    const state = game.pilot(pilot);
    if (state.revision < reply.accepted.revision) return false;
    if (state.paused)
      throw Error(request_id + " " + JSON.stringify(state.failure));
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
    // Liquidate only enough spare plates to cover the next production
    // round. Leave a construction reserve even during a cash shortage.
    const cash = game.pilot(pilot).credits;
    const target = sell ? 300 : 1800;
    if (cash < target && account()?.goods.plate > 2) {
      const units = Math.min(
        account().goods.plate - 2,
        Math.ceil((target - cash) / 300),
      );
      await queue(game, pilot, id + "-capital", [
        frontier({ Limit: { item: "plate", units, price: 300, buy: false } }),
      ]);
      await game.waitFor(() => account().orders.length === 0);
      await queue(game, pilot, id + "-sweep", [frontier("Collect")]);
      report({ liquidated: units, pilot });
    }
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
    // The buyer commits funds first. A standing ask could otherwise be
    // taken by the station while the other pilot is still in flight.
    const partnerBid = () =>
      book().orders.find(
        (o) => !o.npc && o.buy && o.item === "parts" && o.units === 3,
      );
    const price = sell
      ? (await game.waitFor(partnerBid)).price
      : Math.max(
          100,
          ...book()
            .orders.filter((o) => o.buy && o.item === "parts")
            .map((o) => Math.ceil(o.price * 1.25)),
        );
    await queue(game, pilot, id + "-trade", [
      frontier({ Limit: { item: "parts", units: 3, buy: !sell, price } }),
    ]);
    if (!sell) await game.waitFor(() => !partnerBid());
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
export async function offerSurplus(
  game,
  wave = 0,
  platePrice = 800,
  reserve = { parts: 2, plate: 1 },
) {
  const pilot = game.orgId;
  const goods = game.account(0, "Port", pilot).goods;
  const actions = ["parts", "plate"]
    .filter((item) => goods[item] > reserve[item])
    .map((item) =>
      frontier({
        Limit: {
          item,
          units: goods[item] - reserve[item],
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
