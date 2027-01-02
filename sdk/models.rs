// Open records: the wire may carry additional gameplay fields. A trailing ?
// permits null (and omission on object fields); [] preserves element nullability.
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub enum Language {
    Ts,
    Py,
    Rust,
    Go,
    Cs,
    Java,
}
use Language::*;

pub fn wire_defs() -> BTreeMap<String, Value> {
    let mut defs = BTreeMap::new();
    fn collect(name: &str, schema: schemars::Schema, defs: &mut BTreeMap<String, Value>) {
        let mut root = serde_json::to_value(schema).unwrap();
        let obj = root.as_object_mut().unwrap();
        if let Some(sub) = obj.remove("$defs").and_then(|v| v.as_object().cloned()) {
            for (k, v) in sub {
                defs.entry(k).or_insert(v);
            }
        }
        obj.remove("$schema");
        obj.remove("title");
        defs.insert(name.to_owned(), root);
    }
    collect("Action", schemars::schema_for!(astraorba::Action), &mut defs);
    collect(
        "Change",
        schemars::schema_for!(astraorba::store::Change),
        &mut defs,
    );
    collect(
        "Failure",
        schemars::schema_for!(astraorba::Failure),
        &mut defs,
    );
    defs
}

fn snake_case(name: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            if !out.ends_with('_') && !out.is_empty() {
                out.push('_');
            }
            prev_lower = false;
        } else if c.is_uppercase() {
            if prev_lower && !out.is_empty() {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = true;
        }
    }
    out
}

fn pascal_case(name: &str) -> String {
    let mut out = String::new();
    let mut cap = true;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            cap = true;
        } else if cap {
            out.push(c.to_ascii_uppercase());
            cap = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn ordered_fields(obj: &serde_json::Map<String, Value>) -> Vec<(&str, &Value, bool)> {
    let props = obj["properties"].as_object().unwrap();
    let req: Vec<&str> = obj
        .get("required")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().map(|v| v.as_str().unwrap()).collect())
        .unwrap_or_default();
    let mut fields = Vec::with_capacity(props.len());
    for &key in &req {
        fields.push((key, &props[key], true));
    }
    for (key, schema) in props {
        if !req.contains(&key.as_str()) {
            fields.push((key.as_str(), schema, false));
        }
    }
    fields
}

fn ref_name(schema: &Value) -> Option<&str> {
    schema
        .get("$ref")
        .and_then(|v| v.as_str())
        .and_then(|s| s.strip_prefix("#/$defs/"))
}

fn is_nullable_type(schema: &Value) -> bool {
    if let Some(arr) = schema.get("type").and_then(|v| v.as_array()) {
        return arr.iter().any(|v| v.as_str() == Some("null"));
    }
    if let Some(branches) = schema.get("anyOf").or_else(|| schema.get("oneOf")).and_then(|v| v.as_array()) {
        return branches.iter().any(|b| b.get("type").and_then(|v| v.as_str()) == Some("null"));
    }
    false
}

fn ts_schema(schema: &Value, qualifier: &str) -> String {
    if let Some(name) = ref_name(schema) {
        return format!("{qualifier}{name}");
    }
    if let Some(values) = schema.get("enum").and_then(|v| v.as_array()) {
        return values
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join(" | ");
    }
    if let Some(branches) = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(|v| v.as_array())
    {
        return branches
            .iter()
            .map(|b| ts_schema(b, qualifier))
            .collect::<Vec<_>>()
            .join(" | ");
    }
    if let Some(types) = schema.get("type").and_then(|v| v.as_array()) {
        return types
            .iter()
            .map(|t| match t.as_str().unwrap() {
                "null" => "null",
                "integer" | "number" => "number",
                "string" => "string",
                "boolean" => "boolean",
                other => panic!("Unsupported union type {other}"),
            })
            .collect::<Vec<_>>()
            .join(" | ");
    }
    match schema.get("type").and_then(|v| v.as_str()) {
        Some("string") => "string".into(),
        Some("boolean") => "boolean".into(),
        Some("integer" | "number") => "number".into(),
        Some("null") => "null".into(),
        Some("array") => format!("Array<{}>", ts_schema(&schema["items"], qualifier)),
        Some("object") => {
            let obj = schema.as_object().unwrap();
            if obj.contains_key("properties") {
                let fields: Vec<String> = ordered_fields(obj)
                    .into_iter()
                    .map(|(k, v, req)| {
                        format!(
                            "{k}{}: {}",
                            if req { "" } else { "?" },
                            ts_schema(v, qualifier)
                        )
                    })
                    .collect();
                format!("{{ {} }}", fields.join("; "))
            } else if let Some(ap) = obj.get("additionalProperties").filter(|v| v.is_object()) {
                format!("Record<string, {}>", ts_schema(ap, qualifier))
            } else {
                "Record<string, unknown>".into()
            }
        }
        other => panic!("Unsupported schema in TS emitter: {other:?} ({schema})"),
    }
}

