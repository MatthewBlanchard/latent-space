import assert from "node:assert/strict";
import {readFileSync} from "node:fs";

function matchSchema(defs, schema, value, associative) {
  if (!schema || typeof schema !== "object") return false;
  if (schema.$ref) {
    const name = schema.$ref.replace("#/$defs/", "");
    return matchSchema(defs, defs[name], value, associative);
  }
  if (schema.enum) return schema.enum.includes(value);
  if (schema.oneOf) return schema.oneOf.some(branch => matchSchema(defs, branch, value, associative));
  if (schema.anyOf) return schema.anyOf.some(branch => matchSchema(defs, branch, value, associative));
  if (Array.isArray(schema.type))
    return schema.type.some(t => matchSchema(defs, {...schema, type:t}, value, associative));
  switch (schema.type) {
    case "null": return value === null;
    case "boolean": return typeof value === "boolean";
    case "string": return typeof value === "string";
    case "integer":
      return Number.isInteger(value) && (schema.minimum === undefined || value >= schema.minimum);
    case "number": return typeof value === "number" && Number.isFinite(value);
    case "array":
      return Array.isArray(value) && value.every(item => matchSchema(defs, schema.items, item, associative));
    case "object": {
      if (associative && Array.isArray(value) && !value.length && !schema.required?.length) return true;
      if (!value || typeof value !== "object" || Array.isArray(value)) return false;
      for (const key of schema.required ?? [])
        if (!(key in value)) return false;
      const props = schema.properties ?? {};
      for (const [key, child] of Object.entries(value)) {
        if (Object.hasOwn(props, key)) {
          if (!matchSchema(defs, props[key], child, associative)) return false;
        } else if (schema.additionalProperties === false) {
          return false;
        } else if (schema.additionalProperties && typeof schema.additionalProperties === "object") {
          if (!matchSchema(defs, schema.additionalProperties, child, associative)) return false;
        }
      }
      return true;
    }
    default: return value !== undefined;
  }
}

// Validate the wire (including omission vs null) outside the gameplay hot path.
export function check(api, type, value, path, associative=false, defs=null) {
  if (api.unions[type]) {
    const variant = api.unions[type].find(v => v===typeof value || (typeof value==="object" && api.models[v]));
    assert.ok(variant,path);
    return check(api,variant,value,path,associative,defs);
  }
  if (type.endsWith("?")) {
    if (value != null) check(api,type.slice(0,-1),value,path,associative,defs);
    return;
  }
  if (type.endsWith("[]")) {
    assert.ok(Array.isArray(value),path);
    value.forEach((v,i)=>check(api,type.slice(0,-2),v,path+"["+i+"]",associative,defs));
    return;
  }
  if (type==="json") return assert.notEqual(value,undefined,path);
  if (type==="int" || type==="amount" || type==="signed")
    return assert.ok(Number.isInteger(value) && (type==="signed" || value>=0),path);
  if (type==="float") return assert.ok(Number.isFinite(value),path);
  if (type==="string") return assert.equal(typeof value,"string",path);
  if (type==="bool") return assert.equal(typeof value,"boolean",path);
  if (!api.models[type] && defs?.[type]) {
    assert.ok(matchSchema(defs, defs[type], value, associative), path+" ("+type+")");
    return;
  }
  // PHP associative decoding represents empty dictionaries as empty arrays.
  if (associative && type==="object" && Array.isArray(value) && !value.length) return;
  assert.ok(value && typeof value==="object" && !Array.isArray(value),path);
  if (type==="object") return;
  for (const [key,child] of Object.entries(api.models[type]))
    check(api,child,value[key],path+"."+key,associative,defs);
}

