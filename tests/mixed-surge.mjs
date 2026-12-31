// Hold the TCP read side of two independent, passive SDK sessions. Leave
// controller connections unthrottled and reconnect them during the second volley.
import assert from "node:assert/strict";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { connect, createServer } from "node:net";
import { setTimeout as sleep } from "node:timers/promises";
import { fleet } from "../examples/fleet.mjs";

function queuedBytes(socket) {
  const port = (p) => p.toString(16).toUpperCase().padStart(4, "0");
  const lines = readFileSync("/proc/net/tcp", "utf8")
    .trim()
    .split("\n")
    .slice(1);
  const entry = lines
    .map((line) => line.trim().split(/\s+/))
    .find(
      ([, local, remote, state]) =>
        state === "01" &&
        local.endsWith(":" + port(socket.localPort)) &&
        remote.endsWith(":" + port(socket.remotePort)),
    );
  assert.ok(entry, "missing held TCP connection");
  return parseInt(entry[4].split(":")[1], 16) + socket.readableLength;
}
export function surge() {
  const sockets = [],
    viewers = [],
    links = [],
    ready = [],
    reconnected = [];
  const replaying = new Set();
  const guns = Promise.withResolvers();
  const results = {
    slowViewers: 2,
    viewerInbound: 0,
    viewerOutbound: 0,
    replayedShots: 0,
  };
  let proxy;
  return {
    socket(i, ws) {
      if (sockets[i]) replaying.add(i);
      sockets[i] = ws;
    },
    frame(i, frame) {
      if (frame.ready && ++ready[i] === 2) {
        replaying.delete(i);
        reconnected[i].resolve(performance.now());
      }
      if (i < 2 && frame.value?.receipt?.weapon) {
        if (replaying.has(i)) results.replayedShots++;
        guns.resolve();
      }
    },
    async prepare(url, keys, count) {
      for (let i = 0; i < count; i++) {
        ready.push(0);
        reconnected.push(Promise.withResolvers());
      }
      proxy = createServer((down) => {
        const up = connect({
          highWaterMark: 1024,
          host: "127.0.0.1",
          port: Number(new URL(url).port),
        });
        links.push({ up, down });
        up.on("error", () => down.destroy());
        down.on("error", () => up.destroy());
        down.pipe(up).pipe(down);
      });
      proxy.listen(0, "127.0.0.1");
      await once(proxy, "listening");
      for (let org = 0; org < 2; org++) {
        const relay = new URL(url);
        relay.port = proxy.address().port;
        const c = fleet(String(relay), keys[org], {
          open() {
            const ws = new WebSocket(relay);
            const send = ws.send.bind(ws);
            ws.send = (data) => {
              results.viewerInbound += data.byteLength;
              send(data);
            };
            return ws;
          },
          onWire(data) {
            results.viewerOutbound += data.byteLength;
          },
        });
        viewers.push(c);
        await c.ready;
        links[org].up.pause();
      }
    },
    async exercise() {
      const before = results.viewerOutbound;
      const hold = performance.now();
      await guns.promise;
      await sleep(2940);
      const start = performance.now();
      assert.equal(sockets.length, ready.length);
      for (const socket of sockets) socket.close();
      const times = await Promise.all(reconnected.map((r) => r.promise));
      results.reconnectMs = times.map((t) => t - start);
      // Hold until the last volley has resolved, even if dispatch was late.
      await sleep(Math.max(0, start + 6800 - performance.now()));
      assert.equal(links.length, 2);
      results.heldBytes = links.map(({ up }) => queuedBytes(up));
      assert.equal(
        results.viewerOutbound,
        before,
        "a held viewer received a frame",
      );
      assert.ok(
        results.heldBytes.every((n) => n > 0),
        JSON.stringify(results),
      );
      const resume = performance.now();
      results.holdMs = resume - hold;
      for (const { up } of links) up.resume();
      results.catchupMs = await Promise.all(
        viewers.map(async (c) => {
          await c.waitFor(() =>
            c.pilotIds().every((id) => {
              const p = c.pilot(id).profile;
              return (
                !Object.hasOwn(p, "target") &&
                (p.clones === 1 || p.damage === 75)
              );
            }),
          );
          return performance.now() - resume;
        }),
      );
    },
    check(clients, percentiles) {
      assert.ok(ready.every((n) => n === 2));
      assert.ok(
        results.replayedShots > 0,
        "disconnect missed the second volley",
      );
      for (const [org, c] of viewers.entries()) {
        assert.equal(c.pilotIds().length, 100);
        for (const id of c.pilotIds())
          assert.deepEqual(c.pilot(id), clients[org].pilot(id));
      }
      return { ...results, reconnectMs: percentiles(results.reconnectMs) };
    },
    close() {
      for (const c of viewers) c.close();
      for (const { up, down } of links) {
        up.destroy();
        down.destroy();
      }
      proxy?.close();
    },
  };
}