fn py_schema(schema: &Value, prefix: &str, helpers: &mut String) -> String {
    if let Some(name) = ref_name(schema) {
        return name.to_owned();
    }
    if let Some(values) = schema.get("enum").and_then(|v| v.as_array()) {
        let lits: Vec<String> = values
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect();
        return format!("Literal[{}]", lits.join(", "));
    }
    if let Some(branches) = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(|v| v.as_array())
    {
        if branches.len() == 2
            && branches
                .iter()
                .any(|b| b.get("type").and_then(|v| v.as_str()) == Some("null"))
        {
            let inner = branches
                .iter()
                .find(|b| b.get("type").and_then(|v| v.as_str()) != Some("null"))
                .unwrap();
            return format!("Optional[{}]", py_schema(inner, prefix, helpers));
        }
        let parts: Vec<String> = branches
            .iter()
            .enumerate()
            .map(|(i, b)| py_schema(b, &format!("{prefix}{i}"), helpers))
            .collect();
        return format!("Union[{}]", parts.join(", "));
    }
    if let Some(types) = schema.get("type").and_then(|v| v.as_array()) {
        let non_null: Vec<&str> = types
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|&t| t != "null")
            .collect();
        assert_eq!(non_null.len(), 1);
        let base = match non_null[0] {
            "integer" => "int",
            "number" => "float",
            "string" => "str",
            "boolean" => "bool",
            other => panic!("Unsupported nullable type {other}"),
        };
        return format!("Optional[{base}]");
    }
    match schema.get("type").and_then(|v| v.as_str()) {
        Some("string") => "str".into(),
        Some("boolean") => "bool".into(),
        Some("integer") => "int".into(),
        Some("number") => "float".into(),
        Some("null") => "None".into(),
        Some("array") => format!("List[{}]", py_schema(&schema["items"], prefix, helpers)),
        Some("object") => {
            let obj = schema.as_object().unwrap();
            if obj.contains_key("properties") {
                let fields = ordered_fields(obj);
                if fields.len() == 1 && fields[0].2 {
                    let (tag, inner, _) = fields[0];
                    let class_name = format!("_{prefix}_{}", pascal_case(tag));
                    let inner_ty = py_schema(inner, &format!("{prefix}_{}", pascal_case(tag)), helpers);
                    helpers.push_str(&format!("\nclass {class_name}(TypedDict):\n    {tag}: {inner_ty}\n"));
                    return class_name;
                }
                let class_name = format!("_{prefix}Fields");
                let all_req = fields.iter().all(|f| f.2);
                let mut body = String::new();
                for (k, v, _) in fields {
                    let ft = py_schema(v, &format!("{prefix}_{}", pascal_case(k)), helpers);
                    body.push_str(&format!("    {k}: {ft}\n"));
                }
                let total = if all_req { "" } else { ", total=False" };
                helpers.push_str(&format!("\nclass {class_name}(TypedDict{total}):\n{body}"));
                class_name
            } else if let Some(ap) = obj.get("additionalProperties").filter(|v| v.is_object()) {
                format!("Dict[str, {}]", py_schema(ap, prefix, helpers))
            } else {
                "Dict[str, Any]".into()
            }
        }
        other => panic!("Unsupported schema in Python emitter: {other:?} ({schema})"),
    }
}

