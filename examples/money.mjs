// Lossless JSON for console output, operator input and database fixtures.
const MAX = (1n << 64n) - 1n;
export function parseJson(text) {
  if (!/\d{16}/.test(text)) return JSON.parse(text);
  return JSON.parse(text, (_, v, context) => {
    if (Number.isInteger(v) && !Number.isSafeInteger(v)) {
      if (!context?.source)
        throw RangeError("Lossless JSON integers require a newer runtime");
      return BigInt(context.source);
    }
    return v;
  });
}
export function stringifyJson(value) {
  return JSON.stringify(value, (_, v) => {
    if (typeof v === "bigint") {
      if (v < 0n || v > MAX) throw RangeError("Outside u64 range");
      return JSON.rawJSON(v.toString());
    }
    if (Number.isInteger(v) && !Number.isSafeInteger(v))
      throw RangeError("Use bigint for large integers");
    return v;
  });
}
export function credits(text) {
  if (typeof text !== "string" || !/^\d+(?:\.\d{1,2})?$/.test(text))
    throw RangeError("Expected a credit amount with up to two decimal places");
  const [whole, fraction = ""] = text.split(".");
  const n = BigInt(whole) * 100n + BigInt(fraction.padEnd(2, "0"));
  if (n > MAX) throw RangeError("Credit overflow");
  return n <= Number.MAX_SAFE_INTEGER ? Number(n) : n;
}
export function formatCredits(amount) {
  if (typeof amount !== "bigint" && !Number.isSafeInteger(amount))
    throw RangeError("Expected integer hundredths");
  const n = BigInt(amount);
  const abs = n < 0n ? -n : n;
  return (
    (n < 0n ? "-" : "") + abs / 100n + "." + String(abs % 100n).padStart(2, "0")
  );
}
