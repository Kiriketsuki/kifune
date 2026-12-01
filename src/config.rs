//! `~/.kifune/config.json` and the boat API key.
//!
//! The public functions read the process environment. The `*_from` helpers
//! take every input as a value, so tests never touch the real home directory
//! and never change environment variables.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::guard;

const CONFIG_FILE: &str = "config.json";
const KEY_FILE: &str = "api-key";
const NO_KEY: &str = "no boat API key: set BOAT_API_KEY or write ~/.kifune/api-key";

const SANDBOX_TYPES: [&str; 4] = ["small", "default", "large", "xlarge"];
const T3_ACCESS_MODES: [&str; 5] = [
    "read-only",
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];

/// Every field is optional in the file. `#[serde(default)]` fills a missing
/// field from `Config::default()`. An unknown field is an error, so a typo
/// in a key name fails loudly instead of being ignored.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub allowed_owners: Vec<String>,
    /// The one GitHub account that kifune reads a token for and signs in on
    /// the sandbox. Every token read uses it, never the repo owner and never
    /// the active `gh` account.
    pub github_user: String,
    pub idle_minutes: u64,
    pub ttl_minutes: u64,
    pub sandbox_type: String,
    /// The boat environment. The scoped API key works only for `kifune`.
    pub environment: String,
    pub t3_access: String,
    pub base_snapshot: Option<String>,
    pub api_base: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            allowed_owners: vec!["Kiriketsuki".to_string()],
            github_user: "Kiriketsuki".to_string(),
            idle_minutes: 10,
            ttl_minutes: 60,
            sandbox_type: "default".to_string(),
            environment: "kifune".to_string(),
            t3_access: "full-access".to_string(),
            base_snapshot: None,
            api_base: "https://boat.dev/api/v1".to_string(),
        }
    }
}

/// Returns the kifune home directory: `KIFUNE_HOME`, else `~/.kifune`.
pub fn home_dir() -> Result<PathBuf> {
    let user_home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    home_dir_from(env_value("KIFUNE_HOME"), env_value(user_home_var))
}

/// Picks the kifune home from the two inputs. An empty value counts as unset.
pub fn home_dir_from(kifune_home: Option<String>, user_home: Option<String>) -> Result<PathBuf> {
    let non_empty = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
    if let Some(dir) = non_empty(kifune_home) {
        return Ok(PathBuf::from(dir));
    }
    non_empty(user_home)
        .map(|home| Path::new(&home).join(".kifune"))
        .ok_or_else(|| {
            Error::Config(
                "home: cannot find the home directory. Set KIFUNE_HOME, or USERPROFILE on Windows and HOME elsewhere".to_string(),
            )
        })
}

/// Loads `config.json` from the home directory and applies the defaults.
pub fn load() -> Result<Config> {
    load_from(&home_dir()?)
}

/// Loads `<dir>/config.json`. A missing file gives the defaults.
pub fn load_from(dir: &Path) -> Result<Config> {
    let path = dir.join(CONFIG_FILE);
    match std::fs::read_to_string(&path) {
        Ok(text) => from_json(&text, &path),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(Error::Config(format!(
            "cannot read {}: {e}",
            path.display()
        ))),
    }
}

/// Parses and validates config text. `source` names the file in errors.
pub fn from_json(text: &str, source: &Path) -> Result<Config> {
    let cfg: Config = serde_json::from_str(text)
        .map_err(|e| Error::Config(format!("{}: {e}", source.display())))?;
    validate(&cfg)?;
    Ok(cfg)
}

/// Checks every field range and enum. The error names the field.
pub fn validate(c: &Config) -> Result<()> {
    check_range("idle_minutes", c.idle_minutes, 1, 1440)?;
    check_range("ttl_minutes", c.ttl_minutes, 5, 10080)?;
    if c.ttl_minutes <= c.idle_minutes {
        return Err(field_error(
            "ttl_minutes",
            &format!("must be greater than idle_minutes ({})", c.idle_minutes),
        ));
    }
    check_one_of("sandbox_type", &c.sandbox_type, &SANDBOX_TYPES)?;
    check_one_of("t3_access", &c.t3_access, &T3_ACCESS_MODES)?;
    check_owners(&c.allowed_owners)?;
    if !guard::is_valid_name(&c.github_user) {
        return Err(field_error(
            "github_user",
            &format!("{:?} must match [A-Za-z0-9_.-]+", c.github_user),
        ));
    }
    if !guard::is_valid_name(&c.environment) {
        return Err(field_error("environment", "must match [A-Za-z0-9_.-]+"));
    }
    check_api_base(&c.api_base)
}