fn rust_schema(schema: &Value) -> String {
    if let Some(name) = ref_name(schema) {
        return name.to_owned();
    }
    if let Some(branches) = schema
        .get("anyOf")
        .or_else(|| schema.get("oneOf"))
        .and_then(|v| v.as_array())
    {
        if branches.len() == 2
            && branches
                .iter()
                .any(|b| b.get("type").and_then(|v| v.as_str()) == Some("null"))
        {
            let inner = branches
                .iter()
                .find(|b| b.get("type").and_then(|v| v.as_str()) != Some("null"))
                .unwrap();
            return format!("Option<{}>", rust_schema(inner));
        }
        panic!("Unexpected inline union in Rust emitter: {schema}");
    }
    if let Some(types) = schema.get("type").and_then(|v| v.as_array()) {
        let non_null: Vec<&str> = types
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|&t| t != "null")
            .collect();
        assert_eq!(non_null.len(), 1);
        let base = match non_null[0] {
            "integer" => "u64",
            "number" => "f64",
            "string" => "String",
            "boolean" => "bool",
            other => panic!("Unsupported Rust nullable type {other}"),
        };
        return format!("Option<{base}>");
    }
    match schema.get("type").and_then(|v| v.as_str()) {
        Some("string") => "String".into(),
        Some("boolean") => "bool".into(),
        Some("integer") => "u64".into(),
        Some("number") => "f64".into(),
        Some("array") => format!("Vec<{}>", rust_schema(&schema["items"])),
        Some("object") => {
            if let Some(ap) = schema.get("additionalProperties").filter(|v| v.is_object()) {
                format!("BTreeMap<String, {}>", rust_schema(ap))
            } else {
                "Value".into()
            }
        }
        other => panic!("Unsupported Rust schema type {other:?} ({schema})"),
    }
}

