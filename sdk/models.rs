// Open records: the wire may carry additional gameplay fields. A trailing ?
// permits null (and omission on object fields); [] preserves element nullability.
use serde_json::Value;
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

pub fn ty(lang: Language, name: &str) -> String {
    if let Some(inner) = name.strip_suffix('?') {
        let t = ty(lang, inner);
        return match lang {
            Ts => format!("{t} | null"),
            Py => format!("Optional[{t}]"),
            Rust => format!("Option<{t}>"),
            Go => format!("*{t}"),
            Cs if matches!(
                inner,
                "int" | "amount" | "signed" | "float" | "bool" | "json" | "object"
            ) =>
            {
                format!("{t}?")
            }
            _ => t,
        };
    }
    if let Some(inner) = name.strip_suffix("[]") {
        let t = ty(lang, inner);
        return match lang {
            Ts => format!("Array<{t}>"),
            Py => format!("List[{t}]"),
            Rust => format!("Vec<{t}>"),
            Go => format!("[]{t}"),
            _ => format!("{t}[]"),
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

pub fn records(api: &Value, lang: Language) -> String {
    let mut out = String::from(match lang {
        Py => {
            "from __future__ import annotations\nfrom typing import Any, Dict, List, Optional, TypedDict, Union\n"
        }
        Cs => "    public static class Models {\n",
        Java => "    public static final class Models {\n",
        _ => "",
    });
    for (name, fields) in api["models"].as_object().unwrap() {
        out += &match lang {
            Ts => format!("export interface {name} {{\n"),
            Py => format!("\nclass {name}(TypedDict, total=False):\n"),
            Rust => format!("#[derive(Debug, serde::Deserialize)]\npub struct {name} {{\n"),
            Go => format!("type {name} struct {{\n"),
            Cs => format!("    public sealed class {name} {{\n"),
            Java => format!("    public static final class {name} {{\n"),
        };
        for (key, kind) in fields.as_object().unwrap() {
            let kind = kind.as_str().unwrap();
            let t = ty(lang, kind);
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
            .map(|v| ty(lang, v.as_str().unwrap()))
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
                    "#[derive(Debug, serde::Deserialize)]\n#[serde(untagged)]\npub enum {name} {{ {} }}\n",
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
pub fn result_schema(api: &Value) -> Value {
    use serde_json::json;
    fn schema(api: &Value, name: &str) -> Value {
        if let Some(inner) = name.strip_suffix('?') {
            return json!({"anyOf":[schema(api,inner),{"type":"null"}]});
        }
        if let Some(inner) = name.strip_suffix("[]") {
            return json!({"type":"array","items":schema(api,inner)});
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
                    api["models"].get(name).is_some() || api["unions"].get(name).is_some(),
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
    for (name, fields) in api["models"].as_object().unwrap() {
        let mut required = vec![];
        let mut properties = json!({});
        for (field, kind) in fields.as_object().unwrap() {
            let t = kind.as_str().unwrap();
            if !t.ends_with('?') {
                required.push(field);
            }
            properties[field] = schema(api, t);
        }
        doc["$defs"][name] = json!({"type":"object","properties":properties,"required":required});
    }
    for (name, variants) in api["unions"].as_object().unwrap() {
        let options = variants
            .as_array()
            .unwrap()
            .iter()
            .map(|v| schema(api, v.as_str().unwrap()))
            .collect::<Vec<_>>();
        doc["$defs"][name] = json!({"anyOf":options});
    }
    for (method, spec) in api["results"].as_object().unwrap() {
        doc["properties"][method] = schema(api, spec["type"].as_str().unwrap());
    }
    doc
}
