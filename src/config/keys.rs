//! The table of settable config keys and the parsers for their values.
//!
//! One table drives the env variable names, the `--config-set` flag, the
//! file type checks, `kifune config show` and the schema consistency test,
//! so a new key cannot reach one of them and miss another.

use serde_json::Value;

/// The JSON type of one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A list of strings. Env and flag values are comma lists.
    StrList,
    Str,
    Bool,
    /// A whole number that is zero or more.
    U64,
    /// A string or `null`.
    OptStr,
    /// A list of `{owner, github_user}` objects. Env and flag values are
    /// comma lists of `owner:github_user` items.
    OwnerMap,
}

/// One settable key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub name: &'static str,
    pub kind: Kind,
}

/// Every settable key, in the order that `config show` and the file use.
/// `$schema` and `version` are file-only keys and are not in this table.
pub const KEYS: [Key; 15] = [
    key("allowed_owners", Kind::StrList),
    key("explicit_owners", Kind::OwnerMap),
    key("github_user", Kind::Str),
    key("gh_signin", Kind::Bool),
    key("idle_minutes", Kind::U64),
    key("ttl_minutes", Kind::U64),
    key("sandbox_type", Kind::Str),
    key("max_sandbox_type", Kind::Str),
    key("environment", Kind::Str),
    key("t3_access", Kind::Str),
    key("base_snapshot", Kind::OptStr),
    key("api_base", Kind::Str),
    key("install_id", Kind::Str),
    key("peers", Kind::StrList),
    key("stats_gist_id", Kind::OptStr),
];

const fn key(name: &'static str, kind: Kind) -> Key {
    Key { name, kind }
}

/// Finds a key by name.
pub fn find(name: &str) -> Option<Key> {
    KEYS.iter().copied().find(|k| k.name == name)
}

/// The env variable for a key: `KIFUNE_` plus the key in upper case.
pub fn env_name(name: &str) -> String {
    format!("KIFUNE_{}", name.to_ascii_uppercase())
}

/// The names of every key, joined for an error message.
pub fn names() -> String {
    KEYS.iter().map(|k| k.name).collect::<Vec<_>>().join(", ")
}

/// True when `v` has the JSON type of `kind`.
pub fn type_ok(kind: Kind, v: &Value) -> bool {
    match kind {
        Kind::StrList => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        Kind::Str => v.is_string(),
        Kind::Bool => v.is_boolean(),
        Kind::U64 => v.as_u64().is_some(),
        Kind::OptStr => v.is_string() || v.is_null(),
        Kind::OwnerMap => v.as_array().is_some_and(|a| a.iter().all(is_owner_entry)),
    }
}

/// True for an object with exactly the string fields `owner` and
/// `github_user`.
fn is_owner_entry(v: &Value) -> bool {
    v.as_object().is_some_and(|o| {
        o.len() == 2
            && o.get("owner").is_some_and(Value::is_string)
            && o.get("github_user").is_some_and(Value::is_string)
    })
}

/// Describes the JSON type of `kind` for an error message.
pub fn type_name(kind: Kind) -> &'static str {
    match kind {
        Kind::StrList => "a list of strings",
        Kind::Str => "a string",
        Kind::Bool => "true or false",
        Kind::U64 => "a whole number",
        Kind::OptStr => "a string or null",
        Kind::OwnerMap => "a list of {owner, github_user} objects",
    }
}

/// Parses an env or flag text value into JSON. A list is a comma list, and
/// blank items are dropped. An empty `OptStr` or the word `null` gives null.
/// The error text names the expected type and never the layer, so the
/// caller adds the variable or flag name.
pub fn parse_text(kind: Kind, text: &str) -> Result<Value, String> {
    let t = text.trim();
    match kind {
        Kind::StrList => Ok(Value::Array(
            t.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| Value::String(s.to_string()))
                .collect(),
        )),
        Kind::Str => Ok(Value::String(t.to_string())),
        Kind::OptStr if t.is_empty() || t == "null" => Ok(Value::Null),
        Kind::OptStr => Ok(Value::String(t.to_string())),
        Kind::Bool => match t.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Value::Bool(true)),
            "false" | "0" | "no" | "off" => Ok(Value::Bool(false)),
            _ => Err(format!("{t:?} is not true or false")),
        },
        Kind::U64 => t
            .parse::<u64>()
            .map(Value::from)
            .map_err(|_| format!("{t:?} is not a whole number")),
        Kind::OwnerMap => parse_owner_map(t),
    }
}

/// Parses `owner:github_user` items in a comma list. Blank items are
/// dropped. The config validation checks the names later.
fn parse_owner_map(t: &str) -> Result<Value, String> {
    t.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|item| match item.split_once(':') {
            Some((owner, user)) => Ok(serde_json::json!({
                "owner": owner.trim(),
                "github_user": user.trim(),
            })),
            None => Err(format!("{item:?} is not owner:github_user")),
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Value::Array)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn env_names_are_upper_case() {
        assert_eq!(env_name("idle_minutes"), "KIFUNE_IDLE_MINUTES");
        assert_eq!(env_name("allowed_owners"), "KIFUNE_ALLOWED_OWNERS");
    }

    #[test]
    fn text_parsing_per_kind() {
        assert_eq!(
            parse_text(Kind::StrList, " a, b ,,c ").unwrap(),
            json!(["a", "b", "c"])
        );
        assert_eq!(parse_text(Kind::StrList, "").unwrap(), json!([]));
        assert_eq!(parse_text(Kind::Bool, "YES").unwrap(), json!(true));
        assert_eq!(parse_text(Kind::Bool, "0").unwrap(), json!(false));
        assert!(parse_text(Kind::Bool, "maybe").is_err());
        assert_eq!(parse_text(Kind::U64, " 30 ").unwrap(), json!(30));
        assert!(parse_text(Kind::U64, "-1").is_err());
        assert_eq!(parse_text(Kind::OptStr, "null").unwrap(), Value::Null);
        assert_eq!(parse_text(Kind::OptStr, "snap").unwrap(), json!("snap"));
        assert_eq!(
            parse_text(Kind::OwnerMap, " example-org:example-user , ,b:c").unwrap(),
            json!([
                {"owner": "example-org", "github_user": "example-user"},
                {"owner": "b", "github_user": "c"}
            ])
        );
        assert_eq!(parse_text(Kind::OwnerMap, "").unwrap(), json!([]));
        assert!(parse_text(Kind::OwnerMap, "example-org").is_err());
    }

    #[test]
    fn type_checks_per_kind() {
        assert!(type_ok(Kind::StrList, &json!(["a"])));
        assert!(!type_ok(Kind::StrList, &json!("a")));
        assert!(!type_ok(Kind::StrList, &json!([1])));
        assert!(type_ok(Kind::U64, &json!(3)));
        assert!(!type_ok(Kind::U64, &json!(-3)));
        assert!(!type_ok(Kind::U64, &json!("3")));
        assert!(type_ok(Kind::OptStr, &Value::Null));
        assert!(!type_ok(Kind::Str, &Value::Null));
        let entry = json!([{"owner": "o", "github_user": "u"}]);
        assert!(type_ok(Kind::OwnerMap, &entry));
        assert!(!type_ok(Kind::OwnerMap, &json!([{"owner": "o"}])));
        assert!(!type_ok(
            Kind::OwnerMap,
            &json!([{"owner": "o", "github_user": 1}])
        ));
        let extra = json!([{"owner": "o", "github_user": "u", "x": "y"}]);
        assert!(!type_ok(Kind::OwnerMap, &extra));
    }
}
