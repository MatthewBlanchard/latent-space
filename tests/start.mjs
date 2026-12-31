// Exercise handler registration together. Shared access must never replace
// download help with a grant form or expose the manager key in instructions.
import assert from "node:assert/strict";

for (const shared of [false,true]) {
  const elements = new Map();
  function el(id) {
    if (!elements.has(id)) elements.set(id,{
      hidden:true, setAttribute(){}, removeAttribute(){}, addEventListener(){},
      focus(){}, replaceChildren(){}, querySelectorAll(){return []},
      querySelector(){return el("welcome-content")}
    });
    return elements.get(id);
  }
  globalThis.document = {getElementById:el};
  globalThis.location = new URL("http://127.0.0.1:53791/"+(shared?"fleet#read:manager":""));
  Object.defineProperty(globalThis,"localStorage",{value:{getItem(){return "1"}},configurable:true});
  await import("../viewer/start.mjs?mode="+shared);
  el("sdk-download").onclick();
  assert.equal(el("access").hidden,true);
  assert.equal(el("sdk-help").hidden,false);
  const help = el("sdk-help").textContent;
  if (shared) {
    assert.match(help,/bash trip.sh python --practice/);
    assert.doesNotMatch(help,/53791|manager|\/proc\//);
    el("new-grant").onclick();
    assert.equal(el("grant").hidden,false);
    assert.equal(el("access-title").textContent,"Connect a tool");
    el("ask").onclick();
    assert.equal(el("access-title").textContent,"Ask an agent");
  } else {
    assert.match(help,/bash trip.sh python ws:\/\/127.0.0.1:53791\/ws/);
  }
}
console.log("PASS shared practice help, separate grant flow and sandbox URL");