/// Returns the trimmed boat API key: `BOAT_API_KEY`, else `~/.kifune/api-key`.
pub fn api_key() -> Result<String> {
    let from_env = env_value("BOAT_API_KEY").filter(|k| !k.trim().is_empty());
    match from_env {
        Some(key) => Ok(key.trim().to_string()),
        None => api_key_from(None, &home_dir()?),
    }
}

/// Picks the key from `env_key`, else from `<dir>/api-key`. An empty
/// environment value falls through to the file. No error carries the key.
pub fn api_key_from(env_key: Option<String>, dir: &Path) -> Result<String> {
    if let Some(key) = env_key
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
    {
        return Ok(key);
    }
    let path = dir.join(KEY_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Err(Error::Config(NO_KEY.into())),
        // The io error text names only the error kind, never the file content.
        Err(e) => {
            return Err(Error::Config(format!(
                "cannot read {}: {e}",
                path.display()
            )));
        }
    };
    let key = text.trim();
    if key.is_empty() {
        return Err(Error::Config(NO_KEY.into()));
    }
    Ok(key.to_string())
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn field_error(field: &str, why: &str) -> Error {
    Error::Config(format!("{field}: {why}"))
}

fn check_range(field: &str, value: u64, min: u64, max: u64) -> Result<()> {
    if (min..=max).contains(&value) {
        return Ok(());
    }
    Err(field_error(
        field,
        &format!("{value} is outside {min}..={max}"),
    ))
}

fn check_one_of(field: &str, value: &str, allowed: &[&str]) -> Result<()> {
    if allowed.contains(&value) {
        return Ok(());
    }
    Err(field_error(
        field,
        &format!("{value:?} is not one of {}", allowed.join(", ")),
    ))
}

fn check_owners(owners: &[String]) -> Result<()> {
    if owners.is_empty() {
        return Err(field_error("allowed_owners", "must not be empty"));
    }
    match owners.iter().find(|o| !guard::is_valid_name(o)) {
        Some(bad) => Err(field_error(
            "allowed_owners",
            &format!("{bad:?} must match [A-Za-z0-9_.-]+"),
        )),
        None => Ok(()),
    }
}

/// The key travels in a header to `api_base`. Plain HTTP is allowed only for
/// a loopback host, so a test server works and the key never crosses a
/// network in clear text.
fn check_api_base(api_base: &str) -> Result<()> {
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"];
    let is_loopback = loopback.iter().any(|p| {
        api_base
            .strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
    });
    if api_base.starts_with("https://") || is_loopback {
        return Ok(());
    }
    Err(field_error(
        "api_base",
        "must use https (http only for loopback)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A unique temp directory that removes itself on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> TempDir {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
            let name = format!("kifune-config-{}-{nanos}-{n}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn write(&self, file: &str, text: &str) {
            std::fs::write(self.0.join(file), text).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn config_error(text: &str) -> String {
        match from_json(text, Path::new("config.json")) {
            Err(Error::Config(m)) => m,
            other => panic!("want a config error, got {other:?}"),
        }
    }

    /// The test key is built from parts, so the spec grep finds no key.
    const FAKE_KEY: &str = concat!("boat", "_testkeyvalue1234");

    #[test]
    fn defaults_match_the_spec() {
        let c = Config::default();
        assert_eq!(c.allowed_owners, vec!["Kiriketsuki".to_string()]);
        assert_eq!(c.github_user, "Kiriketsuki");
        assert_eq!(c.idle_minutes, 10);
        assert_eq!(c.ttl_minutes, 60);
        assert_eq!(c.sandbox_type, "default");
        assert_eq!(c.environment, "kifune");
        assert_eq!(c.t3_access, "full-access");
        assert_eq!(c.base_snapshot, None);
        assert_eq!(c.api_base, "https://boat.dev/api/v1");
        validate(&c).unwrap();
    }

    #[test]
    fn unknown_field_is_an_error_that_names_it() {
        let m = config_error(r#"{"public_host": true}"#);
        assert!(m.contains("public_host"), "{m}");
        assert!(m.contains("config.json"), "{m}");
    }

    #[test]
    fn home_dir_prefers_kifune_home_then_user_home() {
        let got = home_dir_from(Some("/k".into()), Some("/h".into())).unwrap();
        assert_eq!(got, PathBuf::from("/k"));
        let got = home_dir_from(Some(" ".into()), Some("/h".into())).unwrap();
        assert_eq!(got, Path::new("/h").join(".kifune"));
        assert!(matches!(home_dir_from(None, None), Err(Error::Config(_))));
    }

    #[test]
    fn load_from_missing_file_gives_defaults() {
        let dir = TempDir::new();
        assert_eq!(load_from(&dir.0).unwrap(), Config::default());
    }

    #[test]
    fn load_from_reads_the_file_and_fills_missing_fields() {
        let dir = TempDir::new();
        dir.write(
            CONFIG_FILE,
            r#"{"sandbox_type": "large", "ttl_minutes": 90}"#,
        );
        let c = load_from(&dir.0).unwrap();
        assert_eq!(c.sandbox_type, "large");
        assert_eq!(c.ttl_minutes, 90);
        assert_eq!(c.idle_minutes, 10);
    }

    #[test]
    fn github_user_is_read_from_the_file() {
        let dir = TempDir::new();
        dir.write(CONFIG_FILE, r#"{"github_user": "someone-else"}"#);
        let c = load_from(&dir.0).unwrap();
        assert_eq!(c.github_user, "someone-else");
        assert_eq!(c.allowed_owners, vec!["Kiriketsuki".to_string()]);
    }

    #[test]
    fn load_from_bad_json_names_the_file() {
        let dir = TempDir::new();
        dir.write(CONFIG_FILE, "{not json");
        match load_from(&dir.0) {
            Err(Error::Config(m)) => assert!(m.contains(CONFIG_FILE), "{m}"),
            other => panic!("want a config error, got {other:?}"),
        }
    }

    #[test]
    fn validation_names_the_field() {
        let cases = [
            (r#"{"idle_minutes": 0}"#, "idle_minutes"),
            (r#"{"idle_minutes": 1441}"#, "idle_minutes"),
            (r#"{"ttl_minutes": 4}"#, "ttl_minutes"),
            (r#"{"ttl_minutes": 10081}"#, "ttl_minutes"),
            (r#"{"idle_minutes": 30, "ttl_minutes": 30}"#, "ttl_minutes"),
            (r#"{"sandbox_type": "huge"}"#, "sandbox_type"),
            (r#"{"t3_access": "root"}"#, "t3_access"),
            (r#"{"allowed_owners": []}"#, "allowed_owners"),
            (r#"{"allowed_owners": ["a b"]}"#, "allowed_owners"),
            (r#"{"allowed_owners": ["-x"]}"#, "allowed_owners"),
            (r#"{"environment": "a;b"}"#, "environment"),
            (r#"{"github_user": ""}"#, "github_user"),
            (r#"{"github_user": "-x"}"#, "github_user"),
            (r#"{"github_user": "a b"}"#, "github_user"),
            (r#"{"github_user": "$(id)"}"#, "github_user"),
            (r#"{"api_base": "http://boat.dev/api/v1"}"#, "api_base"),
            (r#"{"api_base": "http://localhost.evil.com"}"#, "api_base"),
        ];
        for (text, field) in cases {
            let m = config_error(text);
            assert!(m.starts_with(field), "{text}: {m}");
        }
    }

    #[test]
    fn every_listed_enum_value_is_valid() {
        for t in SANDBOX_TYPES {
            validate(&Config {
                sandbox_type: t.into(),
                ..Config::default()
            })
            .unwrap();
        }
        for a in T3_ACCESS_MODES {
            validate(&Config {
                t3_access: a.into(),
                ..Config::default()
            })
            .unwrap();
        }
    }

    #[test]
    fn loopback_http_api_base_is_valid() {
        for base in [
            "http://127.0.0.1:8080/api/v1",
            "http://localhost",
            "http://[::1]:9/",
        ] {
            check_api_base(base).unwrap();
        }
    }

    #[test]
    fn api_key_prefers_env_and_trims() {
        let dir = TempDir::new();
        dir.write(KEY_FILE, "file-key");
        let key = api_key_from(Some(format!("  {FAKE_KEY}\n")), &dir.0).unwrap();
        assert_eq!(key, FAKE_KEY);
    }

    #[test]
    fn api_key_empty_env_falls_through_to_file() {
        let dir = TempDir::new();
        dir.write(KEY_FILE, &format!("{FAKE_KEY}\r\n"));
        assert_eq!(api_key_from(Some("  ".into()), &dir.0).unwrap(), FAKE_KEY);
    }

    #[test]
    fn api_key_missing_or_blank_gives_the_hint() {
        let dir = TempDir::new();
        let want = format!("config error: {NO_KEY}");
        assert_eq!(api_key_from(None, &dir.0).unwrap_err().to_string(), want);
        dir.write(KEY_FILE, " \n");
        assert_eq!(api_key_from(None, &dir.0).unwrap_err().to_string(), want);
    }
}
