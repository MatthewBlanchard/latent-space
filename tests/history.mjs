// Read the persisted replay bytes independently of the server during crash audits.
import assert from "node:assert/strict";
import { zstdDecompressSync } from "node:zlib";

export function* packets({ span, data }) {
  if (span === 1) {
    yield data;
    return;
  }
  assert.ok(span >= 2 && span <= 64);
  const bytes = zstdDecompressSync(data, { maxOutputLength: 65536 });
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  for (let i = 0; i < span; i++) {
    const size = view.getUint32(at, true);
    at += 4;
    assert.ok(size > 0 && at + size <= bytes.length);
    yield bytes.subarray(at, at + size);
    at += size;
  }
  assert.equal(at, bytes.length);
}