export async function contract(cwd,api,target,sandbox) {
  await checkSurface(cwd,api,target,sandbox);
  const defs = JSON.parse(readFileSync(cwd+"/results.schema.json","utf8")).$defs;
  const {openSession} = await import(cwd+"/session.mjs");
  const {handleLine} = await import(cwd+"/line.mjs");
  const game = await openSession(target);
  const docs = readFileSync(cwd+"/API.md","utf8");
  const args = {
    account:[0,"Port",0], book:["0/Port"], order:["missing"], contract:["missing"],
    org_storage:["Port"], personal_storage:["Port",0], depot_owner:[0],
    pilot:[0], can_control:[0], pilots:[[0,99999]], inspect_queue:[0],
    system:[0], system_by_name:["New Sol"], systems:[[0,100,2500]],
    poi:[0,"0/Port"], within_jumps:[0,1], route:[0,10], lanes:[0], intel:[0],
    discovery:[0], has_facility:[0,"shipyard"], industry:[0], industry_fee:[0,"tanker"],
    local_travel:[0,"0/Field","0/Outpost","longhaul"], star:[0], station:["NewSol"],
    exchange:[0,"Port"], facility:["repair_yard"], travel:["kestrel"], refuel_quote:[0],
    asteroids:[0,0], prepare_batch:[0,["Undock"]], prepare_edit:[0,0,"Pause"]
  };
  const results = {};
  try {
    assert.deepEqual(Object.keys(api.results).sort(),Object.keys(api.methods).sort());
    for (const [method,spec] of Object.entries(api.results)) {
      assert.equal(typeof game[method],"function",method);
      assert.ok(docs.includes("`"+method+"("),method);
      if (["queue","queue_many","edit_queue","submit","steer","change_queue"].includes(method) || spec.access==="wait") continue;
      const line = await handleLine(game,JSON.stringify({method,args:args[method] ?? []}));
      const reply = JSON.parse(line);
      if ((sandbox ? api.shared_only : api.sandbox_only).includes(method)) {
        assert.equal(reply.code,sandbox ? "SHARED_ONLY" : "SANDBOX_ONLY",method);
        continue;
      }
      assert.equal(reply.error,undefined,method);
      check(api,spec.type,reply.result,method,false,defs);
      results[method] = reply.result;
    }
    assert.deepEqual(results.system_by_name,results.system);
    assert.deepEqual(results.systems[0],results.system);
    assert.equal(results.systems[2],null);
    assert.deepEqual(results.pilots,[results.pilot,null]);
    assert.equal(results.chart.length,results.catalog.frontier.systems);
    assert.deepEqual(results.within_jumps,[0,...results.lanes]);
    assert.ok(results.has_facility && results.poi.facilities.includes("repair_yard"));
    assert.deepEqual(results.local_travel,{flight_ms:2000,fuel_cost:17});
    assert.equal(results.industry_fee,results.catalog.frontier.recipes.tanker.fee);
    assert.equal(results.industry.slotsPerFacility,results.catalog.frontier.slots);
    assert.equal(await game.system_by_name("unknown"),null);
    await assert.rejects(game.pilots([0,-1]),/Invalid arguments/);
    await assert.rejects(game.systems(["0"]),/Invalid arguments/);
    await assert.rejects(game.local_travel(0,"0/Field","1/Port","kestrel"),/Invalid local flight/);
    await assert.rejects(game.within_jumps(99999,1),/Invalid origin/);
    await assert.rejects(game.steer(0,{turn:2, thrust:0}),/Invalid steering/);
    await assert.rejects(game.submit(0,[]),/Expected 1/);
    await assert.rejects(game.run(0,["Undock"],0),/Invalid pilot or timeout/);
    await assert.rejects(game.run(99999,["Undock"],5000),/Invalid pilot or timeout/);
    await assert.rejects(game.change_queue(99999,"Clear"),/Unknown pilot/);
  } finally { game.close(); }
}
// Keep low-level JavaScript additions from silently bypassing the contract.
// Connection lifecycle and raw transport hooks are owned by the session.
async function checkSurface(cwd,api,target,sandbox) {
  const game = sandbox
    ? await (await import(cwd+"/client.mjs")).connect(target,()=>{})
    : (await import(cwd+"/local.mjs")).local(target);
  try {
    await game.ready;
    const aliases = {
      waitFor:"wait_change", fresh:"sync_status", orgId:"sync_status",
      drillSeed:"catalog",version:"chart_version", get:"system", size:"chart", jumpLanes:"lanes",
      intelligence:"intel", fee:"industry_fee", travel:"local_travel"
    };
    const requireMethod = (key, method) =>
      assert.ok(Object.hasOwn(api.methods,method), "Missing SDK coverage for "+key);
    const snake = key => key.replace(/[A-Z]/g,c=>"_"+c.toLowerCase());
    for (const key of Object.keys(game)) {
      if (["ready","close","request","galaxy"].includes(key)) continue;
      requireMethod(key,["waitFor","fresh","orgId"].includes(key) ? aliases[key] : snake(key));
    }
    const {galaxy} = game;
    for (const key of [...Object.keys(galaxy),...Object.keys(galaxy.systems)])
      requireMethod(key,aliases[key] ?? snake(key));
    const home = galaxy.systems.get(0);
    for (const key of Object.keys(home)) {
      if (Object.hasOwn(api.models.StarSystem,key)) continue;
      // POI groups are views over the same sites, available by kind/dockable.
      if (["structures","stations","fuelDepot","asteroidBelts","planets","moons"].includes(key))
        continue;
      requireMethod(key,aliases[key] ?? snake(key));
    }
    for (const key of Object.keys(home.industry))
      if (!Object.hasOwn(api.models.Industry,key)) requireMethod(key,aliases[key] ?? snake(key));
    for (const p of home.pois)
      for (const key of Object.keys(p))
        assert.ok(Object.hasOwn(api.models.Poi,key),"Undeclared POI field "+key);
  } finally { game.close(); }
}
