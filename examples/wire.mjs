// Gameplay v1. Command encoding and lossless streaming packet inspection.
import { fields } from "./fields.mjs";
const ids = new Map(fields.map((s, i) => [s, i + 1]));
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const max = (1n << 64n) - 1n;

export function encode(value) {
  const bytes = [5];
  // Adjacent pilots can share the same action list within one submission.
  let lastPlan, planStart, planEnd;
  function number(n) {
    if (typeof n === "bigint") {
      while (n >= 128n) {
        bytes.push(Number(n & 127n) | 128);
        n >>= 7n;
      }
      bytes.push(Number(n));
      return;
    }
    while (n >= 128) {
      bytes.push((n & 127) | 128);
      n = Math.floor(n / 128);
    }
    bytes.push(n);
  }
  function string(s) {
    // Most commands are short ASCII identifiers. Avoid a temporary
    // Uint8Array per field when admitting a whole fleet.
    if (s.length < 128 && !/[^\x00-\x7f]/.test(s)) {
      bytes.push(s.length);
      for (let i=0; i<s.length; i++) bytes.push(s.charCodeAt(i));
      return;
    }
    const b = encoder.encode(s);
    number(b.length);
    for (const x of b) bytes.push(x);
  }
  function write(v, depth) {
    if (depth > 64) throw Error("Packet nesting limit");
    if (v === null) bytes.push(0);
    else if (typeof v === "boolean") bytes.push(v ? 2 : 1);
    else if (typeof v === "number" && !Number.isInteger(v)) {
      if (!Number.isFinite(v)) throw RangeError("Non-finite value");
      const view = new DataView(new ArrayBuffer(8));
      view.setFloat64(0, v, true);
      bytes.push(5, ...new Uint8Array(view.buffer));
    } else if (typeof v === "bigint" || typeof v === "number") {
      if (typeof v === "number" && !Number.isSafeInteger(v)) throw RangeError("Use bigint for large integers");
      if (v > max || v < -(1n << 63n)) throw RangeError("Integer overflow");
      if (v >= 0 && v < 247) bytes.push(Number(v) + 9);
      else {
        bytes.push(v < 0 ? 4 : 3);
        number(v < 0 ? -v : v);
      }
    } else if (typeof v === "string") {
      bytes.push(6);
      string(v);
    } else if (Array.isArray(v)) {
      bytes.push(8);
      number(v.length);
      for (const x of v) write(x, depth + 1);
    } else if (typeof v === "object") {
      const keys = Object.keys(v).filter(k => v[k] !== undefined);
      bytes.push(7);
      number(keys.length);
      for (const k of keys) {
        const id = ids.get(k) ?? 0;
        number(id);
        if (!id) string(k);
        const item = v[k];
        if (k === "actions" && Array.isArray(item)) {
          if (item === lastPlan) {
            for (let j = planStart; j < planEnd; j++) bytes.push(bytes[j]);
          } else {
            const start = bytes.length;
            write(item, depth + 1);
            lastPlan = item;
            planStart = start;
            planEnd = bytes.length;
          }
        } else write(item, depth + 1);
      }
    } else throw Error("Unsupported packet value");
  }
  write(value, 0);
  return Uint8Array.from(bytes);
}

// Gameplay v1 sends these frequent industry keys as literal UTF-8.
// Index only public schema names, never strings supplied by a connection.
// Length and endpoint bytes select a candidate. Check the interior exactly.
const literalFields = new Map();
for (const name of "issued mined part_remainder procurement project_progress projects rent_remainder reserved review sales savings spent taxes treasury rentals items".split(" ")) {
  literalFields.set((name.length << 16) + (name.charCodeAt(0) << 8) + name.charCodeAt(name.length - 1), name);
}
export function reader(buffer) {
  const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
  let p = 0;
  function take(n) {
    if (!Number.isSafeInteger(n) || n < 0 || n > bytes.length - p) throw Error("Truncated field");
    p += n;
    return bytes.subarray(p - n, p);
  }
  function byte() {
    if (p >= bytes.length) throw Error("Truncated packet");
    return bytes[p++];
  }
  function number() {
    // Most field IDs, collection sizes and string lengths fit in one byte.
    const first = bytes[p];
    if (first < 128) return bytes[p++];
    const second = bytes[p + 1];
    if (second < 128) {
      if (!second) throw Error("Invalid integer");
      p += 2;
      return (first & 127) | (second << 7);
    }
    const third = bytes[p + 2];
    if (third < 128) {
      if (!third) throw Error("Invalid integer");
      p += 3;
      return (first & 127) | ((second & 127) << 7) | (third << 14);
    }
    let n = 0;
    for (let i = 0; i < 10; i++) {
      const b = byte();
      if ((i === 9 && b > 1) || (i && !b)) throw Error("Invalid integer");
      if (i < 7) n += (b & 127) * 2 ** (7*i);
      else n = BigInt(n) | (BigInt(b & 127) << BigInt(7*i));
      if (b < 128) return n <= Number.MAX_SAFE_INTEGER ? Number(n) : n;
    }
    throw Error("Integer overflow");
  }
  function length() {
    const n = number();
    if (n > bytes.length - p) throw Error("Truncated collection");
    return n;
  }
  function string(field = false) {
    const n = length();
    if (field && n >= 4 && n <= 16) {
      const hit = literalFields.get((n << 16) + (bytes[p] << 8) + bytes[p + n - 1]);
      if (hit) {
        let i = 1;
        while (i < n - 1 && bytes[p + i] === hit.charCodeAt(i)) i++;
        if (i === n - 1) {
          p += n;
          return hit;
        }
      }
    }
    // Avoid a subarray and native decoder call for short ASCII identifiers.
    if (n <= 16) {
      let s = "";
      for (let i = 0; i < n; i++) {
        const c = bytes[p + i];
        if (c >= 128) return decoder.decode(take(n));
        s += String.fromCharCode(c);
      }
      p += n;
      return s;
    }
    return decoder.decode(take(n));
  }
  function read(depth = 0) {
    if (depth > 64) throw Error("Packet nesting limit");
    const tag = byte();
    switch (tag) {
      case 0: return null;
      case 1: return false;
      case 2: return true;
      case 3: {
        const n = number();
        if (n < 247) throw Error("Noncanonical integer");
        return n;
      }
      case 4: {
        const n = number();
        if (!n || n > (1n << 63n)) throw Error("Invalid negative integer");
        return -n;
      }
      case 5: {
        const b = take(8);
        const n = new DataView(b.buffer, b.byteOffset, 8).getFloat64(0, true);
        if (!Number.isFinite(n)) throw Error("Invalid float");
        return n;
      }
      case 6: return string();
      case 7: {
        const obj = {}, n = length();
        for (let i = 0; i < n; i++) {
          const id = number();
          const key = id === 0 ? string(true) : fields[id - 1];
          if (key === undefined || Object.hasOwn(obj, key)) throw Error("Invalid field");
          const value = read(depth + 1);
          if (key === "__proto__") Object.defineProperty(obj, key, { value, enumerable:true, writable:true, configurable:true });
          else obj[key] = value;
        }
        return obj;
      }
      case 8: {
        const arr = [], n = length();
        for (let i = 0; i < n; i++) arr.push(read(depth + 1));
        return arr;
      }
      default: return tag - 9;
    }
  }
  return { byte, take, length, read, done: () => p === bytes.length };
}

export function decode(buffer) {
  const r = reader(buffer);
  if (r.byte() !== 5) throw Error("Expected binary gameplay v1");
  const value = r.read();
  if (!r.done()) throw Error("Trailing packet bytes");
  return value;
}
