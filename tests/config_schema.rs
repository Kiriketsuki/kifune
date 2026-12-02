//! `config.schema.json` must match the `Config` struct and the validator:
//! the same keys, the same enums and the same ranges.

use std::collections::BTreeSet;

use kifune::config::{
    self, CONFIG_VERSION, Config, IDLE_MINUTES_RANGE, SANDBOX_TYPES, T3_ACCESS_MODES,
    TTL_MINUTES_RANGE, keys::KEYS, keys::Kind,
};
use serde_json::Value;

fn schema() -> Value {
    serde_json::from_str(config::SCHEMA_JSON).expect("config.schema.json is valid JSON")
}

fn prop<'a>(s: &'a Value, key: &str) -> &'a Value {
    &s["properties"][key]
}

#[test]
fn schema_is_draft_2020_12_and_strict() {
    let s = schema();
    assert_eq!(s["$schema"], "https://json-schema.org/draft/2020-12/schema");
    assert_eq!(s["additionalProperties"], false);
    assert_eq!(s["required"], serde_json::json!(["version"]));
    assert_eq!(prop(&s, "version")["const"], CONFIG_VERSION);
    assert_eq!(s["$id"], config::schema_url());
}

#[test]
fn schema_keys_match_the_struct_and_the_key_table() {
    let s = schema();
    let in_schema: BTreeSet<String> = s["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let Value::Object(fields) = serde_json::to_value(Config::default()).unwrap() else {
        panic!("Config serializes to an object");
    };
    let mut want: BTreeSet<String> = fields.keys().cloned().collect();
    let table: BTreeSet<String> = KEYS.iter().map(|k| k.name.to_string()).collect();
    assert_eq!(want, table, "the key table covers every Config field");
    want.insert("$schema".into());
    want.insert("version".into());
    assert_eq!(in_schema, want);
}

#[test]
fn schema_types_match_the_key_kinds() {
    let s = schema();
    for key in KEYS {
        let p = prop(&s, key.name);
        let ok = match key.kind {
            Kind::StrList => p["type"] == "array" && p["items"]["type"] == "string",
            Kind::Str => p["type"] == "string" || p["enum"].is_array(),
            Kind::Bool => p["type"] == "boolean",
            Kind::U64 => p["type"] == "integer",
            Kind::OptStr => p["type"] == serde_json::json!(["string", "null"]),
            Kind::OwnerMap => {
                p["type"] == "array"
                    && p["items"]["type"] == "object"
                    && p["items"]["required"] == serde_json::json!(["owner", "github_user"])
            }
        };
        assert!(ok, "{}: {p}", key.name);
    }
}

#[test]
fn schema_enums_match_the_validator() {
    let s = schema();
    let list = |key: &str| -> Vec<String> {
        prop(&s, key)["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(list("sandbox_type"), SANDBOX_TYPES);
    assert_eq!(list("max_sandbox_type"), SANDBOX_TYPES);
    assert_eq!(list("t3_access"), T3_ACCESS_MODES);
}

#[test]
fn schema_ranges_and_defaults_match() {
    let s = schema();
    for (key, (min, max)) in [
        ("idle_minutes", IDLE_MINUTES_RANGE),
        ("ttl_minutes", TTL_MINUTES_RANGE),
    ] {
        assert_eq!(prop(&s, key)["minimum"], min, "{key}");
        assert_eq!(prop(&s, key)["maximum"], max, "{key}");
    }
    let Value::Object(defaults) = serde_json::to_value(Config::default()).unwrap() else {
        panic!("Config serializes to an object");
    };
    for (key, value) in defaults {
        let p = prop(&s, &key);
        if let Some(d) = p.get("default") {
            assert_eq!(d, &value, "{key}");
        } else {
            assert!(
                key == "allowed_owners" || key == "github_user",
                "{key} needs a default in the schema"
            );
        }
    }
}