pub fn wire_types(wire: &BTreeMap<String, Value>, lang: Language) -> String {
    let mut out = String::new();
    match lang {
        Ts => {
            for (name, schema) in wire {
                if let Some(obj) = schema.as_object()
                    && obj.contains_key("properties")
                {
                    out += &format!("export interface {name} {{\n");
                    for (k, v, req) in ordered_fields(obj) {
                        out += &format!(
                            "  {k}{}: {};\n",
                            if req { "" } else { "?" },
                            ts_schema(v, "")
                        );
                    }
                    out += "}\n";
                } else {
                    out += &format!("export type {name} = {};\n", ts_schema(schema, ""));
                }
            }
        }
        Py => {
            fn collect_refs(v: &Value, refs: &mut Vec<String>) {
                if let Some(name) = ref_name(v) {
                    refs.push(name.to_owned());
                }
                match v {
                    Value::Array(items) => items.iter().for_each(|x| collect_refs(x, refs)),
                    Value::Object(map) => map.values().for_each(|x| collect_refs(x, refs)),
                    _ => {}
                }
            }
            fn visit(
                name: &str,
                wire: &BTreeMap<String, Value>,
                seen: &mut std::collections::BTreeSet<String>,
                order: &mut Vec<String>,
            ) {
                if !seen.insert(name.to_owned()) {
                    return;
                }
                if let Some(schema) = wire.get(name) {
                    let mut refs = Vec::new();
                    collect_refs(schema, &mut refs);
                    for dep in refs {
                        visit(&dep, wire, seen, order);
                    }
                    order.push(name.to_owned());
                }
            }
            let mut seen = std::collections::BTreeSet::new();
            let mut order = Vec::new();
            for name in wire.keys() {
                visit(name, wire, &mut seen, &mut order);
            }
            for name in order {
                let schema = &wire[&name];
                let name = name.as_str();
                let mut helpers = String::new();
                if let Some(obj) = schema.as_object()
                    && obj.contains_key("properties")
                {
                    let fields = ordered_fields(obj);
                    let all_req = fields.iter().all(|f| f.2);
                    let total = if all_req { "" } else { ", total=False" };
                    let mut body = String::new();
                    for (k, v, _) in fields {
                        let ft = py_schema(v, &format!("{name}_{}", pascal_case(k)), &mut helpers);
                        body.push_str(&format!("    {k}: {ft}\n"));
                    }
                    out += &helpers;
                    out += &format!("\nclass {name}(TypedDict{total}):\n{body}");
                } else {
                    let expr = py_schema(schema, name, &mut helpers);
                    out += &helpers;
                    out += &format!("{name} = {expr}\n");
                }
            }
        }
        Rust => {
            // f64 and every container that can hold it only support PartialEq.
            fn has_float(
                v: &Value,
                wire: &BTreeMap<String, Value>,
                seen: &mut std::collections::BTreeSet<String>,
            ) -> bool {
                if let Some(name) = ref_name(v) {
                    return seen.insert(name.to_owned())
                        && wire.get(name).is_some_and(|s| has_float(s, wire, seen));
                }
                match v {
                    Value::Object(map) => {
                        v["type"] == "number" || map.values().any(|x| has_float(x, wire, seen))
                    }
                    Value::Array(items) => items.iter().any(|x| has_float(x, wire, seen)),
                    _ => false,
                }
            }
            for (name, schema) in wire {
                let derive = if has_float(schema, wire, &mut Default::default()) {
                    "#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]\n"
                } else {
                    "#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]\n"
                };
                if let Some(values) = schema.get("enum").and_then(|v| v.as_array()) {
                    out += derive;
                    out += &format!("pub enum {name} {{\n");
                    for val in values {
                        let s = val.as_str().unwrap();
                        let var = pascal_case(s);
                        if var != s {
                            out += &format!("    #[serde(rename = {val})]\n");
                        }
                        out += &format!("    {var},\n");
                    }
                    out += "}\n";
                } else if let Some(obj) = schema.as_object()
                    && obj.contains_key("properties")
                {
                    out += derive;
                    out += &format!("pub struct {name} {{\n");
                    for (k, v, req) in ordered_fields(obj) {
                        let rust_field = snake_case(k);
                        let ft = rust_schema(v);
                        let mut attrs = Vec::new();
                        if rust_field != k {
                            attrs.push(format!("rename = \"{k}\""));
                        }
                        if !req {
                            attrs.push("default".into());
                            if is_nullable_type(v) {
                                attrs.push("skip_serializing_if = \"Option::is_none\"".into());
                            }
                        }
                        if !attrs.is_empty() {
                            out += &format!("    #[serde({})]\n", attrs.join(", "));
                        }
                        out += &format!("    pub {rust_field}: {ft},\n");
                    }
                    out += "}\n";
                } else if let Some(branches) = schema
                    .get("oneOf")
                    .or_else(|| schema.get("anyOf"))
                    .and_then(|v| v.as_array())
                {
                    out += derive;
                    out += &format!("pub enum {name} {{\n");
                    for branch in branches {
                        if let Some(values) = branch.get("enum").and_then(|v| v.as_array()) {
                            for val in values {
                                let s = val.as_str().unwrap();
                                let var = pascal_case(s);
                                if var != s {
                                    out += &format!("    #[serde(rename = {val})]\n");
                                }
                                out += &format!("    {var},\n");
                            }
                        } else if let Some(obj) = branch.as_object()
                            && obj.contains_key("properties")
                        {
                            let fields = ordered_fields(obj);
                            assert_eq!(fields.len(), 1);
                            let (tag, inner, _) = fields[0];
                            if let Some(inner_obj) = inner.as_object()
                                && inner_obj.contains_key("properties")
                            {
                                out += &format!("    {tag} {{\n");
                                for (k, v, _) in ordered_fields(inner_obj) {
                                    let rust_field = snake_case(k);
                                    let ft = rust_schema(v);
                                    if rust_field != k {
                                        out += &format!("        #[serde(rename = \"{k}\")]\n");
                                    }
                                    out += &format!("        {rust_field}: {ft},\n");
                                }
                                out += "    },\n";
                            } else {
                                out += &format!("    {tag}({}),\n", rust_schema(inner));
                            }
                        } else if branch.get("type").and_then(|v| v.as_str()) == Some("integer") {
                            let var = match name.as_str() {
                                "Aim" => "Pilot",
                                "Quantity" => "Exact",
                                _ => "Number",
                            };
                            out += &format!("    #[serde(untagged)]\n    {var}(u64),\n");
                        } else if let Some(target) = ref_name(branch) {
                            out += &format!("    #[serde(untagged)]\n    {target}({target}),\n");
                        } else {
                            panic!("Unsupported Rust enum branch in {name}: {branch}");
                        }
                    }
                    out += "}\n";
                }
            }
        }
        Go | Cs | Java => {}
    }
    out
}

