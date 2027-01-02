#[path = "models.rs"]
mod models;
use astraorba::{
    Failure,
    store::{Batch, Edit},
};
use models::{Language::*, js_builders, py_builders, records, ty, wire_defs, wire_docs};
use std::{
    io::{Cursor, Write},
    sync::LazyLock,
};

// Build once on first export. The schema uses the actual deserialization types.
pub static SDK: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, data: &str| {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    };

    macro_rules! files {
        ($dir:literal, $($file:literal),+ $(,)?) => {
            $(add($file, include_str!(concat!($dir, $file)));)+        }
    }
    files!(
        "../examples/",
        "block.mjs",
        "client.mjs",
        "fields.mjs",
        "fleet.mjs",
        "galaxy.mjs",
        "steering.mjs",
        "market.mjs",
        "local.mjs",
        "money.mjs",
        "trip.mjs",
        "wire.mjs",
    );
    files!(
        "",
        "api.json",
        "astraorba_native.c",
        "stdio.mjs",
        "line.mjs",
        "session.mjs",
    );
    // One entry identifies the binding and optional controller and drives both the agent
    // catalog and the language spellings for every method in api.json.
    enum Style {
        Snake,
        Camel,
        Pascal,
        Shell,
        C,
        Js,
    }
    use Style::*;
    let languages = [
        (
            "Python",
            Snake,
            "astraorba.py",
            Some(("trips/trip.py", include_str!("trips/trip.py"))),
        ),
        (
            "JavaScript",
            Js,
            "session.mjs",
            Some(("trips/trip.mjs", include_str!("trips/trip.mjs"))),
        ),
        (
            "TypeScript",
            Snake,
            "client.mts",
            Some(("trips/trip.mts", include_str!("trips/trip.mts"))),
        ),
        (
            "Rust",
            Snake,
            "rust/src/lib.rs",
            Some(("rust/examples/trip.rs", include_str!("trips/trip.rs"))),
        ),
        (
            "Go",
            Pascal,
            "go/astraorba/client.go",
            Some(("go/cmd/trip/main.go", include_str!("trips/trip.go"))),
        ),
        (
            "C#",
            Pascal,
            "AstraOrba.cs",
            Some(("trips/cs/Program.cs", include_str!("trips/cs/Program.cs"))),
        ),
        ("PowerShell", Pascal, "AstraOrba.cs", None),
        ("Nim", Camel, "astraorba.nim", None),
        ("Ruby", Snake, "astraorba.rb", None),
        ("PHP", Camel, "AstraOrba.php", None),
        ("Perl", Snake, "AstraOrba.pm", None),
        ("Bash", Shell, "astraorba.bash", None),
        ("Lua", Snake, "astraorba.lua", None),
        ("C", C, "astraorba.h", None),
        ("C++", Snake, "astraorba.hpp", None),
        ("Java", Camel, "AstraOrba.java", None),
        ("Kotlin", Camel, "AstraOrba.java", None),
        ("Scala", Camel, "AstraOrba.java", None),
        ("Groovy", Camel, "AstraOrba.java", None),
        ("Clojure", Camel, "AstraOrba.java", None),
        ("F#", Pascal, "AstraOrba.cs", None),
        ("Visual Basic", Pascal, "AstraOrba.cs", None),
    ];
    let mut catalog = serde_json::Map::new();
    let mut starters = serde_json::Map::new();
    let mut commands = Vec::new();
    for &(language, _, binding, example) in &languages {
        let tier = if example.is_some() {
            "first-class"
        } else {
            "generated"
        };
        catalog.insert(
            language.to_owned(),
            serde_json::json!({"tier":tier, "binding":binding}),
        );
        let Some((file, source)) = example else {
            continue;
        };
        add(file, source);
        let token = language.to_ascii_lowercase();
        starters.insert(
            language.to_owned(),
            serde_json::json!({
                "source": file,
                "practice": ["bash", "trip.sh", token, "--practice"],
                "sandbox": ["bash", "trip.sh", token]
            }),
        );
        commands.push(token);
    }
    add(
        "languages.json",
        &serde_json::to_string_pretty(&catalog).unwrap(),
    );
    add(
        "starters.json",
        &serde_json::to_string_pretty(&starters).unwrap(),
    );
    add(
        "trip.sh",
        &include_str!("trip.sh.in").replace("@languages@", &commands.join(" ")),
    );
    add(
        "trips/cs/Trip.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net8.0</TargetFramework>
    <EnableDefaultCompileItems>false</EnableDefaultCompileItems>
  </PropertyGroup>
  <ItemGroup>
    <Compile Include="Program.cs" />
    <ProjectReference Include="../../dotnet/AstraOrba.csproj" />
  </ItemGroup>
</Project>
"#,
    );

    add("trips/helm.mjs", include_str!("trips/helm.mjs"));
    add("LICENSE", include_str!("LICENSE"));
    add("rust/LICENSE", include_str!("LICENSE"));
    add("NOTICE", include_str!("NOTICE"));
    add(
        "queue_many.schema.json",
        &serde_json::to_string_pretty(&schemars::schema_for!(Vec<Batch>)).unwrap(),
    );
    add(
        "edit_queue.schema.json",
        &serde_json::to_string_pretty(&schemars::schema_for!(Edit)).unwrap(),
    );
    add(
        "failure.schema.json",
        &serde_json::to_string_pretty(&schemars::schema_for!(Failure)).unwrap(),
    );
    let wire = wire_defs();
    let api: serde_json::Value = serde_json::from_str(include_str!("api.json")).unwrap();
    add(
        "results.schema.json",
        &serde_json::to_string_pretty(&models::result_schema(&api, &wire)).unwrap(),
    );
    let (actions_js, actions_dts) = js_builders(&wire);
    add("actions.mjs", &actions_js);
    add("actions.d.mts", &actions_dts);
    let mut reference = String::from(
        "# Gameplay API\n\nEach entry gives the wire signature, return type, access pattern and scope. See methods.json for language spellings. A question mark means nullable or absent. Arrays preserve order. Types are open to additional fields.\n\n",
    );
    let mut declarations_js = String::from(
        "import type * as Types from './client.mts';\nexport interface Session {\n  call(method: string, args?: unknown[]): Promise<unknown>;\n  close(): void;\n",
    );
    let mut nim = include_str!("astraorba.nim.in").to_owned();
    let mut python = include_str!("astraorba.py").to_owned();
    let mut perl = include_str!("AstraOrba.pm.in").to_owned();
    let mut ts = include_str!("client.mts.in").to_owned();
    let mut rust = include_str!("lib.rs").to_owned() + "\nimpl Client {\n";
    let mut lua = String::from("local Client = require(\"astraorba_native\")\n");
    let mut bash = include_str!("astraorba.bash.in").to_owned();
    let mut methods = serde_json::Map::new();
    let mut ruby = include_str!("astraorba.rb.in").to_owned();
    let mut php = include_str!("AstraOrba.php.in").to_owned();
    let mut java = include_str!("AstraOrba.java.in").to_owned();
    let mut cs = include_str!("AstraOrba.cs.in").to_owned();
    let mut go = include_str!("client.go.in").to_owned();
    let mut c = include_str!("astraorba.h.in").to_owned();
    let mut cpp = include_str!("astraorba.hpp.in").to_owned();
    python = records(&api, &wire, Py) + &py_builders(&wire) + "\n" + &python;
    ts = records(&api, &wire, Ts) + &ts;
    go += &records(&api, &wire, Go);
    cs += &records(&api, &wire, Cs);
    java += &records(&api, &wire, Java);
    let mut rust_models = records(&api, &wire, Rust);
    rust_models += "impl Client {\n";
    assert_eq!(
        api["results"].as_object().unwrap().len(),
        api["methods"].as_object().unwrap().len()
    );
    for (method, params) in api["methods"].as_object().unwrap() {
        let spec = &api["results"][method];
        let result = spec["type"].as_str().unwrap();
        let scope = ["sandbox_only", "shared_only"]
            .into_iter()
            .find(|key| api[*key].as_array().unwrap().iter().any(|m| m == method))
            .unwrap_or("both");
        let args_doc = params
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>()
            .join(", ");
        reference += &format!(
            "### `{method}({args_doc}) → {result}`\n\n{} ({}, {})\n\n",
            spec["description"].as_str().unwrap(),
            spec["access"].as_str().unwrap(),
            scope
        );
        let mut names = vec![];
        let mut py_args = String::new();
        let pascal: String = method
            .split('_')
            .map(|word| word[..1].to_ascii_uppercase() + &word[1..])
            .collect();
        let camel = pascal[..1].to_ascii_lowercase() + &pascal[1..];
        let mut declarations = vec![];
        let mut declarations_dts = vec![];
        let mut nim_sig = String::new();
        let mut go_params = vec![];
        let mut managed = vec![];
        let mut native = vec![];
        let mut shell_types = String::new();
        let mut dollars = String::new();
        let mut c_body = String::new();
        let mut signature = String::new();
        let mut typed_signature = String::new();
        let mut typed_args = vec![];
        for param in params.as_array().unwrap() {
            let (name, kind) = param.as_str().unwrap().split_once(':').unwrap();
            py_args += &format!(
                ", {name}: {}",
                match kind {
                    "number" => "int",
                    "string" => "str",
                    "ids" => "List[int]",
                    "actions" => "List[Action]",
                    "batches" => "List[Batch]",
                    "edit" => "Edit",
                    "change" => "Change",
                    "steering" => "Steering",
                    "array" => "List[Any]",
                    "object" => "Dict[str, Any]",
                    _ => "Any",
                }
            );
            let (typescript, dts_type, rs, rs_typed, golang, jvm, cc, convert) = match kind {
                "number" => (
                    "number",
                    "number",
                    "u64",
                    "u64",
                    "uint64",
                    "long",
                    "uint64_t",
                    "json_object_new_uint64",
                ),
                "string" => (
                    "string",
                    "string",
                    "&str",
                    "&str",
                    "string",
                    "String",
                    "const char *",
                    "json_object_new_string",
                ),
                "ids" => (
                    "number[]",
                    "number[]",
                    "&[u64]",
                    "&[u64]",
                    "[]uint64",
                    "long[]",
                    "json_object *",
                    "json_object_get",
                ),
                "actions" => (
                    "Action[]",
                    "Types.Action[]",
                    "Value",
                    "&[Action]",
                    "any",
                    "Object",
                    "json_object *",
                    "json_object_get",
                ),
                "batches" => (
                    "Batch[]",
                    "Types.Batch[]",
                    "Value",
                    "&[Batch]",
                    "any",
                    "Object",
                    "json_object *",
                    "json_object_get",
                ),
                "edit" => (
                    "Edit",
                    "Types.Edit",
                    "Value",
                    "&Edit",
                    "any",
                    "Object",
                    "json_object *",
                    "json_object_get",
                ),
                "steering" => (
                    "Steering",
                    "Types.Steering",
                    "Value",
                    "&Steering",
                    "any",
                    "Object",
                    "json_object *",
                    "json_object_get",
                ),
                "change" => (
                    "Change",
                    "Types.Change",
                    "Value",
                    "&Change",
                    "any",
                    "Object",
                    "json_object *",
                    "json_object_get",
                ),
                "array" => (
                    "unknown[]",
                    "unknown[]",
                    "Value",
                    "Value",
                    "any",
                    "Object",
                    "json_object *",
                    "json_object_get",
                ),
                "object" => (
                    "object",
                    "object",
                    "Value",
                    "Value",
                    "any",
                    "Object",
                    "json_object *",
                    "json_object_get",
                ),
                _ => panic!("Unknown SDK type {kind}"),
            };
            shell_types.push(if kind == "string" { 's' } else { 'j' });
            let nim_type = match kind {
                "number" => "int64",
                "string" => "string",
                _ => "JsonNode",
            };
            nim_sig.push_str(&format!(", {name}: {nim_type}"));
            go_params.push(format!("{name} {golang}"));
            managed.push(format!("{jvm} {name}"));
            native.push(format!("{cc} {name}"));
            dollars.push_str(&format!(", ${name}"));
            c_body.push_str(&format!(
                "    json_object_array_add(args, {convert}({name}));\n"
            ));
            names.push(name);
            declarations.push(format!("{name}: {typescript}"));
            declarations_dts.push(format!("{name}: {dts_type}"));
            signature.push_str(&format!(", {name}: {rs}"));
            typed_signature.push_str(&format!(", {name}: {rs_typed}"));
            typed_args.push(if rs != rs_typed {
                format!("serde_json::to_value({name}).map_err(io::Error::other)?")
            } else {
                name.to_owned()
            });
        }
        let ts_return = ty(Ts, result, &wire);
        let py_return = ty(Py, result, &wire);
        let rs_return = ty(Rust, result, &wire);
        let go_return = ty(Go, result, &wire);
        let base = result.trim_end_matches(['?', '[', ']']);
        let managed_result = if api["unions"].get(base).is_some() {
            result.replacen(base, "json", 1)
        } else {
            result.to_string()
        };
        let cs_return = ty(Cs, &managed_result, &wire);
        let java_return = ty(Java, &managed_result, &wire);
        let args = names.join(", ");
        let list = if args.is_empty() {
            String::new()
        } else {
            format!(", {args}")
        };
        let go_sig = go_params.join(", ");
        let managed_sig = managed.join(", ");
        let cpp_sig = native.join(", ");
        let c_sig = if native.is_empty() {
            String::new()
        } else {
            format!(", {cpp_sig}")
        };
        let qualified = if api["models"].get(base).is_some()
            || api["unions"].get(base).is_some()
            || wire.contains_key(base)
        {
            ts_return.replace(base, &format!("Types.{base}"))
        } else {
            ts_return.clone()
        };
        declarations_js += &format!(
            "  {method}({}): Promise<{qualified}>;\n",
            declarations_dts.join(", ")
        );
        rust_models += &format!(
            "    pub fn {method}_typed(&mut self{typed_signature}) -> io::Result<{rs_return}> {{\n        serde_json::from_value(self.{method}({})?).map_err(io::Error::other)\n    }}\n",
            typed_args.join(", ")
        );
        go += &format!(
            "\nfunc (c *Client) {pascal}Typed({go_sig}) ({go_return}, error) {{\n    var result {go_return}\n    err := c.decode(&result, \"{method}\"{list})\n    return result, err\n}}\n"
        );
        cs += &format!(
            "    public {cs_return} {pascal}Typed({managed_sig}) => {pascal}({args}).Deserialize<{cs_return}>();\n"
        );
        java += &format!(
            "    public {java_return} {camel}Typed({managed_sig}) throws IOException {{ return decode({camel}({args}), {java_return}.class); }}\n"
        );
        let php_sig = dollars.trim_start_matches(", ");
        let mut spellings = serde_json::Map::new();
        for &(language, ref style, _, _) in &languages {
            let name = match style {
                Snake => method.clone(),
                Camel => camel.clone(),
                Pascal => pascal.clone(),
                Shell => format!("astraorba_{method}"),
                C => format!("ls_{method}"),
                Js => format!("call(\"{method}\", args)"),
            };
            spellings.insert(language.to_owned(), name.into());
        }
        methods.insert(method.clone(), spellings.into());
        nim.push_str(&format!(
            "\nproc {camel}*(game: Client{nim_sig}): JsonNode =\n  game.call(\"{method}\", %*[{args}])\n"
        ));
        lua.push_str(&format!(
            "\nfunction Client:{method}({args})\n    return self:call(\"{method}\"{list})\nend\n"
        ));
        bash.push_str(&format!(
            "\nastraorba_{method}() {{ astraorba_call {method} '{shell_types}' \"$@\"; }}\n"
        ));
        go.push_str(&format!("\nfunc (c *Client) {pascal}({go_sig}) (any, error) {{\n    return c.Call(\"{method}\"{list})\n}}\n"));
        ruby.push_str(&format!(
            "\n  def {method}({args})\n    call(\"{method}\"{list})\n  end\n"
        ));
        php.push_str(&format!("\n    public function {camel}({php_sig}) {{\n        return $this->call('{method}'{dollars});\n    }}\n"));
        java.push_str(&format!("\n    public JsonElement {camel}({managed_sig}) throws IOException {{\n        return call(\"{method}\"{list});\n    }}\n"));
        cs.push_str(&format!(
            "\n    public JsonElement {pascal}({managed_sig}) => Call(\"{method}\"{list});\n"
        ));
        c.push_str(&format!("\nstatic inline json_object *ls_{method}(ls_client *client{c_sig}) {{\n    json_object *args = json_object_new_array();\n{c_body}    return ls_request(client, \"{method}\", args);\n}}\n"));
        cpp.push_str(&format!(
            "    Json {method}({cpp_sig}) {{ return check(ls_{method}(&client{list})); }}\n"
        ));
        python.push_str(&format!(
            "\n    def {method}(self{py_args}) -> {py_return}:\n        return self.call(\"{method}\"{list})\n"
        ));
        perl.push_str(&format!("sub {method} {{ shift->call('{method}', @_) }}\n"));
        ts.push_str(&format!(
            "    {method}: ({}) => session.call(\"{method}\", [{args}]) as Promise<{ts_return}>,\n",
            declarations.join(", ")
        ));
        rust.push_str(&format!("    pub fn {method}(&mut self{signature}) -> io::Result<Value> {{\n        self.call(\"{method}\", json!([{args}]))\n    }}\n"));
    }
    add(
        "methods.json",
        &serde_json::to_string_pretty(&methods).unwrap(),
    );
    reference += "## Models\n\nIDs and counts are unsigned integers. Amounts use integer hundredths of a credit. Fields marked with ? may be missing or null. A queue outcome is an acceptance, an invalid reason, or the string `conflict`.\n\n";
    for (name, variants) in api["unions"].as_object().unwrap() {
        reference += &format!("- `{name}` accepts {variants}\n\n");
    }
    for (name, fields) in api["models"].as_object().unwrap() {
        reference += &format!("### {name}\n\n");
        for (field, kind) in fields.as_object().unwrap() {
            reference += &format!("- `{field}: {}`\n", kind.as_str().unwrap());
        }
        reference += "\n";
    }
    reference += &wire_docs(&wire);
    add("API.md", &reference);
    add("README.md", include_str!("../viewer/sdk.md"));
    add(
        "session.d.mts",
        &(declarations_js + "}\nexport function openSession(target: string, options?: Types.ConnectOptions): Promise<Session>;\n"),
    );
    add("astraorba.nim", &nim);
    add("astraorba.lua", &(lua + "\nreturn Client\n"));
    add("astraorba.bash", &bash);
    add("go/astraorba/client.go", &go);
    add("go/go.mod", "module astraorba.local/sdk\n\ngo 1.19\n");
    add("astraorba.rb", &(ruby + "end\n"));
    add("AstraOrba.php", &(php + "}\n"));
    add("AstraOrba.java", &(java + "}\n"));
    add("AstraOrba.cs", &(cs + "}\n"));
    add(
        "dotnet/AstraOrba.csproj",
        include_str!("AstraOrba.csproj"),
    );
    add("astraorba.h", &c);
    add("astraorba.hpp", &(cpp + "};\n} // namespace astraorba\n"));
    add("astraorba.py", &python);
    add("assistant.py", include_str!("assistant.py"));
    add("AstraOrba.pm", &(perl + "1;\n"));
    add("client.mts", &(ts + "  };\n}\n"));
    add("rust/Cargo.toml", include_str!("Cargo.toml"));
    add("rust/src/lib.rs", &(rust + "}\n" + &rust_models + "}\n"));
    zip.finish().unwrap().into_inner()
});

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn sdk_archive_includes_wire_schemas_and_builders() {
        let mut archive = zip::ZipArchive::new(Cursor::new(SDK.as_slice())).unwrap();
        let mut read = |name: &str| {
            let mut body = String::new();
            archive.by_name(name).unwrap().read_to_string(&mut body).unwrap();
            body
        };
        let failure: serde_json::Value = serde_json::from_str(&read("failure.schema.json")).unwrap();
        assert_eq!(failure["title"], "Failure");
        let results: serde_json::Value = serde_json::from_str(&read("results.schema.json")).unwrap();
        let defs = results["$defs"].as_object().unwrap();
        for name in ["Action", "Command", "Place", "Change", "Failure", "Pilot", "Queue"] {
            assert!(defs.contains_key(name), "missing $defs.{name}");
        }
        let actions_js = read("actions.mjs");
        assert!(actions_js.contains("export const Actions"));
        assert!(actions_js.contains("export const Frontier"));
        assert!(actions_js.contains("export const Places"));
        assert!(actions_js.contains("export const Changes"));
        let actions_dts = read("actions.d.mts");
        assert!(actions_dts.contains("Types.Action"));
        let api_md = read("API.md");
        assert!(api_md.contains("## Wire types"));
        assert!(api_md.contains("### Failure"));
    }
}
