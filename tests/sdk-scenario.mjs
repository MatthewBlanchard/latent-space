// A fresh sandbox per controller. The single enqueue and bulk retry must have
// one receipt. Undock completion advances the revision to 2 before the edit.
import assert from "node:assert/strict";
import {check} from "./contract.mjs";

const actions = ["Undock"];
const batch = {pilot:0, request_id:"flight", actions};
const change = {Replace:["Dock"]};
export const sandbox = {
  sync_status:[], pilot_ids:[], can_control:[0], pilot:[0], pilots:[[0,99999]],
  chart:[], chart_version:[], system:[0], system_by_name:["New Sol"],
  systems:[[0,100,2500]], lanes:[0], within_jumps:[0,2], route:[0,10],
  poi:[0,"0/Port"], has_facility:[0,"shipyard"], industry:[0],
  industry_fee:[0,"tanker"], local_travel:[0,"0/Field","0/Outpost","longhaul"],
  travel:["kestrel"], refuel_quote:[0], discovery:[0], catalog:[],
  frontier:[], rules:[], star:[0], state:[], station:["NewSol"],
  exchange:[0,"Port"], facility:["repair_yard"], mining_trip:[],
  prepare_batch:[0,actions], prepare_edit:[0,2,change], start_updates:[],
  queue:[0,batch.request_id,actions], queue_many:[[batch]],
  wait_change:["0",5000], wait_idle:[0,1,5000], wait_updates:[5000],
  intel:[0], inspect_queue:[0],
  edit_queue:[{pilot:0,request_id:"return",revision:2,change}],
  submit:[0,["Undock"]], steer:[0,{turn:-0.25,thrust:0.5}], asteroids:[0,1000],
  run:[0,["Dock"],10000],
  change_queue:[0,{Replace:["Undock"]}]
};
export const shared = {
  book:["0/Port"], account:[0,"Port",1], order:["absent"], contract:["absent"],
  org_storage:["Port"], personal_storage:["Port",0], depot_owner:[100]
};

export function verify(api, language, stdout, expected, defs=null) {
  const names = [...Object.keys(sandbox),...Object.keys(shared)];
  assert.deepEqual(names.toSorted(),Object.keys(api.methods).sort());
  assert.deepEqual(Object.keys(shared).sort(),api.shared_only.toSorted());
  const lines = stdout.split("\n");
  assert.equal(lines.length,names.length,language);
  const results = {};
  for (const [i,key] of names.entries()) {
    const value = JSON.parse(lines[i]);
    check(api,api.results[key].type,value,language+"."+key,language==="PHP",defs);
    results[key]=value;
  }
  const r=results;
  assert.deepEqual(r.within_jumps,expected);
  assert.deepEqual(r.pilots,[r.pilot,null]);
  assert.deepEqual(r.system_by_name,r.system);
  assert.equal(r.systems.length,3);
  assert.deepEqual(r.systems[0],r.system);
  assert.equal(r.systems[2],null);
  assert.equal(r.systems[1].id,100);
  assert.equal(r.system.name,"New Sol");
  assert.equal(r.chart.length,2500);
  assert.deepEqual(r.chart[0].lanes,r.lanes);
  assert.equal(r.route.at(-1),10);
  assert.ok(r.has_facility && r.poi.facilities.includes("repair_yard"));
  assert.equal(r.industry_fee,r.rules.recipes.tanker.fee);
  assert.deepEqual(r.local_travel,{flight_ms:2000,fuel_cost:17});
  assert.deepEqual(r.prepare_edit.change,change);
  assert.deepEqual(r.prepare_batch.actions,actions);
  assert.deepEqual(r.queue_many,[{accepted:r.queue}]);
  assert.equal(r.queue.request_id,batch.request_id);
  assert.notEqual(r.wait_change.cursor,r.start_updates.cursor);
  assert.ok(!r.wait_idle.docked && r.intel.live);
  assert.ok(!r.wait_updates.reset && r.wait_updates.events.length);
  assert.equal(r.inspect_queue.revision,2);
  assert.equal(r.edit_queue.revision,3);
  assert.deepEqual(r.edit_queue.edit,sandbox.edit_queue[0]);
  assert.equal(r.submit.pilot,0);
  assert.deepEqual(r.submit.actions,["Undock"]);
  assert.ok(r.submit.revision >= 4);
  assert.deepEqual(r.asteroids,[]);
  assert.deepEqual(r.steer.actions,[{Frontier:{Steer:sandbox.steer[1]}}]);
  assert.ok(r.run.docked && !r.run.paused && !r.run.pending);
  assert.ok(r.change_queue.revision > r.run.revision);
  assert.deepEqual(r.change_queue.edit.change,{Replace:["Undock"]});
  assert.equal(r.order,null);
  assert.equal(r.contract,null);
  assert.equal(Object.keys(r.org_storage).length,0);
  assert.equal(Object.keys(r.personal_storage).length,0);
}

const json = JSON.stringify;
function lua(value) {
  if (Array.isArray(value)) return "{"+value.map(lua).join(",")+"}";
  if (typeof value==="object")
    return "{"+Object.entries(value).map(([k,v])=>k+"="+lua(v)).join(",")+"}";
  return json(value);
}

