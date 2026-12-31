import { packets } from "./history.mjs";
// Fault injection for the mixed fleet run. The intercepted reply is available
// only to the test oracle. The SDK sees a pending request until the server dies.
import assert from "node:assert/strict";
import { DatabaseSync } from "node:sqlite";
import { packetReader } from "../examples/fleet.mjs";
import { decode } from "../examples/wire.mjs";

export function recovery() {
  let lost;
  const settling = Promise.withResolvers();
  return {
    intercept(ws) {
      const inspect = packetReader();
      ws.addEventListener("message", (event) => {
        if (lost || new Uint8Array(event.data)[0] === 4) return;
        const response = inspect(event.data).find(([m]) => m.results);
        if (response) {
          lost = response[0].results;
          event.stopImmediatePropagation();
        }
      });
    },
    observe(frame) {
      if (frame.value?.receipt?.action?.Frontier?.Limit?.buy)
        settling.resolve();
    },
    async exercise(clients, batches, restart) {
      const replies = Promise.all(
        clients.map((c, i) =>
          c.queueMany(batches[i], { retryDisconnect: true }),
        ),
      );
      // Propagate any early failure before waiting for an exchange match.
      await Promise.race([
        settling.promise,
        replies.then(() => assert.fail("No reply dropped")),
      ]);
      assert.equal(lost.length, 100);
      const start = performance.now();
      await restart();
      const original = await replies;
      assert.deepEqual(original[0], lost);
      await Promise.all(clients.map((c) => c.waitFor(() => true)));
      const reconnectMs = performance.now() - start;
      await Promise.all(
        clients.map(async (c, i) => {
          assert.equal(original[i].length, 100);
          for (const [j, r] of original[i].entries()) {
            assert.equal(r.accepted.pilot, batches[i][j].pilot);
            assert.equal(r.accepted.request_id, batches[i][j].request_id);
          }
          assert.deepEqual(await c.queueMany(batches[i]), original[i]);
          await c.waitFor(() =>
            c.pilotIds().every((id) => !c.pilot(id).pending),
          );
        }),
      );
      return reconnectMs;
    },
    // A refreshed snapshot intentionally skips intermediate notifications.
    // Verify every committed result in cursor order, including after SIGKILL.
    audit(path, owner, result) {
      const db = new DatabaseSync(path, { readOnly: true });
      try {
        let cursor = 0;
        for (const row of db
          .prepare("SELECT id,span,data FROM events ORDER BY id")
          .iterate()) {
          for (const packet of packets(row)) {
            const event = decode(packet);
            assert.equal(event.cursor, ++cursor);
            if (event.type !== "result") continue;
            result(owner(event.receipt.pilot), {
              key: "pilot/" + event.receipt.pilot,
              value: { state: event.pilot_state, receipt: event.receipt },
            });
          }
          assert.equal(row.id, cursor);
        }
      } finally {
        db.close();
      }
    },
  };
}
