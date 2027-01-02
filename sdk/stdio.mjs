import { createInterface } from "node:readline";
import { once } from "node:events";
import { openSession } from "./session.mjs";
import { handleLine } from "./line.mjs";

let session;
try {
  session = await openSession(process.argv[2]);
} catch (error) {
  console.error(error?.message || "Unable to open SDK session. Check the client and tool permission.");
  process.exit(1);
}
try {
  for await (const line of createInterface({input:process.stdin})) {
    const reply = await handleLine(session, line);
    if (!process.stdout.write(reply + "\n")) await once(process.stdout,"drain");
  }
} finally {
  session.close();
}
