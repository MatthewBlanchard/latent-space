// The Linux client supplies one loopback WebSocket and a monotonic clock.
// Only embedded SDK modules run here. Controller input is always JSON data.
const output = [];
let socket, session, serial = 0;
const timers = new Map();

globalThis.performance = {now: monotonic};
globalThis.structuredClone = value => JSON.parse(JSON.stringify(value));
globalThis.TextEncoder = class {
  encode(text) { return Uint8Array.from(utf8Encode(text)); }
};
globalThis.TextDecoder = class {
  decode(bytes) { return utf8Decode(bytes); }
};
globalThis.setTimeout = (callback, delay) => {
  timers.set(++serial, {callback, at: monotonic() + delay});
  return serial;
};
globalThis.clearTimeout = id => timers.delete(id);
globalThis.WebSocket = class {
  static OPEN = 1;
  readyState = 0;
  constructor(url) {
    socket = this;
    output.push({connect:url});
  }
  send(bytes) { output.push(bytes); }
  close() {
    if (this.readyState < 2) {
      this.readyState = 2;
      output.push({close:true});
    }
  }
};

globalThis.next = () => {
  if (output.length) return output.shift();
  let delay = Infinity;
  const now = monotonic();
  for (const {at} of timers.values()) delay = Math.min(delay, at - now);
  return Math.max(0, Math.ceil(delay));
};
globalThis.dispatch = (event, data) => {
  switch (event) {
    case "start":
      import("./session.mjs").then(async ({openSession}) => {
        session = await openSession(data);
        output.push({ready:true});
      }).catch(error => output.push({failed: error?.message || "Unable to open session"}));
      break;
    case "line":
      handleLine(session, data).then(reply => output.push({reply}));
      break;
    case "tick":
      for (const [id, timer] of timers) {
        if (timer.at <= monotonic()) {
          timers.delete(id);
          timer.callback();
        }
      }
      break;
    case "open":
      socket.readyState = WebSocket.OPEN;
      socket.onopen();
      break;
    case "message":
      socket.onmessage({data});
      break;
    case "close":
      socket.readyState = 3;
      socket.onclose();
      break;
  }
};
import { handleLine } from "./line.mjs";
