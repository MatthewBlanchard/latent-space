// One bounded LZ4 block per message. No shared dictionary across Orgs or reconnects.
export function unpack(buffer, basis) {
  const input = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  if (input[0] < 2 || input[0] === 5) return input;
  if (input[0] !== 2 && input[0] !== 3 && input[0] !== 4 && !(basis && (input[0] === 10 || input[0] === 11))) throw Error("Unknown fleet block");
  const size = new DataView(input.buffer, input.byteOffset, input.byteLength).getUint32(1, true);
  if (!size || size > (input[0] === 4 ? 33554432 : 1048576)) throw Error("Invalid fleet block size");
  const output = new Uint8Array(size);
  let p = 5, q = 0;
  function length(n) {
    if (n === 15) {
      let extra;
      do {
        if (p >= input.length) throw Error("Missing LZ4 length");
        extra = input[p++];
        n += extra;
      } while (extra === 255);
    }
    return n;
  }
  while (p < input.length) {
    const token = input[p++];
    const literals = length(token >> 4);
    if (p + literals > input.length || q + literals > size) throw Error("Invalid LZ4 literals");
    output.set(input.subarray(p, p + literals), q);
    p += literals;
    q += literals;
    if (p === input.length) break;
    if (p + 2 > input.length) throw Error("Missing LZ4 offset");
    const offset = input[p] | (input[p + 1] << 8);
    p += 2;
    const end = q + 4 + length(token & 15);
    if (!offset || offset > q + (basis?.length ?? 0) || end > size) throw Error("Invalid LZ4 match");
    // An external match can continue into the current block.
    for (; q < end && q < offset; q++) output[q] = basis[basis.length + q - offset];
    // Matches can overlap, so each byte can depend on the preceding write.
    for (; q < end; q++) output[q] = output[q - offset];
  }
  if (q !== size) throw Error("Truncated fleet block");
  return output;
}