const BUILDERS: [(&str, &str); 4] = [
    ("Places", "Place"),
    ("Actions", "Action"),
    ("Frontier", "Command"),
    ("Changes", "Change"),
];

pub fn js_builders(wire: &BTreeMap<String, Value>) -> (String, String) {
    let mut js = String::from("// Generated wire builders matching the Rust action and edit schemas.\n");
    let mut dts = String::from("import type * as Types from \"./client.mts\";\n");
    for (ns, schema_name) in BUILDERS {
        let branches = wire[schema_name]
            .get("oneOf")
            .or_else(|| wire[schema_name].get("anyOf"))
            .unwrap()
            .as_array()
            .unwrap();
        js += &format!("export const {ns} = Object.freeze({{\n");
        dts += &format!("export declare const {ns}: {{\n");
        for branch in branches {
            if let Some(values) = branch.get("enum").and_then(|v| v.as_array()) {
                for val in values {
                    let s = val.as_str().unwrap();
                    let prop = snake_case(s);
                    js += &format!("  {prop}: {val},\n");
                    dts += &format!("  readonly {prop}: {val};\n");
                }
            } else if let Some(obj) = branch.as_object()
                && obj.contains_key("properties")
            {
                let (tag, inner, _) = ordered_fields(obj)[0];
                let prop = snake_case(tag);
                js += &format!("  {prop}: value => ({{ {tag}: value }}),\n");
                dts += &format!(
                    "  {prop}(value: {}): Types.{schema_name};\n",
                    ts_schema(inner, "Types.")
                );
            } else if let Some("SingleCycle") = ref_name(branch) {
                js += "  cycle: item => ({ Gather: item }),\n";
                dts += "  cycle(item: string): Types.Action;\n";
            }
        }
        js += "});\n";
        dts += "};\n";
    }
    (js, dts)
}

pub fn py_builders(wire: &BTreeMap<String, Value>) -> String {
    let mut out = String::new();
    for (ns, schema_name) in BUILDERS {
        let branches = wire[schema_name]
            .get("oneOf")
            .or_else(|| wire[schema_name].get("anyOf"))
            .unwrap()
            .as_array()
            .unwrap();
        out += &format!("\nclass {ns}:\n");
        for branch in branches {
            if let Some(values) = branch.get("enum").and_then(|v| v.as_array()) {
                for val in values {
                    let s = val.as_str().unwrap();
                    let prop = snake_case(s);
                    out += &format!("    {prop}: Literal[{val}] = {val}\n");
                }
            } else if let Some(obj) = branch.as_object()
                && obj.contains_key("properties")
            {
                let (tag, inner, _) = ordered_fields(obj)[0];
                let prop = snake_case(tag);
                if let Some(inner_obj) = inner.as_object()
                    && inner_obj.contains_key("properties")
                {
                    let mut dummy = String::new();
                    let mut sig = Vec::new();
                    let mut items = Vec::new();
                    for (k, v, _) in ordered_fields(inner_obj) {
                        let ft = py_schema(v, &format!("{ns}_{tag}_{k}"), &mut dummy);
                        sig.push(format!("{k}: {ft}"));
                        items.push(format!("\"{k}\": {k}"));
                    }
                    out += &format!(
                        "\n    @staticmethod\n    def {prop}({}) -> {schema_name}:\n        return {{\"{tag}\": {{{}}}}}\n",
                        sig.join(", "),
                        items.join(", ")
                    );
                } else {
                    let mut dummy = String::new();
                    let ft = py_schema(inner, &format!("{ns}_{tag}"), &mut dummy);
                    out += &format!(
                        "\n    @staticmethod\n    def {prop}(value: {ft}) -> {schema_name}:\n        return {{\"{tag}\": value}}\n"
                    );
                }
            } else if let Some("SingleCycle") = ref_name(branch) {
                out += "\n    @staticmethod\n    def cycle(item: str) -> Action:\n        return {\"Gather\": item}\n";
            }
        }
    }
    out
}

