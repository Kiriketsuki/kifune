//! The config that `kifune stats` needs: the peers and the private-repo
//! rule. A config that does not load never makes a private repo public.
//!
//! When `config::resolve` fails, this module reads the config file as
//! plain JSON. It takes each valid name in the file's `peers`, and ignores
//! the env and the flags for them. It takes `explicit_owners` from the
//! file only when it reads cleanly and no env variable or `--config-set`
//! flag sets it. Otherwise it fails closed: every owner outside
//! `allowed_owners` is private, and with no readable `allowed_owners`
//! every owner is private. An env variable or a flag for `allowed_owners`
//! makes the file value untrusted in the same way.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::config::{self, CONFIG_FILE, keys};
use crate::guard;

/// The longest config error text that the note keeps.
const ERROR_CHARS: usize = 120;

/// The stats view of the config.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatsConfig {
    pub peers: Vec<String>,
    /// The `explicit_owners` owners.
    pub explicit_owners: Vec<String>,
    /// Set only when the config did not load and `explicit_owners` could
    /// not be read. Every owner outside this set is then private.
    pub public_owners: Option<BTreeSet<String>>,
    /// One line for the terminal when the config did not load.
    pub note: Option<String>,
}

/// Loads the stats config. It needs no `kifune init`.
pub fn load() -> StatsConfig {
    match config::resolve() {
        Ok(r) => from_config(&r.config),
        Err(e) => {
            let text = config::config_dir()
                .ok()
                .and_then(|d| std::fs::read_to_string(d.join(CONFIG_FILE)).ok());
            let flags = config::config_set_keys();
            let env = |k: &str| std::env::var_os(keys::env_name(k)).is_some();
            let set = |k: &str| is_set(k, &env, &flags);
            from_raw(text.as_deref(), &e.to_string(), &set)
        }
    }
}

/// True when an env variable or a `--config-set` flag sets `key`.
/// `flag_keys` holds the keys of the flags, from `config::set_keys`.
pub fn is_set(key: &str, env_set: &dyn Fn(&str) -> bool, flag_keys: &[String]) -> bool {
    env_set(key) || flag_keys.iter().any(|f| f == key)
}

/// The stats config of a config that loaded.
pub fn from_config(c: &config::Config) -> StatsConfig {
    StatsConfig {
        peers: c.peers.clone(),
        explicit_owners: c.explicit_owners.iter().map(|x| x.owner.clone()).collect(),
        public_owners: None,
        note: None,
    }
}

/// The stats config of a config that did not load. `text` is the config
/// file, `error` the load error, and `env_set` tells whether an env
/// variable or a `--config-set` flag sets a key.
pub fn from_raw(text: Option<&str>, error: &str, env_set: &dyn Fn(&str) -> bool) -> StatsConfig {
    let file: Value = text
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or(Value::Null);
    let peers = strings(&file["peers"])
        .map(|v| v.into_iter().filter(|p| config::is_valid_peer(p)).collect())
        .unwrap_or_default();
    let explicit = (!env_set("explicit_owners"))
        .then(|| owners(&file["explicit_owners"], file.is_object()))
        .flatten();
    let short: String = error.chars().take(ERROR_CHARS).collect();
    let short = guard::clean_reason(&short);
    match explicit {
        Some(explicit_owners) => StatsConfig {
            peers,
            explicit_owners,
            public_owners: None,
            note: Some(format!(
                "the config did not load ({short}). Stats read explicit_owners from the file"
            )),
        },
        None => {
            let public: BTreeSet<String> = (!env_set("allowed_owners"))
                .then(|| strings(&file["allowed_owners"]))
                .flatten()
                .unwrap_or_default()
                .into_iter()
                .map(|o| o.to_ascii_lowercase())
                .collect();
            StatsConfig {
                peers,
                explicit_owners: Vec::new(),
                public_owners: Some(public),
                note: Some(format!(
                    "the config did not load ({short}). Every repo outside allowed_owners shows as private work"
                )),
            }
        }
    }
}

/// A list of strings, or `None` when the value is not one.
fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_str().map(str::to_string))
        .collect()
}

/// The owners of an `explicit_owners` value. A missing key in a file that
/// parsed means no entry. Any other shape gives `None`.
fn owners(v: &Value, parsed: bool) -> Option<Vec<String>> {
    match v {
        Value::Null if parsed => Some(Vec::new()),
        Value::Array(items) => items
            .iter()
            .map(|i| {
                i["owner"]
                    .as_str()
                    .filter(|o| guard::is_valid_name(o))
                    .map(str::to_string)
            })
            .collect(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> bool {
        false
    }

    #[test]
    fn a_readable_file_keeps_its_explicit_owners() {
        let text = r#"{"version": 2, "ttl_minutes": 1, "peers": ["kiwork", "-bad"],
            "explicit_owners": [{"owner": "example-org", "github_user": "example-user"}]}"#;
        let c = from_raw(Some(text), "ttl_minutes must be greater", &none);
        assert_eq!(c.peers, ["kiwork"]);
        assert_eq!(c.explicit_owners, ["example-org"]);
        assert_eq!(c.public_owners, None);
        assert!(c.note.unwrap().contains("did not load"));
    }

    #[test]
    fn an_unreadable_file_fails_closed() {
        let c = from_raw(Some("{not json"), "bad json", &none);
        assert_eq!(c.public_owners, Some(BTreeSet::new()));
        let text = r#"{"allowed_owners": ["Octo-User"], "explicit_owners": "x"}"#;
        let c = from_raw(Some(text), "bad shape", &none);
        assert_eq!(c.public_owners, Some(["octo-user".to_string()].into()));
    }

    #[test]
    fn an_env_variable_makes_the_file_untrusted() {
        let text = r#"{"allowed_owners": ["octo-user"], "explicit_owners": []}"#;
        let env = |k: &str| k == "explicit_owners";
        let c = from_raw(Some(text), "bad env", &env);
        assert_eq!(c.public_owners, Some(["octo-user".to_string()].into()));
        let both = |_: &str| true;
        let c = from_raw(Some(text), "bad env", &both);
        assert_eq!(c.public_owners, Some(BTreeSet::new()));
    }

    #[test]
    fn a_config_set_flag_makes_the_file_untrusted() {
        let text = r#"{"allowed_owners": ["octo-user"], "explicit_owners": []}"#;
        let items = |list: &[&str]| -> Vec<String> {
            config::set_keys(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        };
        let run = |flags: Vec<String>| {
            from_raw(Some(text), "bad", &|k: &str| is_set(k, &none, &flags))
        };
        let c = run(items(&["explicit_owners=example-org:example-user"]));
        assert_eq!(c.public_owners, Some(["octo-user".to_string()].into()));
        let c = run(items(&["explicit_owners=x:y", "allowed_owners=octo-user"]));
        assert_eq!(c.public_owners, Some(BTreeSet::new()));
        let c = run(items(&["idle_minutes=5", "no-equals-sign"]));
        assert_eq!(c.public_owners, None, "an unrelated key changes nothing");
        assert!(c.explicit_owners.is_empty());
    }

    #[test]
    fn no_file_fails_closed() {
        let c = from_raw(None, "bad env", &none);
        assert_eq!(c.public_owners, Some(BTreeSet::new()));
    }
}
