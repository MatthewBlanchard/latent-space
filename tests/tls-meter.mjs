// Count only the benchmark TLS listener's server sockets. Linux TCP_INFO
// includes retransmitted payload and reports outgoing segments (including ACKs).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { connect } from "node:net";
import { createServer } from "node:tls";

import { Worker, parentPort, workerData } from "node:worker_threads";

async function listen(url) {
  const upstream = new URL(url);
  assert.equal(upstream.hostname, "127.0.0.1");
  const relay = createServer({
    cert: readFileSync(process.env.NODE_EXTRA_CA_CERTS),
    key: readFileSync(process.env.SOAK_TLS_KEY),
    minVersion: "TLSv1.3",
  }, client => {
    const backend = connect(Number(upstream.port), upstream.hostname);
    // Match the game server and avoid delayed ACK stalls on short replies.
    client.setNoDelay(true);
    backend.setNoDelay(true);
    client.on("error", () => backend.destroy());
    backend.on("error", () => client.destroy());
    client.on("close", () => backend.destroy());
    backend.on("close", () => client.destroy());
    client.pipe(backend).pipe(client);
  });
  relay.listen(0, "127.0.0.1");
  await once(relay, "listening");
  const port = relay.address().port;
  return { port, close: () => relay.close() };
}

if (workerData?.soakRelay) {
  const { port } = await listen(workerData.soakRelay);
  parentPort.postMessage(port);
}

export async function tlsMeter(url, count) {
  // Optionally separate the proxy from the event loop driving all 100 SDKs.
  let listener;
  if (process.env.SOAK_TLS_WORKER === "1") {
    const worker = new Worker(new URL(import.meta.url), { workerData: { soakRelay: url } });
    const [port] = await once(worker, "message");
    listener = { port, close: () => worker.terminate() };
  } else {
    listener = await listen(url);
  }
  const { port } = listener;
  function sample() {
    const stats = execFileSync("ss", ["-tinH4", "sport", "=", ":" + port], {encoding:"utf8"});
    function total(name) {
      const fields = [...stats.matchAll(new RegExp("\\b" + name + ":(\\d+)", "g"))];
      assert.equal(fields.length, count, "Missing TCP counter " + name);
      return fields.reduce((sum, m) => sum + Number(m[1]), 0);
    }
    return { bytes: total("bytes_sent"), segments: total("segs_out") };
  }
  return {
    url: "wss://127.0.0.1:" + port + new URL(url).pathname,
    sample,
    close: listener.close,
  };
}