fn doc_schema(schema: &Value) -> String {
    if let Some(name) = ref_name(schema) {
        return name.to_owned();
    }
    if let Some(values) = schema.get("enum").and_then(|v| v.as_array()) {
        return values
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<Vec<_>>()
            .join(" | ");
    }
    if let Some(branches) = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))
        .and_then(|v| v.as_array())
    {
        return branches
            .iter()
            .map(doc_schema)
            .collect::<Vec<_>>()
            .join(" | ");
    }
    if let Some(types) = schema.get("type").and_then(|v| v.as_array()) {
        return types
            .iter()
            .map(|t| match t.as_str().unwrap() {
                "integer" => "int",
                other => other,
            })
            .collect::<Vec<_>>()
            .join(" | ");
    }
    match schema.get("type").and_then(|v| v.as_str()) {
        Some("integer") => "int".into(),
        Some("number") => "float".into(),
        Some("string") => "string".into(),
        Some("boolean") => "bool".into(),
        Some("null") => "null".into(),
        Some("array") => format!("{}[]", doc_schema(&schema["items"])),
        Some("object") => {
            let obj = schema.as_object().unwrap();
            if obj.contains_key("properties") {
                let fields: Vec<String> = ordered_fields(obj)
                    .into_iter()
                    .map(|(k, v, req)| {
                        format!(
                            "\"{k}\"{}: {}",
                            if req { "" } else { "?" },
                            doc_schema(v)
                        )
                    })
                    .collect();
                format!("{{{}}}", fields.join(", "))
            } else if let Some(ap) = obj.get("additionalProperties").filter(|v| v.is_object()) {
                format!("{{[string]: {}}}", doc_schema(ap))
            } else {
                "object".into()
            }
        }
        _ => "json".into(),
    }
}

pub fn wire_docs(wire: &BTreeMap<String, Value>) -> String {
    let mut out = String::from(
        "## Wire types\n\nActions, queue edits, places and failures use these exact JSON shapes (also in `queue_many.schema.json`, `edit_queue.schema.json` and `failure.schema.json`). JavaScript (`actions.mjs`), TypeScript (`client.mts`) and Python (`astraorba.py`) also export `Places`, `Actions`, `Frontier` and `Changes` builders.\n\n",
    );
    let primary = ["Action", "Command", "Place", "Change", "Failure"];
    let order = primary
        .into_iter()
        .chain(
            wire.keys()
                .map(String::as_str)
                .filter(|k| !primary.contains(k)),
        );
    for name in order {
        let schema = &wire[name];
        out += &format!("### {name}\n\n");
        if let Some(branches) = schema
            .get("oneOf")
            .or_else(|| schema.get("anyOf"))
            .and_then(|v| v.as_array())
        {
            for branch in branches {
                out += &format!("- `{}`\n", doc_schema(branch));
            }
            out += "\n";
        } else if let Some(obj) = schema.as_object()
            && obj.contains_key("properties")
        {
            for (k, v, req) in ordered_fields(obj) {
                out += &format!(
                    "- `{k}{}: {}`\n",
                    if req { "" } else { "?" },
                    doc_schema(v)
                );
            }
            out += "\n";
        } else {
            out += &format!("- `{}`\n\n", doc_schema(schema));
        }
    }
    out
}

