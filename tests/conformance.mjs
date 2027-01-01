// Run against the exported SDK. Every listed language has to execute the same
// multi-hop query, including languages that share a JVM or CLR implementation.
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from "node:fs";
import {resolve} from "node:path";
import {server} from "./world.mjs";
import {connect} from "../examples/client.mjs";

const exe = resolve(process.env.AGENTIC_BIN ?? "target/steam-linux/LatentSpace");
const cwd = mkdtempSync(resolve("target/conformance-"));
const host = server(cwd+"/world.sqlite", {AGENTIC_BIN:exe});
const env = {...process.env, LATENT_CLIENT:exe, CARGO_TARGET_DIR:undefined,
  DOTNET_NOLOGO:"1", DOTNET_CLI_TELEMETRY_OPTOUT:"1"};
const save = (name, data) => writeFileSync(cwd+"/"+name, data);
const run = (cmd, ...args) => execFileSync(cmd,args,{cwd,env,encoding:"utf8",timeout:120000}).trim();
try {
  run(exe,"--export-sdk");
  run("python3","-m","zipfile","-e","latent-space-sdk.zip",".");
  const languages = new Set(Object.keys(JSON.parse(readFileSync(cwd+"/languages.json"))));
  env.WORLD = (await host.ready).replace(/ws$/, "watch");
  const game = await connect(env.WORLD,()=>{});
  const expected = game.galaxy.systems.withinJumps("New Sol",2).map(s=>s.id);
  game.close();
  function probe(name,...args) {
    assert.ok(languages.delete(name), name);
    assert.deepEqual(JSON.parse(run(...args)),expected,name);
    console.log("PASS",name);
  }
  save("probe.mjs",`import {openSession} from "./session.mjs";
const g=await openSession(process.env.WORLD);
try {console.log(JSON.stringify(await g.within_jumps(0,2)))} finally {g.close()}`);
  probe("JavaScript","node","probe.mjs");
  save("probe.mts",`import {connect} from "./client.mts";
const g=await connect(process.env.WORLD!);
try {const ids:number[]=await g.within_jumps(0,2);console.log(JSON.stringify(ids))} finally {g.close()}`);
  probe("TypeScript","node","probe.mts");
  probe("Python","python3","-c",`import os,json,latent_space
with latent_space.Client(os.environ['WORLD']) as g: print(json.dumps(g.within_jumps(0,2)))`);
  probe("Ruby","ruby","-r./latent_space","-e",'LatentSpace.open(ENV["WORLD"]) {|g| puts JSON.generate(g.within_jumps(0,2))}');
  probe("PHP","php","-r",'require "LatentSpace.php"; echo json_encode((new LatentSpace(getenv("WORLD")))->withinJumps(0,2));');
  probe("Perl","perl","-I.","-MLatentSpace","-MJSON::PP","-e",'print encode_json(LatentSpace->new($ENV{WORLD})->within_jumps(0,2))');
  probe("Bash","bash","-ec",'source latent.bash; latent_open "$WORLD"; latent_within_jumps 0 2; latent_close');
  const flags = run("pkg-config","--cflags","--libs","lua","json-c").split(/\s+/);
  run("cc","-shared","-fPIC","latent_native.c","-o","latent_native.so",...flags);
  probe("Lua","lua","-e",'local g=require("latent_space").open(os.getenv("WORLD")); print("["..table.concat(g:within_jumps(0,2),",").."]"); g:close()');
  save("probe.c",`#include "latent.h"
int main(void) {
    ls_client g;
    if(ls_open(&g,getenv("WORLD"))) return 1;
    json_object *v=ls_within_jumps(&g,0,2);
    if(!v) return 2;
    puts(json_object_to_json_string(v));
    json_object_put(v);
    ls_close(&g);
}`);
  run("cc","probe.c","-o","cprobe",...flags);
  probe("C","./cprobe");
  save("probe.cpp",`#include "latent.hpp"
int main(){latent::Client g(getenv("WORLD"));puts(json_object_to_json_string(g.within_jumps(0,2).get()));}`);
  run("c++","probe.cpp","-o","cppprobe",...flags);
  probe("C++","./cppprobe");
  save("probe.nim",`import std/[json,os], latent_space
let g = openClient(getEnv("WORLD"))
echo g.withinJumps(0,2)
g.close()`);
  run("nim","c","--hints:off","probe.nim");
  probe("Nim","./probe");
  save("rust/src/main.rs",`fn main() {
    let mut g = latent_space_sdk::Client::new(&std::env::var("WORLD").unwrap()).unwrap();
    assert_eq!(g.system_by_name_typed("New Sol").unwrap().unwrap().id,0);
    println!("{:?}",g.within_jumps_typed(0,2).unwrap());
}`);
  probe("Rust","cargo","run","--offline","--quiet","--manifest-path","rust/Cargo.toml");
  save("go/probe.go",`package main
import ("os";"encoding/json";"latent.local/sdk/latent")
func main(){
    g,e:=latent.Open(os.Getenv("WORLD"));if e!=nil {panic(e)};defer g.Close()
    s,e:=g.SystemByNameTyped("New Sol");if e!=nil || s.Name!="New Sol" {panic("lookup")}
    ids,e:=g.WithinJumpsTyped(0,2);if e!=nil {panic(e)}
    json.NewEncoder(os.Stdout).Encode(ids)
}`);
  execFileSync("go",["build","-o","../goprobe","probe.go"],{cwd:cwd+"/go",env,timeout:120000});
  probe("Go","./goprobe");

  const cp = ".:" + (env.GSON_JAR ?? "/usr/share/java/gson.jar");
  save("Probe.java",`class Probe {
    public static void main(String[] args) throws Exception {
        try (var g=new LatentSpace(System.getenv("WORLD"))) {
            if (!g.systemByNameTyped("New Sol").name.equals("New Sol")) throw new AssertionError();
            System.out.println(java.util.Arrays.toString(g.withinJumpsTyped(0,2)));
        }
    }
}`);
  run("javac","-cp",cp,"LatentSpace.java","Probe.java");
  probe("Java","java","-cp",cp,"Probe");
  save("K.kt",'fun main() { LatentSpace(System.getenv("WORLD")).use { println(it.withinJumps(0,2)) } }');
  run("kotlinc","-cp",cp,"K.kt","-d",".");
  probe("Kotlin","kotlin","-cp",cp,"KKt");
  save("S.scala",'object S extends App { val g=new LatentSpace(System.getenv("WORLD")); try println(g.withinJumps(0,2)) finally g.close() }');
  run("scalac","-cp",cp,"S.scala");
  probe("Scala","scala","-cp",cp,"S");
  probe("Groovy","groovy","-cp",cp,"-e",'def g=new LatentSpace(System.getenv("WORLD")); try { println g.withinJumps(0,2) } finally { g.close() }');
  probe("Clojure","java","-cp",cp+":"+(env.CLOJURE_CP ?? "/usr/share/java/clojure.jar"),"clojure.main","-e",
    '(with-open [g (LatentSpace. (System/getenv "WORLD"))] (println (str (.withinJumps g 0 2))))');

  run("dotnet","build","dotnet/LatentSpace.csproj","--nologo","-p:NuGetAudit=false","-o","lib");
  const dll = resolve(cwd,"lib/LatentSpace.dll");
  probe("PowerShell","pwsh","-NoProfile","-Command",`Add-Type -Path ./lib/LatentSpace.dll
$g = [LatentSpace]::new($env:WORLD)
try { $g.WithinJumps(0,2).GetRawText() } finally { $g.Dispose() }`);
  const programs = {
    "C#":["cs",`using System;
using var g=new LatentSpace(Environment.GetEnvironmentVariable("WORLD"));
if(g.SystemByNameTyped("New Sol").Name!="New Sol") throw new Exception();
Console.WriteLine(System.Text.Json.JsonSerializer.Serialize(g.WithinJumpsTyped(0,2)));`],
    "F#":["fs",`open System
[<EntryPoint>]
let main _ =
    use g = new LatentSpace(Environment.GetEnvironmentVariable("WORLD"))
    printfn "%s" (g.WithinJumps(0L,2L).GetRawText())
    0`],
    "Visual Basic":["vb",`Module Program
    Sub Main()
        Using g As New LatentSpace(System.Environment.GetEnvironmentVariable("WORLD"))
            System.Console.WriteLine(g.WithinJumps(0,2).GetRawText())
        End Using
    End Sub
End Module`]
  };
  for (const [name,[ext,code]] of Object.entries(programs)) {
    save("Probe."+ext,code);
    save("Probe."+ext+"proj",`<Project Sdk="Microsoft.NET.Sdk">
      <PropertyGroup><TargetFramework>net8.0</TargetFramework><OutputType>Exe</OutputType>
      <EnableDefaultCompileItems>false</EnableDefaultCompileItems></PropertyGroup>
      <ItemGroup><Compile Include="Probe.${ext}"/><Reference Include="LatentSpace"><HintPath>${dll}</HintPath></Reference></ItemGroup>
    </Project>`);
    run("dotnet","build","Probe."+ext+"proj","--nologo","-p:NuGetAudit=false","-o","compiled");
    probe(name,"dotnet","compiled/Probe.dll");
  }
  assert.deepEqual([...languages],[]);
} finally {
  await host.stop();
  rmSync(cwd,{recursive:true,force:true});
}
