// Run with the toolchains listed in viewer/sdk.md. Use an isolated sandbox
// per controller plus a read-only Org session for shared-only operations.
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from "node:fs";
import {resolve} from "node:path";
import {server} from "./world.mjs";
import {connect} from "../examples/client.mjs";
import {calls, verify} from "./sdk-scenario.mjs";

const exe = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/Offworld");
const cwd = mkdtempSync(resolve("target/conformance-"));
const db = cwd+"/shared.sqlite";
const env = {...process.env, LATENT_CLIENT:exe, CARGO_TARGET_DIR:undefined,
  DOTNET_NOLOGO:"1", DOTNET_CLI_TELEMETRY_OPTOUT:"1"};
const save = (name, data) => writeFileSync(cwd+"/"+name, data);
const read = name => JSON.parse(readFileSync(cwd+"/"+name));
const run = (cmd, ...args) => execFileSync(cmd,args,{
  cwd,env,encoding:"utf8",timeout:120000,maxBuffer:16*1024*1024
}).trim();
const {observer} = JSON.parse(execFileSync(exe,["create-shared","observer"],{
  env:{...env,AGENTIC_DB:db}
}));
const host = server(db,{AGENTIC_BIN:exe});
try {
  run(exe,"--export-sdk");
  run("python3","-m","zipfile","-e","offworld-sdk.zip",".");
  const languages = new Set(Object.keys(read("languages.json")));
  const api = read("api.json"), methods = read("methods.json"), defs = read("results.schema.json").$defs;
  const code = language => calls(api,methods,language);
  env.SHARED = cwd+"/session.json";
  save("session.json",JSON.stringify({url:await host.ready,token:observer,scope:{mode:"observe"}}));
  async function probe(name,...args) {
    assert.ok(languages.delete(name), name);
    const world = server(cwd+"/"+name+".sqlite",{AGENTIC_BIN:exe});
    try {
      env.WORLD = await world.ready;
      const game = await connect(env.WORLD,()=>{});
      try {
        const expected = game.galaxy.systems.withinJumps("New Sol",2).map(s=>s.id);
        verify(api,name,run(...args),expected,defs);
        const {pilots} = await game.request("state");
        assert.ok(pilots[0].revision>=9 && pilots[0].revision<=10);
      } finally { game.close(); }
      console.log("PASS",name,Object.keys(api.methods).length,"methods");
    } finally { await world.stop(); }
  }
  save("probe.mjs",`import {openSession} from "./session.mjs";
const g=await openSession(process.env.WORLD), s=await openSession(process.env.SHARED);
try {
${code("JavaScript")}
} finally {g.close();s.close()}`);
  await probe("JavaScript","node","probe.mjs");
  save("probe.mts",`import {connect} from "./client.mts";
const g=await connect(process.env.WORLD!), s=await connect(process.env.SHARED!);
try {
${code("TypeScript")}
} finally {g.close();s.close()}`);
  await probe("TypeScript","node","probe.mts");
  await probe("Python","python3","-c",`import os,json,offworld
with offworld.Client(os.environ['WORLD']) as g, offworld.Client(os.environ['SHARED']) as s:
${code("Python")}`);
  await probe("Ruby","ruby","-r./offworld","-e",`Offworld.open(ENV["WORLD"]) do |g|
Offworld.open(ENV["SHARED"]) do |s|
${code("Ruby")}
end
end`);
  await probe("PHP","php","-r",`require "Offworld.php";
$g=new Offworld(getenv("WORLD")); $s=new Offworld(getenv("SHARED"));
${code("PHP")}`);
  await probe("Perl","perl","-I.","-MOffworld","-MJSON::PP","-e",`
my $g=Offworld->new($ENV{WORLD});my $s=Offworld->new($ENV{SHARED});
${code("Perl")}`);
  await probe("Bash","bash","-ec",`source offworld.bash; offworld_open "$WORLD"
${code("Bash")}
offworld_close`);
  const flags = run("pkg-config","--cflags","--libs","lua","json-c").split(/\s+/);
  // Round-trip the actual decoded Lua values via the binding's own JSON encoder.
  save("probe.c",`#include "offworld_native.c"
int luaopen_probe(lua_State *L) {
    json_object *a=json_object_new_array();
    if (lua_isnil(L,1)) lua_pushliteral(L,"null");
    else {
        append(L,1,a,NULL,0);
        lua_pushstring(L,json_object_to_json_string_ext(json_object_array_get_idx(a,0),JSON_C_TO_STRING_PLAIN));
    }
    json_object_put(a);
    return 1;
}`);
  run("cc","-shared","-fPIC","probe.c","-o","offworld_native.so",...flags);
  await probe("Lua","lua","-e",`local sdk=require("offworld")
local encode=assert(package.loadlib("./offworld_native.so","luaopen_probe"))
local g <close> = sdk.open(os.getenv("WORLD"))
local s <close> = sdk.open(os.getenv("SHARED"))
${code("Lua")}`);
  const emit = "void emit(json_object *v){puts(json_object_to_json_string_ext(v,JSON_C_TO_STRING_PLAIN));}";
  save("probe.c",`#include "offworld.h"
${emit}
int main(void) {
    ls_client g,s;
    if(ls_open(&g,getenv("WORLD")) || ls_open(&s,getenv("SHARED"))) return 1;
${code("C")}
    ls_close(&g);ls_close(&s);
}`);
  run("cc","probe.c","-o","cprobe",...flags);
  await probe("C","./cprobe");
  save("probe.cpp",`#include "offworld.hpp"
${emit}
int main(){offworld::Client g(getenv("WORLD")),s(getenv("SHARED"));
${code("C++")}
}`);
  run("c++","probe.cpp","-o","cppprobe",...flags);
  await probe("C++","./cppprobe");
  save("probe.nim",`import std/[json,os], offworld
let g = openClient(getEnv("WORLD"))
let s = openClient(getEnv("SHARED"))
${code("Nim")}
g.close()
s.close()`);
  run("nim","c","--hints:off","probe.nim");
  await probe("Nim","./probe");
  save("rust/src/main.rs",`fn main() {
    let mut g = offworld_sdk::Client::new(&std::env::var("WORLD").unwrap()).unwrap();
    let mut s = offworld_sdk::Client::new(&std::env::var("SHARED").unwrap()).unwrap();
    assert_eq!(g.system_by_name_typed("New Sol").unwrap().unwrap().id,0);
${code("Rust")}
}`);
  await probe("Rust","cargo","run","--offline","--quiet","--manifest-path","rust/Cargo.toml");
  save("go/probe.go",`package main
import ("os";"encoding/json";"offworld.local/sdk/offworld")
func emit(v any,e error){if e!=nil {panic(e)};if e=json.NewEncoder(os.Stdout).Encode(v);e!=nil {panic(e)}}
func main(){
    g,e:=offworld.Open(os.Getenv("WORLD"));if e!=nil {panic(e)};defer g.Close()
    s,e:=offworld.Open(os.Getenv("SHARED"));if e!=nil {panic(e)};defer s.Close()
    home,e:=g.SystemByNameTyped("New Sol");if e!=nil || home.Name!="New Sol" {panic("lookup")}
${code("Go")}
}`);
  execFileSync("go",["build","-o","../goprobe","probe.go"],{cwd:cwd+"/go",env,timeout:120000});
  await probe("Go","./goprobe");

  const cp = ".:" + (env.GSON_JAR ?? "/usr/share/java/gson.jar");
  save("Probe.java",`class Probe {
    public static void main(String[] args) throws Exception {
        try (var g=new Offworld(System.getenv("WORLD"));var s=new Offworld(System.getenv("SHARED"))) {
            if (s.orderTyped("absent") != null) throw new AssertionError();
            if (!g.systemByNameTyped("New Sol").name.equals("New Sol")) throw new AssertionError();
${code("Java")}
        }
    }
}`);
  run("javac","-cp",cp,"Offworld.java","Probe.java");
  await probe("Java","java","-cp",cp,"Probe");
  save("K.kt",`fun main() { Offworld(System.getenv("WORLD")).use { g ->
Offworld(System.getenv("SHARED")).use { s ->
check(s.orderTyped("absent") == null)
${code("Kotlin")}
} } }`);
  run("kotlinc","-cp",cp,"K.kt","-d",".");
  await probe("Kotlin","kotlin","-cp",cp,"KKt");
  save("S.scala",`object S extends App {
val g=new Offworld(System.getenv("WORLD"))
val s=new Offworld(System.getenv("SHARED"))
try {
assert(s.orderTyped("absent") == null)
${code("Scala")}
} finally {g.close();s.close()} }`);
  run("scalac","-cp",cp,"S.scala");
  await probe("Scala","scala","-cp",cp,"S");
  await probe("Groovy","groovy","-cp",cp,"-e",`
def g=new Offworld(System.getenv("WORLD"))
def s=new Offworld(System.getenv("SHARED"))
try {
assert s.orderTyped("absent") == null
${code("Groovy")}
} finally { g.close();s.close() }`);
  await probe("Clojure","java","-cp",cp+":"+(env.CLOJURE_CP ?? "/usr/share/java/clojure.jar"),"clojure.main","-e",
    `(with-open [g (Offworld. (System/getenv "WORLD")) s (Offworld. (System/getenv "SHARED"))]
(assert (nil? (.orderTyped s "absent")))
${code("Clojure")})`);

  run("dotnet","build","dotnet/Offworld.csproj","--nologo","-p:NuGetAudit=false","-o","lib");
  const dll = resolve(cwd,"lib/Offworld.dll");
  await probe("PowerShell","pwsh","-NoProfile","-Command",`$ErrorActionPreference = "Stop"
Add-Type -Path ./lib/Offworld.dll
$g = [Offworld]::new($env:WORLD)
$s = [Offworld]::new($env:SHARED)
try {
${code("PowerShell")}
} finally { $g.Dispose();$s.Dispose() }`);
  const programs = {
    "C#":["cs",`using System;
using var g=new Offworld(Environment.GetEnvironmentVariable("WORLD"));
using var s=new Offworld(Environment.GetEnvironmentVariable("SHARED"));
if(g.SystemByNameTyped("New Sol").Name!="New Sol") throw new Exception();
${code("C#")}`],
    "F#":["fs",`open System
[<EntryPoint>]
let main _ =
    use g = new Offworld(Environment.GetEnvironmentVariable("WORLD"))
    use s = new Offworld(Environment.GetEnvironmentVariable("SHARED"))
${code("F#")}
    0`],
    "Visual Basic":["vb",`Module Program
    Sub Main()
        Using g As New Offworld(System.Environment.GetEnvironmentVariable("WORLD")), s As New Offworld(System.Environment.GetEnvironmentVariable("SHARED"))
${code("Visual Basic")}
        End Using
    End Sub
End Module`]
  };
  for (const [name,[ext,source]] of Object.entries(programs)) {
    save("Probe."+ext,source);
    save("Probe."+ext+"proj",`<Project Sdk="Microsoft.NET.Sdk">
      <PropertyGroup><TargetFramework>net8.0</TargetFramework><OutputType>Exe</OutputType>
      <EnableDefaultCompileItems>false</EnableDefaultCompileItems></PropertyGroup>
      <ItemGroup><Compile Include="Probe.${ext}"/><Reference Include="Offworld"><HintPath>${dll}</HintPath></Reference></ItemGroup>
    </Project>`);
    run("dotnet","build","Probe."+ext+"proj","--nologo","-p:NuGetAudit=false","-o","compiled");
    await probe(name,"dotnet","compiled/Probe.dll");
  }
  assert.deepEqual([...languages],[]);
} finally {
  await host.stop();
  rmSync(cwd,{recursive:true,force:true});
}
