// Node tool entry point. The session file is private to the current user.
import { readFileSync } from "node:fs";
import { fleet } from "./fleet.mjs";

export function local(path, options) {
  const raw = readFileSync(path, "utf8");
  if (!raw) throw Error("Tool access revoked");
  const { url, token, scope } = JSON.parse(raw);
  if (!scope || !token) throw Error("Create a tool session in Get started");
  if (!/^ws:\/\/127\.0\.0\.1:\d+\/ws$/.test(url)) throw Error("Invalid session");
  const game = fleet(url, token, options);
  const pilots = new Set(scope.pilots);
  game.canControl = id => game.fresh && game.pilot(id) !== undefined &&
    (scope.mode === "org" || (scope.mode === "selected" && pilots.has(id)));
  return game;
}
