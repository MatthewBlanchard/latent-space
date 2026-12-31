const el = id => document.getElementById(id);
let roster = [];
export function updateRoster(ids) {
  if (ids.length && ids.length === roster.length && ids.every((id, i) => roster[i] === id)) return;
  const choices = el("grant-pilots");
  const selected = new Set(chosen());
  choices.replaceChildren();
  for (const id of ids) {
    const label = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.value = String(id);
    box.checked = roster.length ? selected.has(id) : id === ids[0];
    label.append(box, " Pilot " + id);
    choices.append(label);
  }
  roster = ids;
  if (!ids.length) choices.textContent = "Waiting for your fleet…";
  availability();
}

function chosen() {
  return [...el("grant-pilots").querySelectorAll(":checked")].map(box => Number(box.value));
}
let busy = false;
function availability() {
  const selected = el("scope").value === "selected";
  el("grant-pilots").hidden = !selected;
  el("issue").disabled = busy || !roster.length || (selected && !chosen().length);
}

function describe(scope) {
  if (scope.mode === "observe") return "Read only";
  if (scope.mode === "org") return "All pilots";
  return (scope.pilots.length === 1 ? "Pilot " : "Pilots ") + scope.pilots.join(", ");
}

export function toolAccess(dialog) {
  const manager = location.hash.split(":")[1];
  updateRoster([]);
  const welcome = dialog.querySelector(".welcome-content");
  const message = el("access-status");
  const text = el("handoff-text");
  let agent = false;
  function page(id, title) {
    welcome.hidden = true;
    el("access").hidden = false;
    dialog.setAttribute("aria-labelledby", "access-title");
    el("access-title").textContent = title;
    for (const section of ["grant", "handoff", "access-list"]) el(section).hidden = section !== id;
    message.textContent = "";
    el("access-title").focus();
    dialog.scrollTop = 0;
  }
  function back() {
    welcome.hidden = false;
    el("access").hidden = true;
    dialog.setAttribute("aria-labelledby", "welcome-title");
    text.value = "";
    if (dialog.open) el("ask").focus();
  }
  async function request(method, id, body) {
    const result = await fetch(id == null ? "/access" : "/access/" + id, {
      method, cache: "no-store",
      headers: { Authorization: "Bearer " + manager, "Content-Type": "application/json" },
      body: body && JSON.stringify(body),
    });
    if (!result.ok) throw Error(result.status === 429
      ? "Session limit reached. Restart the client to issue more access files."
      : "Could not update access. Check the client and try again.");
    return result.json();
  }
  function setup(isAgent) {
    agent = isAgent;
    page("grant", agent ? "Ask an agent" : "Connect a tool");
    el("tool-name").value = agent ? "Agent" : "My tool";
    el("scope").value = "selected";
    el("issue").textContent = agent ? "Create agent prompt" : "Create session file";
    for (const box of el("grant-pilots").querySelectorAll("input")) box.checked = Number(box.value) === roster[0];
    availability();
  }
  function handoff(grant, prompt) {
    page("handoff", grant.name);
    const { path, scope } = grant;
    const task = scope.mode === "observe" ? "Inspect my fleet and report what you see. You have read-only access."
      : "Inspect my pilots, queues and ore demand. If an idle pilot you control can make a profitable trip from port, queue one mining trip and report the result. Leave existing orders intact.";
    el("handoff-label").textContent = describe(scope) + (prompt
      ? " · Paste this into an agent running on this computer."
      : " · Use this private path with your SDK client. Keep the client open.");
    text.rows = prompt ? 7 : 2;
    text.value = prompt
      ? `Help me start in Latent Space. Download the SDK from ${location.origin}/latent-space-sdk.zip and read README.md. Check languages.json for my binding, methods.json for method names and starters.json for examples. Use JSON Lines if my language is unlisted. Connect with my private session file ${path}. Keep its contents private. Permission is ${describe(scope)}. ${task}`
      : path;
    el("copy-access").textContent = prompt ? "Copy prompt" : "Copy path";
    text.select();
  }
  function button(label, action) {
    const b = document.createElement("button");
    b.textContent = label;
    b.onclick = action;
    return b;
  }
  function list(grants) {
    const rows = el("grants");
    rows.replaceChildren();
    if (!grants.length) rows.textContent = "No tools have access.";
    for (const grant of grants) {
      const row = document.createElement("div");
      const name = document.createElement("strong");
      name.textContent = grant.name;
      const detail = document.createElement("small");
      detail.textContent = describe(grant.scope);
      name.append(detail);
      row.append(name, button("Show path", () => handoff(grant, false)), button("Revoke", async () => {
        try {
          list(await request("DELETE", grant.id));
          message.textContent = "Revoked access for " + grant.name + ".";
        } catch (e) { message.textContent = e.message; }
      }));
      rows.append(row);
    }
  }
  el("manage").hidden = false;
  el("manage").onclick = async () => {
    page("access-list", "Tool access");
    el("grants").textContent = "Loading…";
    try { list(await request("GET")); }
    catch (e) { el("grants").textContent = e.message; }
  };
  el("ask").onclick = () => setup(true);
  el("ask").removeAttribute("aria-expanded");
  el("ask").setAttribute("aria-controls", "access");
  el("new-grant").onclick = () => setup(false);
  el("access-back").onclick = back;
  dialog.addEventListener("close", back);
  el("access-done").onclick = () => dialog.close();
  el("scope").onchange = el("grant-pilots").onchange = availability;
  el("grant").onsubmit = async event => {
    event.preventDefault();
    const name = el("tool-name").value.trim();
    if (!name) { message.textContent = "Enter a tool name."; return; }
    const scope = { mode: el("scope").value };
    if (scope.mode === "selected") scope.pilots = chosen();
    busy = true;
    availability();
    try {
      const grants = await request("POST", null, { name, scope });
      if (dialog.open && !el("grant").hidden && !el("access").hidden) handoff(grants.at(-1), agent);
    } catch (e) { message.textContent = e.message; }
    finally { busy = false; availability(); }
  };
  el("copy-access").onclick = async () => {
    let ok = true;
    try { await navigator.clipboard.writeText(text.value); }
    catch { text.select(); ok = document.execCommand("copy"); }
    message.textContent = ok ? "Copied" : "Press Ctrl+C to copy";
  };
}
