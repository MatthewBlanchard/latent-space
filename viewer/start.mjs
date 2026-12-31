import { toolAccess } from "./access.mjs";
const byId = id => document.getElementById(id);
const dialog = byId("welcome");
const prompt = byId("prompt");
prompt.value = `Help me start in Latent Space. Download the SDK from ${location.origin}/latent-space-sdk.zip and read README.md. Check languages.json for my binding, methods.json for method names and starters.json for examples. Use JSON Lines if my language is unlisted. Connect to ${location.origin.replace(/^http/, "ws")}/ws and inspect my pilots, queues and ore demand. If pilot 0 is idle at port and a profitable first trip is available, queue one mining trip and report the result. Leave any existing orders intact.`;
function show() {
  byId("agent-help").hidden = byId("sdk-help").hidden = true;
  if (location.pathname !== "/fleet") byId("ask").setAttribute("aria-expanded", "false");
  byId("copy").textContent = "Copy prompt";
  document.body.classList.add("starting");
  dialog.showModal();
}
byId("setup").onclick = show;
dialog.onclose = () => {
  document.body.classList.remove("starting");
  try { localStorage.setItem("latent.viewer.started", "1"); } catch {}
};
byId("ask").onclick = () => {
  const help = byId("agent-help");
  help.hidden = !help.hidden;
  byId("ask").setAttribute("aria-expanded", String(!help.hidden));
  byId("sdk-help").hidden = true;
  if (!help.hidden) prompt.select();
};
byId("copy").onclick = async () => {
  try {
    await navigator.clipboard.writeText(prompt.value);
    byId("copy").textContent = "Copied";
  } catch {
    prompt.focus();
    prompt.select();
    byId("copy").textContent = document.execCommand("copy") ? "Copied" : "Press Ctrl+C to copy";
  }
};
byId("sdk-download").onclick = () => {
  byId("agent-help").hidden = true;
  if (location.pathname === "/fleet") {
    byId("sdk-help").textContent = "Extract the ZIP. Run bash trip.sh python --practice to try a temporary local world. For your fleet, open Tool access. See README.md for other languages.";
  } else {
    byId("ask").setAttribute("aria-expanded", "false");
    byId("sdk-help").textContent = "Extract the ZIP. Run bash trip.sh python " +
      `ws://127.0.0.1:${location.port || 80}/ws for a mining trip with pilot 0. See README.md for other languages.`;
  }
  byId("sdk-help").hidden = false;
};
if (location.pathname === "/fleet") toolAccess(dialog);
let started = false;
try { started = localStorage.getItem("latent.viewer.started") === "1"; } catch {}
if (!started) show();