pub fn ty(lang: Language, name: &str, wire: &BTreeMap<String, Value>) -> String {
    if let Some(inner) = name.strip_suffix('?') {
        let t = ty(lang, inner, wire);
        return match lang {
            Ts => format!("{t} | null"),
            Py => format!("Optional[{t}]"),
            Rust => format!("Option<{t}>"),
            Go => format!("*{t}"),
            Cs if matches!(
                inner,
                "int" | "amount" | "signed" | "float" | "bool" | "json" | "object"
            ) || wire.contains_key(inner) =>
            {
                format!("{t}?")
            }
            _ => t,
        };
    }
    if let Some(inner) = name.strip_suffix("[]") {
        let t = ty(lang, inner, wire);
        return match lang {
            Ts => format!("Array<{t}>"),
            Py => format!("List[{t}]"),
            Rust => format!("Vec<{t}>"),
            Go => format!("[]{t}"),
            _ => format!("{t}[]"),
        };
    }
    if wire.contains_key(name) {
        return match lang {
            Ts | Py | Rust => name.to_owned(),
            Go => "json.RawMessage".into(),
            Cs | Java => "JsonElement".into(),
        };
    }
    let types = match name {
        "amount" if matches!(lang, Ts) => return "number | bigint".into(),
        "amount" | "int" => [
            "number",
            "int",
            "u64",
            "uint64",
            "ulong",
            "java.math.BigInteger",
        ],
        "signed" => ["number", "int", "i64", "int64", "long", "Long"],
        "float" => ["number", "float", "f64", "float64", "double", "Double"],
        "string" => ["string", "str", "String", "string", "string", "String"],
        "bool" => ["boolean", "bool", "bool", "bool", "bool", "Boolean"],
        "object" => [
            "Record<string, unknown>",
            "Dict[str, Any]",
            "Value",
            "json.RawMessage",
            "JsonElement",
            "JsonObject",
        ],
        "json" => [
            "unknown",
            "Any",
            "Value",
            "json.RawMessage",
            "JsonElement",
            "JsonElement",
        ],
        _ => {
            return match lang {
                Cs | Java => format!("Models.{name}"),
                _ => name.to_owned(),
            };
        }
    };
    types[lang as usize].to_owned()
}

