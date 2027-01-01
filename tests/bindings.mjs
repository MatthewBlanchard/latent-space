import { testKey } from "./intent.mjs";
// Additional toolchains for tests/languages.mjs --all. Each controller sees
// the same permission boundary and retries one identical gameplay operation.
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {writeFileSync} from "node:fs";
import {DatabaseSync} from "node:sqlite";
import {trip} from "../examples/client.mjs";

export function bindings(cwd, dataHome, reader, writer) {
  const batch = JSON.stringify([{pilot:0,request_id:testKey("lang-1"),actions:trip}]);
  const save = (name, source) => writeFileSync(cwd+"/"+name,source);
  const run = (command,...args) => execFileSync(command,args,{
    cwd,timeout:90000,env:{...process.env,XDG_DATA_HOME:dataHome,LATENT_CLIENT:undefined},encoding:"utf8"
  });
  save("Probe.csproj",`<Project Sdk="Microsoft.NET.Sdk">
    <PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net8.0</TargetFramework><EnableDefaultCompileItems>false</EnableDefaultCompileItems></PropertyGroup>
    <ItemGroup><Compile Include="Program.cs" /><Compile Include="LatentSpace.cs" /></ItemGroup>
  </Project>`);
  save("Program.cs",`
using System;
using System.Text.Json;
using var game = new LatentSpace(args[0]);
Console.WriteLine(game.CanControl(0).GetBoolean()
    ? game.QueueMany(JsonSerializer.Deserialize<JsonElement>(args[1]))
    : game.InspectQueue(0));`);
  run("dotnet","build","Probe.csproj","--nologo","-p:NuGetAudit=false","-o","compiled-net");
  save("go/main.go",`package main
import ("encoding/json"; "os"; "latent.local/sdk/latent")
func main() {
    game,err := latent.Open(os.Args[1])
    if err != nil { panic(err) }
    defer game.Close()
    allowed,err := game.CanControl(0)
    if err != nil { panic(err) }
    var result any
    if allowed == true { result,err = game.QueueMany(json.RawMessage(os.Args[2])) } else {
        result,err = game.InspectQueue(0)
    }
    if err != nil { panic(err) }
    json.NewEncoder(os.Stdout).Encode(result)
}`);
  execFileSync("go",["build","-o","../go-probe","."],{cwd:cwd+"/go",timeout:90000});
  const commands = [["dotnet","compiled-net/Probe.dll"],["./go-probe"]];
  for (const cmd of commands) {
    const queue = JSON.parse(run(...cmd,reader,batch));
    assert.equal(queue.pilot,0);
    assert.deepEqual(queue.entries,[]);
  }
  // Lose the first acknowledgement, then retry from independent controllers.
  execFileSync(dataHome+"/latent-space/sdk-v1",["--sdk",writer],{
    cwd,timeout:10000,stdio:["pipe","ignore","pipe"],
    input:JSON.stringify({method:"queue_many",args:[JSON.parse(batch)]})+"\n"
  });
  const db = new DatabaseSync(cwd+"/shared.sqlite",{readOnly:true});
  const rows = db.prepare("SELECT cursor,revision FROM receipts WHERE pilot=0").all();
  assert.equal(rows.length, 1);
  const [committed] = rows;
  db.close();
  assert.ok(committed);
  let receipt;
  for (const cmd of commands) {
    const result = JSON.parse(run(...cmd,writer,batch));
    assert.equal(result[0].accepted.request_id,testKey("lang-1"));
    assert.equal(result[0].accepted.cursor,committed.cursor);
    assert.equal(result[0].accepted.revision,committed.revision);
    receipt ??= result;
    assert.deepEqual(result,receipt);
    console.log("PASS",cmd.join(" "),"read-only inspection and shared order receipt");
  }
  return batch;
}