// Produce calls to the exported, named methods (never the generic dispatch
// escape hatch). Keep the argument fixtures independent of the generator.
function literal(language,kind,v) {
  const raw = json(v), quoted = json(raw);
  if (language==="Bash") return "'"+(kind==="string" ? v : raw)+"'";
  if (language==="Lua") return lua(v);
  if (typeof v!=="object") {
    if (kind==="number" && ["Kotlin","F#","Groovy","Scala"].includes(language)) return raw+"L";
    return raw;
  }
  if (kind==="ids") {
    const a=v.join(",");
    switch(language) {
      case "Rust":return "&"+raw;
      case "Go":return "[]uint64{"+a+"}";
      case "Java":return "new long[]{"+a+"}";
      case "Groovy":return "("+raw+" as long[])";
      case "Kotlin":return "longArrayOf("+a+")";
      case "Scala":return "Array[Long]("+a+")";
      case "Clojure":return "(long-array "+raw+")";
      case "PowerShell":return "[long[]]@("+a+")";
      case "Visual Basic":return "New Long(){"+a+"}";
      case "F#":return "[|"+v.map(x=>x+"L").join(";")+"|]";
      case "C#":return "new long[]{"+a+"}";
    }
  }
  switch(language) {
    case "Ruby":return "JSON.parse("+quoted+")";
    case "PHP":return "json_decode("+quoted+")";
    case "Perl":return "decode_json("+quoted+")";
    case "Nim":return "parseJson("+quoted+")";
    case "C": case "C++":return "arg";
    case "Go":return "json.RawMessage("+quoted+")";
    case "Rust":return "serde_json::json!("+raw+")";
    case "Clojure":return "(com.google.gson.JsonParser/parseString "+quoted+")";
    case "Kotlin": case "Groovy": case "Java": case "Scala":
      return "com.google.gson.JsonParser.parseString("+quoted+")";
    case "PowerShell":return "([System.Text.Json.JsonDocument]::Parse('"+raw+"').RootElement)";
    case "Visual Basic":return 'System.Text.Json.JsonDocument.Parse("'+raw.replaceAll('"','""')+'").RootElement';
    case "F#": case "C#":return "System.Text.Json.JsonDocument.Parse("+quoted+").RootElement";
    default:return raw;
  }
}

export function calls(api,methods,language) {
  function block(client, cases) {
    return Object.entries(cases).map(([key,values])=>{
      const name = language==="JavaScript" ? key : methods[key][language];
      const args = values.map((v,i)=>literal(language,api.methods[key][i].split(":")[1],v));
      const list = args.join(",");
      const call = client+"."+name+"("+list+")";
      // Exercise native decoders on the same reads. Never duplicate writes,
      // consume the event buffer twice or allocate a second request ID.
      const decode = api.results[key].access==="cache" || ["inspect_queue","state","star"].includes(key);
      const typed = client+"."+name+"Typed("+list+")";
      switch(language) {
        case "TypeScript": case "JavaScript":return 'console.log(JSON.stringify(await '+call+'));';
        case "Python":return '    print(json.dumps('+call+'))';
        case "Ruby":return 'puts JSON.generate('+call+')';
        case "PHP":return 'echo json_encode($'+client+'->'+name+'('+list+'), JSON_THROW_ON_ERROR), "\\n";';
        case "Perl":return 'print encode_json($'+client+'->'+name+'('+list+')), "\\n";';
        case "Bash":return name+" "+args.join(" ");
        case "Lua":return 'print(encode('+client+':'+name+'('+list+')))';
        case "Nim":return 'echo '+call;
        case "C": case "C++": {
          const arg = values.find(v=>typeof v==="object");
          const setup = arg ? 'json_object *arg=json_tokener_parse('+json(json(arg))+');' : '';
          const result = language==="C" ?
            'json_object *v='+name+'(&'+client+(list?','+list:'')+'); if (*'+client+'.error) return 2; emit(v); json_object_put(v);' :
            'emit('+call+'.get());';
          return '{'+setup+result+(arg?'json_object_put(arg);':'')+'}';
        }
        case "Go":return (decode?'if _,err:='+typed+'; err!=nil {panic(err)}\n':'')+'emit('+call+')';
        case "Rust":return (decode?'let _ = '+client+'.'+name+'_typed('+list+').unwrap();\n':'')+
          'println!("{}",'+call+'.unwrap());';
        case "Java":return (decode?typed+';':'')+'System.out.println('+call+');';
        case "Scala": case "Kotlin": case "Groovy":return 'println('+call+')';
        case "Clojure":return '(println (str (.'+name+' '+client+' '+args.join(" ")+')))';
        case "PowerShell":return '$'+call+'.GetRawText()';
        case "C#":return (decode?typed+';':'')+'Console.WriteLine('+call+'.GetRawText());';
        case "F#":return '    printfn "%s" ('+call+'.GetRawText())';
        case "Visual Basic":return 'System.Console.WriteLine('+call+'.GetRawText())';
        default: throw Error(language);
      }
    }).join("\n");
  }
  return block("g",sandbox)+"\n"+(language==="Bash"?'astraorba_close\nastraorba_open "$SHARED"\n':"")+block("s",shared);
}
