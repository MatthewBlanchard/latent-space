import { connect, formatCredits, stringifyJson } from "/examples/client.mjs";
import { updateRoster } from "./access.mjs";
import { fleet } from "/examples/fleet.mjs";
import { createMap } from "./map.mjs";
import { tactical } from "./tactical.mjs";
import { pages } from "./lists.mjs";
const lists = { ships: pages("ships", 100), queue: pages("queue", 30), orders: pages("orders", 30) };
const scope = tactical();
document.getElementById("tactical").addEventListener("close", () => schedule(true));
const $ = (id) => document.getElementById(id);
const esc = (v) =>
  String(v ?? "").replace(/[<>&"']/g, (c) => "&#" + c.charCodeAt(0) + ";");
const fmt = (v) => (typeof v === "string" ? v : stringifyJson(v));
let queueIds = new Map();
let accessDenied = false;
let game,
  view = "map",
  tab = "ships",
  id = 0,
  galaxy = true,
  focus,
  pilot = 0,
  log = [],
  ships = new Map(),
  queues = new Map(),
  filter = "",
  rerender,
  redraw = true;
const map = createMap($("chart"), (v) => {
  if (galaxy) return go(v.id);
  if (v.pilot === undefined) return showPlace(v.id);
  pilot = v.pilot;
  tab = "ships";
  filter = "";
  document.body.classList.remove("closed");
  schedule();
});
const sys = () => game?.galaxy.systems.get(id);
function schedule(reset = false) {
  redraw ||= reset;
  if (!rerender)
    rerender = requestAnimationFrame(() => {
      rerender = 0;
      render();
    });
}
function go(n, inspector = "places") {
  $("search").value = "";
  $("matches").hidden = true;
  id = n;
  focus = null;
  galaxy = false;
  tab = inspector;
  if (tab === "places") $("panel").scrollTop = 0;
  schedule(true);
}
function showPlace(key) {
  $("panel").scrollTop = 0;
  focus = key;
  tab = "places";
  document.body.classList.remove("closed");
  schedule();
}
function title(v) {
  return v?.replaceAll("_", " ").replace(/^./, (c) => c.toUpperCase());
}
function action(a) {
  if (!a) return "Idle";
  if (a === "Jettison") return "Jettison all cargo and freight";
  if (typeof a === "string") return title(a);
  if (a.Frontier) return action(a.Frontier);
  const [k, v] = Object.entries(a)[0];
  if (k === "Scoop") return "Scoop " + v.units + " × " + title(v.item) + " · " + (v.source === "wreck" ? "Wreck" : "Jettisoned");
  if (k === "Fly")
    return "Fly to " + (v.Orbit !== undefined ? "orbit " + v.Orbit : v);
  if (k === "Steer") return "Turn " + v.turn + " · Thrust " + Math.round(v.thrust * 100) + "%";
  if (k === "Target")
    return v === null
      ? "Clear target"
      : "Target " + (typeof v === "number" ? "pilot " + v : v);
  if (k === "Jump") return "Jump to " + game.galaxy.systems.get(v)?.name;
  return title(k) + " " + (v?.item ?? fmt(v));
}
const bar = (label, n, max, cls = "") =>
  stat(label, n + " / " + max) +
  '<div class="track ' +
  cls +
  '"><i style="width:' +
  Math.min(100, (n / max) * 100) +
  '%"></i></div>';
const stat = (k, v) =>
  '<div class="between stat"><span>' +
  esc(k) +
  "</span><span>" +
  esc(v) +
  "</span></div>";
const section = (t, v) =>
  '<section class="section"><h3>' + esc(t) + "</h3>" + v + "</section>";
const note = (t) => '<p class="sub">' + esc(t) + "</p>";
const portrait = (name, sub, kind = "", art) =>
  '<div class="portrait">' +
  (art ?? '<i class="orb ' + kind + '"></i>') +
  "<small>" +
  esc(sub) +
  "</small><h2>" +
  esc(name) +
  "</h2></div>";
const colors = [
  "#bfada0",
  "#edbd87",
  "#62b0ef",
  "#d47a60",
  "#dfad74",
  "#edcf97",
  "#7acada",
  "#5986e5",
];
function marketOrders(point) {
  const rows = point.market?.orders ?? [];
  const orders = view === "market"
    ? { rows, controls: "" }
    : lists.orders.read(rows, id + "/" + point.id);
  return section(
    "Market orders",
    orders.controls + (orders.rows
      .map((o) =>
        stat(
          (o.buy ? "Bid · " : "Ask · ") + title(o.item),
          o.units + " × " + formatCredits(o.price) + " cr",
        ),
      )
      .join("") || note("No open orders")),
  );
}
function places(s) {
  const point = s.pois.find((p) => p.id === focus),
    obs = s.intelligence;
  let html = portrait(
    point?.name ?? s.name,
    point ? title(point.kind) : title(s.star),
    point ? "planet" : "",
  );
  if (point) {
    html +=
      '<button class="link" data-go="' +
      id +
      '">‹ Back to ' +
      esc(s.name) +
      "</button>";
    const parent = s.pois.find((p) => p.id === point.parentId);
    html += section("Location", stat("Orbits", parent?.name ?? s.name) +
      stat("Dockable", point.dockable ? "Yes" : "No") +
      (point.dockable ? stat("Services", point.services.map(title).join(", ")) : ""));
    if (point.kind === "station") {
      html += section(
        "Facilities",
        point.facilities
          .map((t) =>
            stat(
              title(t),
              point.production[t]
                ? point.production[t].length + " slots"
                : "Available",
            ),
          )
          .join(""),
      );
      if (point.supplies)
        html += section(
          "Service stock",
          ["fuel", "plate", "parts"]
            .map((k) => stat(title(k), point.supplies[k] ?? 0))
            .join(""),
        );
      if (point.district)
        html += section("Public works",
          stat("Completed projects", point.district.projects) +
          stat("Treasury", formatCredits(point.district.treasury) + " cr") +
          stat("NPC freight", point.district.freight + " units"));
      if (Object.keys(point.rentals).length)
        html += section("Workshop rentals", Object.entries(point.rentals)
          .map(([id, line]) => stat(title(line.facility) + " · Pilot " + id,
            formatCredits(line.rent) + " cr · Level " + line.level))
          .join(""));
      html += marketOrders(point);
    } else if (point.kind === "fuel_depot") {
      html += section("Fuel",
        stat("Available", point.stock + " / " + point.capacity) +
        stat("Price per fuel unit", point.price == null ? "Org only" : formatCredits(point.price) + " cr") +
        (point.bid == null ? "" : stat("Buying", (point.capacity - point.stock) + " units at " + formatCredits(point.bid) + " cr each")));
    } else if (point.kind === "belt") {
      html += section(
        "Resources",
        stat("Specialty", title(s.specialty)) +
          (point.densityPercent
            ? stat("Starting stock", point.capacity) + stat("Density", point.densityPercent + "%")
            : "") +
          stat("Replenishment", "Galaxy-wide recycling") +
          (!obs
            ? note("Outside sensor coverage")
            : typeof obs.remaining === "number"
              ? Object.entries(obs.stock).map(([k,n]) => stat(title(k),n)).join("")
              : Object.entries(obs.remaining)
                  .map(([k, n]) => stat(title(k), n))
                  .join("")),
      );
      for (const d of point.deposits)
        html += section("Deposit " + d.index,
          stat("Materials", d.materials.map(title).join(", ")) +
          d.materials.map((k,i) => stat(title(k),d.stock?.[i] ?? "?")).join("") +
          stat("Density", d.density_percent + "%"));
    } else {
      html += section("Navigation", stat("Chart ID", point.id));
    }
  } else
    html += section(
      "System overview",
      stat("X / Y / Z", [s.x, s.y, s.z].join(" / ")) +
        stat("Security", title(s.security)) +
        stat("Mining", s.asteroidBelts.length ? title(s.specialty) : "No belt") +
        stat(
          "Industry in use",
          Math.round(s.industry.utilization * 100) + "%",
        ) +
        stat(
          "Sensors",
          obs
            ? obs.live
              ? obs.count + " contacts"
              : "Last seen · " + time(obs.lastObserved)
            : "No coverage",
        ) +
        (s.discovery ? stat("Anomaly", s.discovery.anomaly) : ""),
    );
  if (obs?.hive) {
    const h = obs.hive;
    const name = {Bots:"Old Bots", Pirates:"Pirate outpost", Devourers:"Devourer hive"}[h.target];
    html += section(name + (obs.live ? "" : " · last seen"),
      stat("Status", title(h.phase)) +
      (h.hp ? stat("Field · hull", h.hp) : "") +
      (h.target === "Bots" && h.hp ? stat("Awakening", h.mined + " / 25 mined") +
        note(h.mined >= 20 ? "Sentries fire on miners." : "Stop mining to halt activation.") : "") +
      (h.target === "Pirates" && h.hp ? stat("Lasers", h.arms) : "") +
      (h.target === "Devourers" && h.hp ? stat("Biomass", h.biomass) : "") +
      (h.seeder ? stat("Seeder at gate", h.seeder + " HP") : "") +
      (h.route != null ? stat("Route", game.galaxy.systems.get(h.route)?.name) : "") +
      (h.deadline ? stat("Next event", time(h.deadline)) : ""));
  }
  if (obs?.scout) {
    const scout = obs.scout;
    html += section("Pirates at gate" + (obs.live ? "" : " · last seen"),
      stat("Outpost", game.galaxy.systems.get(scout.base)?.name) +
      stat("Scout", scout.hp + " HP") +
      (scout.phase === "returning" ? stat("Loot reaches base",time(scout.deadline)) :
        stat("Ambush from",time(scout.armedAt))) +
      Object.entries(scout.loot).map(([k,n]) => stat(title(k),n)).join(""));
  }
  for (const bin of obs?.containers ?? []) {
    const location = s.pois.find(p => fmt(p.place) === fmt(bin.place));
    if (point && point !== location) continue;
    const source = bin.source === "wreck" ? "Wreck cargo" : "Jettisoned cargo";
    html += section(source + " · " + (location?.name ?? fmt(bin.place)),
      note(obs.live ? "Public · Scoop while undocked here" : "Last seen · " + time(obs.lastObserved)) +
      Object.entries(bin.items).map(([item, units]) => stat(title(item), units)).join(""));
  }
  const body = (p) =>
    '<button class="row ' +
    (p.id === focus ? "selected" : "") +
    '" data-poi="' +
    esc(p.id) +
    '"><i class="dot ' +
    p.kind +
    '" style="--c:' +
    (colors[s.planets.indexOf(p)] ??
      (p.dockable ? "#87cafa" : p.kind === "belt" ? "#ffb759" : "#aabbae")) +
    '"></i><span>' +
    esc(p.name) +
    "</span><small>" +
    title(p.kind) +
    "</small></button>";
  html += section(
    "Points of interest",
    s.pois
      .map(body)
      .join(""),
  );
  html += section(
    "Jump lanes",
    s.lanes
      .map(
        (n) =>
          '<button class="row" data-go="' +
          n +
          '"><span>' +
          esc(game.galaxy.systems.get(n).name) +
          "</span>↗</button>",
      )
      .join(""),
  );
  return html;
}
function shipArt(width) {
  return (
    '<svg width="' +
    width +
    '" viewBox="0 0 100 70" fill="currentColor' +
    '"><g transform="rotate(-25 50 35)"><path fill="#71ecf9" d="M2 34L30 28V42Z"/><path fill="#71859d" d="M14 5L60 24L83 35L60 46L14 65L26 40V30Z"/><path fill="#d3e2ef" d="M14 5L60 24L40 25ZM14 65L60 46L40 45Z"/><path fill="#35495e" d="M17 18H46L67 35L46 52H17L31 35Z"/><path d="M23 28L49 23L97 35L44 46L23 42Z"/><path fill="#7b90a6" d="M23 35H97L44 46L23 42Z"/><path fill="#29475b" d="M54 29L75 34L54 40L47 34Z"/><path fill="#6cddf3" d="M54 30L70 34H50Z"/></g></svg>'
  );
}
function shipPanel() {
  const p = ships.get(pilot),
    q = queues.get(pilot) ?? [];
  const rows = [...ships].filter(([i, p]) =>
    (i + " " + p.ship + " " + (p.paused ? "paused" : "")).includes(
      filter.toLowerCase(),
    ),
  );
  const roster = lists.ships.read(rows, filter);
  const queue = q.length ? lists.queue.read(q, pilot) : null;
  let html =
    '<div class="between"><h2>My ships</h2><small>' +
    ships.size +
    (ships.size === 1 ? " pilot" : " pilots") + "</small></div>" +
    (ships.size > 8
      ? '<input id="filter" class="filter" placeholder="Ship, pilot ID or paused" value="' +
        esc(filter) +
        '">'
      : "") +
    '<div class="list">' +
    roster.rows
      .map(
        ([i, v]) =>
          '<button class="row ' +
          (pilot === i ? "selected" : "") +
          '" data-pilot="' +
          i +
          '">' +
          shipArt(36) +
          "<span>" +
          esc(title(v.ship)) +
          " · " +
          i +
          "<small>" +
          esc(game.galaxy.systems.get(v.profile?.system ?? 0)?.name) +
          " · " +
          esc(fmt(v.place)) +
          '</small></span><strong class="tag ' +
          (v.paused ? "warn" : queues.get(i)?.length ? "" : "idle") +
          '">' +
          (v.paused
            ? "Paused"
            : queues.get(i)?.length
              ? "Active"
              : v.docked
                ? "Docked"
                : "Idle") +
          "</strong></button>",
      )
      .join("") +
    "</div>" + roster.controls;
  if (!rows.length) html += note("No matching ships.");
  if (!p) return html;
  return (
    html +
    portrait(title(p.ship), "Pilot " + pilot, "", shipArt(74)) +
    (!p.docked ? '<button class="scope-open" data-scope="'+pilot+'">Tactical view</button>' : "") +
    section(
      "Ship status",
      stat("Credits", formatCredits(p.credits)) +
        (p.profile?.target != null
          ? stat(
              "Weapon target",
              typeof p.profile.target === "string"
                ? p.profile.target
                : "Pilot " + p.profile.target,
            )
          : "") +
        bar("Fuel", p.fuel, game.refuelQuote(p).units + p.fuel, "fuel") +
        bar("Cargo", p.used_volume, p.capacity) +
        (p.profile?.wear ? stat("Wear", p.profile.wear + "%") : "") +
        (p.profile?.damage ? stat("Hull damage", p.profile.damage) : "") +
        (p.profile?.fitted ? stat("Fitting", title(p.profile.fitted)) : "") +
        Object.entries({ ...p.cargo, ...p.profile?.freight })
          .map(([k, v]) => stat(title(k), v))
          .join(""),
    ) +
    (Object.keys(p.profile?.skills ?? {}).length ? section("Skills · current / mastery",
      Object.entries(p.profile.skills).map(([k, level]) =>
        stat(title(k), (p.skill_status?.[k]?.effective ?? level) + " / " + level)).join("")) : "") +
    section(
      "Action queue · " + (shared ? p.pending : q.length),
      (p.paused ? note("Paused · " + fmt(p.failure ?? "Operator hold")) : "") +
        (q.length
          ? queue.controls + '<ol class="queue" start="' + queue.start + '">' +
            queue.rows
              .map((a) => "<li>" + esc(action(a)) + "</li>")
              .join("") +
            "</ol>"
          : note(shared && p.pending ? "Loading orders…" : "No actions queued.")),
    )
  );
}
function time(ms) {
  return new Date(ms ?? 0).toISOString().slice(11, 19);
}
function ids(p) {
  const holes = new Map((p.cancelled ?? []).map((v) => [v.start, v.end])),
    result = [];
  for (let i = p.queue_cursor; i < p.queue_end; ) {
    if (holes.has(i)) i = holes.get(i);
    else result.push(i++);
  }
  return result;
}
function describeReceipt(r) {
  if (r.weapon) {
    const {target, damage, return_damage} = r.weapon;
    if (r.outcome.Err) return "Target lost";
    return "Fired on " + (typeof target === "number" ? "Pilot " + target : target) +
      " · " + damage + " dealt · " + return_damage + " taken";
  }
  const e = r.encounter;
  if (e) return e.kind + (e.phase ? " · " + title(e.phase) : "") +
    (e.damage ? " · " + e.damage + " damage" : "") +
    (e.stolen ? " · Stolen " + fmt(e.stolen) : "");
  return action(r.action) + (r.outcome?.Err ? " · " + fmt(r.outcome.Err) : "");
}
function event(d) {
  let r = d.receipt,
    n = r?.pilot ?? d.pilot,
    desc = title(d.type);
  if (d.type === "accepted") {
    queueIds.set(n, [
      ...(queueIds.get(n) ?? []),
      ...d.actions.map((_, i) => d.first_id + i),
    ]);
    queues.set(n, [...(queues.get(n) ?? []), ...d.actions]);
    desc =
      "Queued " +
      d.actions.length +
      (d.actions.length === 1 ? " action" : " actions");
  }
  scope.event(r);
  if (r) {
    desc = r.motion ? "" : describeReceipt(r);
    if (r.action && !r.continuing && !r.outcome.Err) {
      queues.get(n)?.shift();
      queueIds.get(n)?.shift();
    }
  }
  if (d.type === "queue_edited") {
    const edit = d.edit.change;
    desc =
      edit.Cancel !== undefined
        ? "Canceled action " + edit.Cancel
        : edit.Replace
          ? "Replaced queue"
          : title(edit);
    const q = queues.get(n) ?? [],
      v = d.edit.change;
    if (v === "Clear") queues.set(n, []);
    else if (v === "Skip") q.shift();
    else if (v === "ClearTail") queues.set(n, q.slice(0, 1));
    else if (v.Replace) queues.set(n, v.Replace);
    else if (v.Cancel !== undefined) {
      const index = queueIds.get(n)?.indexOf(v.Cancel);
      if (index >= 0) q.splice(index, 1);
    }
    queueIds.set(n, ids(d.pilot_state));
  }
  if (d.pilot_state) ships.set(n, d.pilot_state);
  if (d.inventory?.key.startsWith("pilot/"))
    ships.set(Number(d.inventory.key.slice(6)), d.inventory.value.state);
  if (!r?.motion) log.unshift([
    time(r?.at_ms ?? d.at_ms),
    (n !== undefined ? "Pilot " + n + " · " : "") + desc,
    Boolean(r?.weapon || r?.encounter),
  ]);
  log.length = Math.min(100, log.length);
  schedule();
}
const tabs = [...document.querySelectorAll('[role="tab"]')];
function selectView(selected) {
  view = selected.getAttribute("aria-controls");
  for (const button of tabs) {
    const active = button === selected;
    button.setAttribute("aria-selected", String(active));
    button.tabIndex = active ? 0 : -1;
    $(button.getAttribute("aria-controls")).hidden = !active;
  }
  $("toggle").hidden = view !== "map";
  schedule();
}
tabs.forEach((button, index) => {
  button.onclick = () => selectView(button);
  button.onkeydown = (event) => {
    const next = {
      ArrowLeft: (index + tabs.length - 1) % tabs.length,
      ArrowRight: (index + 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    tabs[next].focus();
    selectView(tabs[next]);
  };
});
function report(s) {
  if (view === "market") {
    const station = s.pois.find(p => p.kind === "station");
    return "<h1>" + esc(station?.name ?? s.name) + "</h1>" +
      note("Select a system on the map to view its market.") +
      (station ? marketOrders(station) : note("No station in this system."));
  }
  return "<h1>Battles</h1>" + section("Recent combat",
    log.filter(([, , combat]) => combat)
      .map(([t, v]) => stat(t, v)).join("") ||
    note("No combat in recent fleet activity."));
}
function render() {
  if (accessDenied) return;
  scope.update(game,ships);
  if (document.getElementById("tactical").open) return;
  const s = sys();
  if (view !== "map") {
    const html = s ? report(s) : note($("status").textContent);
    if ($(view).innerHTML !== html) $(view).innerHTML = html;
    return;
  }
  if (!s) return;
  $("name").textContent = galaxy ? "Galaxy" : s.name;
  $("subtitle").textContent = galaxy
    ? game.galaxy.systems.size.toLocaleString() + " systems"
    : title(s.star) +
      "  ·  " +
      s.planets.length +
      " planets  ·  " +
      s.lanes.length +
      " lanes";
  $("back").hidden = galaxy;
  $("places").hidden = galaxy;
  for (const t of ["ships", "places", "events"])
    $(t).classList.toggle("active", t === tab);
  if (shared && tab === "ships") loadOrders();
  const parked = new Map(),
    fleet = new Map(),
    routes = new Map();
  for (const [i, p] of ships) {
    let sid = p.profile?.system ?? 0;
    if (!fleet.has(sid)) fleet.set(sid, new Map());
    const loc = sid + "/" + (p.place.Orbit ?? p.place),
      m = fleet.get(sid);
    const dest = (shared ? p.next_action : queues.get(i)?.[0])?.Fly;
    if (dest && !p.paused && sid === s.id)
      routes.set(loc, sid + "/" + (dest.Orbit ?? dest));
    if (!galaxy && sid === s.id && p.docked) {
      if (!parked.has(loc)) parked.set(loc, []);
      parked.get(loc).push({ pilot: i, hull: p.ship });
    } else m.set(loc, 1 + (m.get(loc) ?? 0));
  }
  map(
    {
      systems: game.galaxy.systems,
      system: s,
      galaxy,
      pilots: fleet,
      parked,
      selected: tab === "ships" ? pilot : undefined,
      routes,
      focus,
    },
    redraw,
  );
  redraw = false;
  $("legend").innerHTML = (
    galaxy
      ? [
          ["#ffbf69", "Core"],
          ["#b8cede", "Wild space"],
        ]
      : [
          ["#87cafa", "Dock"],
          ["#ffb759", "Belt"],
        ]
  )
    .concat([["#72ffe0", "Your ships"]])
    .map(([c, t]) => '<span style="--dot:' + c + '">' + t + "</span>")
    .join("");
  const panel = $("panel"),
    pos = panel.scrollTop,
    scroll = panel.querySelector(".list")?.scrollTop ?? 0,
    typing = document.activeElement?.id === "filter";
  panel.innerHTML =
    tab === "places"
      ? places(s)
      : tab === "ships"
        ? shipPanel()
        : section(
            "Activity",
            log
              .map(
                ([t, v]) =>
                  '<div class="event"><small>' +
                  t +
                  "</small><span>" +
                  esc(v) +
                  "</span></div>",
              )
              .join("") || note("Waiting for the next event."),
          );
  panel.scrollTop = pos;
  if (panel.querySelector(".list"))
    panel.querySelector(".list").scrollTop = scroll;
  if (typing) $("filter")?.focus();
}
for (const t of ["places", "ships", "events"])
  $(t).onclick = () => {
    tab = t;
    $("panel").scrollTop = 0;
    schedule();
  };
$("toggle").onclick = () => document.body.classList.toggle("closed");
$("back").onclick = () => {
  galaxy = true;
  focus = null;
  if (tab === "places") tab = "ships";
  $("search").value = "";
  schedule(true);
};
$("panel").oninput = (e) => {
  filter = e.target.value;
  schedule();
};
document.onclick = (e) => {
  const data = e.target.closest("button")?.dataset ?? {};
  if (data.page !== undefined) {
    lists[data.page].move(Number(data.step));
    const list = $("panel").querySelector(".list");
    if (data.page === "ships" && list) list.scrollTop = 0;
    schedule();
  } else if (data.scope !== undefined) scope.open(+data.scope);
  else if (data.go !== undefined) go(+data.go);
  else if (data.poi) showPlace(data.poi);
  else if (data.pilot !== undefined) {
    pilot = +data.pilot;
    go(ships.get(pilot).profile?.system ?? 0, "ships");
  }
  if (e.target !== $("search")) $("matches").hidden = true;
};
$("search").oninput = (e) => {
  let q = e.target.value.toLowerCase().trim(),
    result = $("matches");
  result.hidden = !q;
  if (!game || !q) return;
  const list = [];
  for (const s of game.galaxy.systems) {
    const name = s.name.toLowerCase();
    if (!name.includes(q) && String(s.id) !== q) continue;
    const row = '<button data-go="' + s.id + '">' + esc(s.name) + "</button>";
    if (String(s.id) === q || name === q) list.unshift(row);
    else list.push(row);
  }
  result.scrollTop = 0;
  result.innerHTML = list.join("") || note("No matching system");
};
$("search").onkeydown = (e) => {
  if (e.key === "Enter") $("matches").querySelector("button")?.click();
  if (e.key === "Escape") $("matches").hidden = true;
};
let retry;
function disconnected() {
  $("status").textContent = "Reconnecting";
  $("status").className = "";
  clearTimeout(retry);
  retry = setTimeout(start, 2000);
}
async function start() {
  try {
    game = await connect(
      "ws://" + location.host + (location.pathname === "/drill" ? "/ws" : "/watch"),
      event,
      disconnected,
    );
    const snapshot = await game.request("subscribe");
    scope.clock(snapshot.at_ms);
    ships = new Map(snapshot.pilots.map((p, i) => [i, p]));
    queues = new Map(snapshot.pilots.map((p, i) => [i, p.queue ?? []]));
    queueIds = new Map(snapshot.pilots.map((p, i) => [i, ids(p)]));
    if (!game.galaxy.systems.size) {
      $("name").textContent = "No star chart";
      $("subtitle").textContent = "Chart unavailable.";
      return;
    }
    $("status").textContent = "Live";
    $("status").className = "live";
    log.unshift([
      time(snapshot.at_ms),
      "Connected · " + ships.size + " pilots",
    ]);
    schedule();
  } catch (e) {
    disconnected();
  }
}
const shared = location.pathname === "/fleet";
let inspecting = false;
// Only request details for the selected queue when its revision changes.
function loadOrders() {
  const n = pilot, p = ships.get(n);
  if (!game.fresh || inspecting || !p?.pending || queues.has(n)) return;
  inspecting = true;
  game.inspectQueue(n).then(({ entries, revision }) => {
    if (ships.get(n)?.revision === revision)
      queues.set(n, entries.map(e => e.action));
  }).catch(() => {
    if (game.fresh) $("status").textContent = "Orders unavailable";
  }).finally(() => {
    inspecting = false;
    if (queues.has(n) || pilot !== n || ships.get(n) !== p) schedule();
  });
}
function changed(fresh, changes, closed) {
  if (!fresh) updateRoster([]);
  const previousSize = ships.size;
  $("status").textContent = closed ? "Access denied" : fresh ? "Live · Org " + game.orgId : "Reconnecting";
  $("status").className = fresh ? "live" : "";
  if (closed) {
    accessDenied = true;
    ships.clear();
    queues.clear();
    log = [];
    $("panel").replaceChildren();
    $("market").textContent = $("battles").textContent = "Access denied";
    $("chart").hidden = true;
    $("matches").replaceChildren();
    $("name").textContent = "Disconnected";
    $("subtitle").textContent = "";
    return;
  }
  if (!fresh) return;
  for (const change of changes) {
    if (change.ready) {
      ships = new Map(game.pilotIds().map(n => [n, game.pilot(n)]));
      queues.clear();
      if (!ships.has(pilot)) pilot = ships.keys().next().value;
      log.unshift(["Live", "Connected · Org " + game.orgId]);
      continue;
    }
    const { pilot: n, value } = change;
    const p = game.pilot(n);
    if (ships.get(n)?.revision !== p.revision) queues.delete(n);
    ships.set(n, p);
    const other = value.inventory?.key;
    if (other?.startsWith("pilot/")) {
      const id = Number(other.slice(6));
      ships.set(id, game.pilot(id));
      queues.delete(id);
    }
    const r = value.receipt;
    scope.event(r);
    if (r?.motion) continue;
    const desc = r ? describeReceipt(r)
      : value.edit ? "Queue edited" : "Queue updated";
    log.unshift([time(r?.at_ms ?? value.at_ms), "Pilot " + n + " · " + desc, Boolean(r?.weapon || r?.encounter)]);
  }
  if (ships.size !== previousSize || changes.some(change => change.ready))
    updateRoster([...ships.keys()]);
  log.length = Math.min(100, log.length);
  schedule();
}
if (shared) {
  game = fleet("ws://" + location.host + "/watch", location.hash.slice(1).split(":")[0], {
    onChange: changed,
    onFrame(frame) {
      if ((tab === "places" && frame.key === "intel/" + id) ||
          (view === "market" && frame.key === "book/" + id + "/Port")) schedule();
    }
  });
  game.ready.catch(() => changed(false, [], true));
} else start();
