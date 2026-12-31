// Generate a standalone viewer from the release benchmark's recorded frames.
import { readFileSync, writeFileSync } from "node:fs";
import { deflateSync } from "node:zlib";
const runs = ["Guard", "Intercept", "Screen", "Coordinate"].map((name) =>
  JSON.parse(readFileSync("target/convoy-" + name + ".json")),
);
const html = readFileSync(new URL("./convoy.html", import.meta.url), "utf8");
const packed = deflateSync(JSON.stringify(runs)).toString("base64");
writeFileSync("target/convoy.html", html.replace("REPLAY_DATA", packed));
