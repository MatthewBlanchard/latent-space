import { parseJson, stringifyJson } from "./money.mjs";

export async function handleLine(session, line) {
  try {
    const {method, args} = parseJson(line);
    return stringifyJson({result: await session.call(method, args)});
  } catch (error) {
    return stringifyJson({error: error.message, code: error.code});
  }
}
