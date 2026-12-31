import { reader } from "../examples/wire.mjs";

// Count each WebSocket payload once, after compression. SDK delivery is
// synchronous inside a packet. Only compressed batches have no exact per-record split.
function kind(frame) {
  if (frame.snapshot) return frame.feed + "Snapshot";
  if (!frame.feed) return frame.ready ? "ready" : "reply";
  const prefix = frame.key.split("/", 1)[0];
  return frame.feed + "/" + prefix;
}

export function bandwidth() {
  let bytes = {}, records = {}, size = 0, group, batch;
  function flush() {
    if (batch && !batch.done()) throw Error("Missing batch records");
    if (size) bytes[group] = (bytes[group] ?? 0) + size;
    batch = undefined;
    size = 0;
    group = undefined;
  }
  return {
    packet(data) {
      flush();
      size = data.byteLength;
      const tag = new Uint8Array(data)[0];
      if (tag === 4) group = "chart";
      if (tag === 6) {
        batch = reader(data);
        batch.byte();
        group = "batchFraming";
      }
    },
    frame(frame) {
      const type = kind(frame);
      records[type] = (records[type] ?? 0) + 1;
      if (batch) {
        const length = batch.length();
        batch.take(length);
        bytes[type] = (bytes[type] ?? 0) + length;
        size -= length;
        return;
      }
      group = !group || group === type ? type : "mixed/" + frame.feed;
    },
    take(expected) {
      flush();
      const total = Object.values(bytes).reduce((a, b) => a + b, 0);
      if (total !== expected) throw Error(`Accounted ${total} of ${expected} bytes`);
      const result = { bytes, records };
      bytes = {};
      records = {};
      return result;
    },
  };
}
