// Market v1. Each record carries its own item dictionary and replay version.
const decoder = new TextDecoder("utf-8", { fatal: true });
export function* markets(buffer) {
  const bytes = new Uint8Array(buffer);
  let pos = 0;
  function number() {
    let value = 0;
    for (let factor = 1; factor <= Number.MAX_SAFE_INTEGER; factor *= 128) {
      if (pos >= bytes.length) break;
      const b = bytes[pos++];
      value += (b & 127) * factor;
      if (b < 128 && Number.isSafeInteger(value)) return value;
    }
    throw Error("Invalid market integer");
  }
  function text() {
    const length = number();
    if (length > bytes.length - pos) throw Error("Truncated market string");
    const start = pos;
    pos += length;
    return decoder.decode(bytes.subarray(start, pos));
  }
  while (pos < bytes.length) {
    const start = pos;
    const full = bytes[pos++];
    if (full > 1) throw Error("Invalid market record");
    const version = number(), key = text(), items = [];
    function item() {
      const id = number();
      if (id > items.length) throw Error("Unknown market item");
      if (id) return items[id - 1];
      const name = text();
      items.push(name);
      return name;
    }
    const orders = [], history = [];
    for (let n = number(); n > 0; n--) {
      const flags = bytes[pos++], id = number();
      if (!flags && !full) {
        orders.push([id]);
        continue;
      }
      if (!(flags & 1) || flags > 7) throw Error("Invalid order flags");
      const name = item(), price = number(), units = number();
      const buy = !!(flags & 2), npc = !!(flags & 4);
      orders.push(full ? { id, item:name, buy, price, units, npc }
                       : [id, name, buy, price, units, npc]);
    }
    for (let n = number(); n > 0; n--) {
      const at = number(), name = item(), price = number(), units = number();
      history.push(full ? { at, item:name, price, units } : [at, name, price, units]);
    }
    const value = full ? { orders, history } : { changes:orders, trades:history };
    yield [{feed:"public", version, key, value}, bytes.subarray(start, pos)];
  }
}