pub fn records(api: &Value, wire: &BTreeMap<String, Value>, lang: Language) -> String {
    let mut out = String::from(match lang {
        Py => {
            "from __future__ import annotations\nfrom typing import Any, Dict, List, Literal, Optional, TypedDict, Union\n"
        }
        Cs => "    public static class Models {\n",
        Java => "    public static final class Models {\n",
        _ => "",
    });
    out += &wire_types(wire, lang);
    for (name, fields) in api["models"].as_object().unwrap() {
        out += &match lang {
            Ts => format!("export interface {name} {{\n"),
            Py => format!("\nclass {name}(TypedDict, total=False):\n"),
            Rust => format!("#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]\npub struct {name} {{\n"),
            Go => format!("type {name} struct {{\n"),
            Cs => format!("    public sealed class {name} {{\n"),
            Java => format!("    public static final class {name} {{\n"),
        };
        for (key, kind) in fields.as_object().unwrap() {
            let kind = kind.as_str().unwrap();
            let t = ty(lang, kind, wire);
            let pascal: String = key
                .split('_')
                .map(|w| w[..1].to_uppercase() + &w[1..])
                .collect();
            let snake: String = key
                .chars()
                .map(|c| {
                    if c.is_uppercase() {
                        format!("_{}", c.to_ascii_lowercase())
                    } else {
                        c.to_string()
                    }
                })
                .collect();
            out += &match lang {
                Ts => format!(
                    "  {key}{}: {t};\n",
                    if kind.ends_with('?') { "?" } else { "" }
                ),
                Py => format!("    {key}: {t}\n"),
                Rust => format!(
                    "    #[serde(rename = \"{key}\"{})]\n    pub {snake}: {t},\n",
                    if kind == "json" { ", default" } else { "" }
                ),
                Go => format!("    {pascal} {t} `json:\"{key}\"`\n"),
                Cs => format!(
                    "        [global::System.Text.Json.Serialization.JsonPropertyName(\"{key}\")] public {t} {pascal} {{ get; set; }}\n"
                ),
                Java => format!("        public {t} {key};\n"),
            };
        }
        if !matches!(lang, Py) {
            out += "}\n";
        }
    }
    for (name, variants) in api["unions"].as_object().unwrap() {
        let types: Vec<_> = variants
            .as_array()
            .unwrap()
            .iter()
            .map(|v| ty(lang, v.as_str().unwrap(), wire))
            .collect();
        out += &match lang {
            Ts => format!("export type {name} = {};\n", types.join(" | ")),
            Py => format!("{name} = Union[{}]\n", types.join(", ")),
            Rust => {
                let variants = types
                    .iter()
                    .map(|t| format!("{t}({t})"))
                    .collect::<Vec<_>>();
                format!(
                    "#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]\n#[serde(untagged)]\npub enum {name} {{ {} }}\n",
                    variants.join(", ")
                )
            }
            // Untagged unions retain their wire discriminant on these runtimes.
            Go => format!("type {name} = json.RawMessage\n"),
            Cs | Java => String::new(),
        };
    }
    if matches!(lang, Cs | Java) {
        out += "}\n";
    }
    out
}

// Dynamic bindings consume these same records as native JSON maps. Provide a
// standard schema so tooling need not understand our compact type notation.
pub fn result_schema(api: &Value, wire: &BTreeMap<String, Value>) -> Value {
    use serde_json::json;
    fn schema(api: &Value, wire: &BTreeMap<String, Value>, name: &str) -> Value {
        if let Some(inner) = name.strip_suffix('?') {
            return json!({"anyOf":[schema(api,wire,inner),{"type":"null"}]});
        }
        if let Some(inner) = name.strip_suffix("[]") {
            return json!({"type":"array","items":schema(api,wire,inner)});
        }
        match name {
            "signed" => json!({"type":"integer"}),
            "int" | "amount" => json!({"type":"integer","minimum":0}),
            "bool" => json!({"type":"boolean"}),
            "float" => json!({"type":"number"}),
            "json" => json!({}),
            "object" | "string" => json!({"type":name}),
            _ => {
                assert!(
                    api["models"].get(name).is_some()
                        || api["unions"].get(name).is_some()
                        || wire.contains_key(name),
                    "Undeclared result model {name}"
                );
                json!({"$ref":format!("#/$defs/{name}")})
            }
        }
    }
    let mut doc = json!({
        "$schema":"https://json-schema.org/draft/2020-12/schema",
        "type":"object", "additionalProperties":false, "properties":{}, "$defs":{}
    });
    for (name, def) in wire {
        doc["$defs"][name] = def.clone();
    }
    for (name, fields) in api["models"].as_object().unwrap() {
        let mut required = vec![];
        let mut properties = json!({});
        for (field, kind) in fields.as_object().unwrap() {
            let t = kind.as_str().unwrap();
            if !t.ends_with('?') {
                required.push(field);
            }
            properties[field] = schema(api, wire, t);
        }
        doc["$defs"][name] = json!({"type":"object","properties":properties,"required":required});
    }
    for (name, variants) in api["unions"].as_object().unwrap() {
        let options = variants
            .as_array()
            .unwrap()
            .iter()
            .map(|v| schema(api, wire, v.as_str().unwrap()))
            .collect::<Vec<_>>();
        doc["$defs"][name] = json!({"anyOf":options});
    }
    for (method, spec) in api["results"].as_object().unwrap() {
        doc["properties"][method] = schema(api, wire, spec["type"].as_str().unwrap());
    }
    doc
}
