//! The boat CLI seam that `kifune init` uses: sign in, set up the boat
//! environment, and mint, list and revoke API keys.
//!
//! Only `init` runs the boat CLI. Every other command talks to the REST API
//! with the stored key. The secret from `api-key create` never reaches an
//! error, a log line or a `Debug` output.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::clients::{failure, find_on_path};
use crate::error::{Error, Result};
use crate::t3::{RunOutput, hide_window, run_captured};

/// The install command for each platform, printed when `boat` is missing.
pub const INSTALL_UNIX: &str = "curl -fsSL https://boat.dev/install | sh";
pub const INSTALL_WINDOWS: &str = "irm https://boat.dev/install.ps1 | iex";

/// The preset and lifetime of the key that `init` mints.
pub const KEY_PRESET: &str = "ci";
pub const KEY_TTL: &str = "90d";

/// A list or a status call reads one API page.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// The settings that `init` wants on the environment. `matches_wanted`
/// and `ProcessBoatCli::configure_environment` must agree on them.
const ENV_SET_ARGS: [&str; 12] = [
    "--safe-for-third-parties",
    "false",
    "--github",
    "false",
    "--agents-credentials",
    "true",
    "--secrets",
    "false",
    "--boat-credentials",
    "false",
    "--inbound",
    "boat-only",
];

/// One boat environment from `boat env list --json`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BoatEnv {
    pub id: String,
    pub name: String,
    pub safe_for_third_parties: bool,
    pub pass_github: bool,
    pub pass_agents_credentials: bool,
    pub pass_secrets: bool,
    pub pass_sandbox_credentials: bool,
    pub inbound: Option<String>,
}

impl BoatEnv {
    /// True when the environment already has the settings that `init`
    /// wants. `init` skips `env set` then, because each `env set` mints a
    /// new environment version.
    pub fn matches_wanted(&self) -> bool {
        !self.safe_for_third_parties
            && !self.pass_github
            && self.pass_agents_credentials
            && !self.pass_secrets
            && !self.pass_sandbox_credentials
            && self.inbound.as_deref() == Some("boat-only")
    }
}

/// One API key from `boat api-key list --json`. It holds no secret.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyInfo {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub last_four: String,
}

impl KeyInfo {
    /// True when `secret` starts with this key's prefix and ends with its
    /// last four characters. `init` finds the id of a stored key this way.
    pub fn matches_secret(&self, secret: &str) -> bool {
        !self.prefix.is_empty()
            && self.last_four.len() == 4
            && secret.len() > self.prefix.len() + 4
            && secret.starts_with(&self.prefix)
            && secret.ends_with(&self.last_four)
    }
}

/// A new key from `boat api-key create`. `Debug` hides the secret.
#[derive(Clone, PartialEq, Eq)]
pub struct MintedKey {
    pub id: Option<String>,
    pub secret: String,
}

impl std::fmt::Debug for MintedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MintedKey")
            .field("id", &self.id)
            .field("secret", &"***")
            .finish()
    }
}

/// The boat CLI calls that `init` makes.
pub trait BoatCli {
    /// True when `boat status --json` reports a signed-in account.
    fn signed_in(&self) -> Result<bool>;
    /// Runs `boat login` in the terminal. It opens the browser.
    fn login(&self) -> Result<()>;
    fn environments(&self) -> Result<Vec<BoatEnv>>;
    fn create_environment(&self, name: &str) -> Result<()>;
    /// Applies the wanted settings (see `BoatEnv::matches_wanted`).
    fn configure_environment(&self, name: &str) -> Result<()>;
    fn create_key(&self, name: &str, env_id: &str) -> Result<MintedKey>;
    fn list_keys(&self) -> Result<Vec<KeyInfo>>;
    fn revoke_key(&self, id: &str) -> Result<()>;
}

/// The install line for this platform.
pub fn install_line() -> &'static str {
    if cfg!(windows) {
        INSTALL_WINDOWS
    } else {
        INSTALL_UNIX
    }
}

/// Runs the real `boat` exe.
#[derive(Debug, Clone)]
pub struct ProcessBoatCli {
    exe: PathBuf,
}

impl ProcessBoatCli {
    /// Finds `boat` on PATH.
    pub fn discover() -> Option<Self> {
        find_on_path("boat").map(|exe| Self { exe })
    }

    pub fn new(exe: impl Into<PathBuf>) -> Self {
        Self { exe: exe.into() }
    }

    pub fn exe(&self) -> &Path {
        &self.exe
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.exe);
        // An update during setup changes the exe under the run.
        cmd.args(args).env("BOAT_NO_UPDATE", "1");
        cmd
    }

    /// Runs one call and returns the output of a success.
    fn call(&self, args: &[&str], what: &str) -> Result<RunOutput> {
        let mut cmd = self.command(args);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        let out = run_captured(cmd, CALL_TIMEOUT)
            .map_err(|e| Error::Config(format!("cannot run {what}: {e}")))?
            .ok_or_else(|| {
                Error::Config(format!(
                    "{what} timed out after {} s",
                    CALL_TIMEOUT.as_secs()
                ))
            })?;
        if !out.status.success() {
            return Err(failure(what, &out));
        }
        Ok(out)
    }
}

impl BoatCli for ProcessBoatCli {
    fn signed_in(&self) -> Result<bool> {
        let mut cmd = self.command(&["status", "--json"]);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        let out = run_captured(cmd, CALL_TIMEOUT)
            .map_err(|e| Error::Config(format!("cannot run boat status: {e}")))?
            .ok_or_else(|| Error::Config("boat status timed out".into()))?;
        // A signed-out CLI may exit non-zero and still print the JSON.
        Ok(parse_signed_in(&out.stdout))
    }

    fn login(&self) -> Result<()> {
        let status = self
            .command(&["login"])
            .status()
            .map_err(|e| Error::Config(format!("cannot run boat login: {e}")))?;
        if !status.success() {
            return Err(Error::Config("boat login did not finish".into()));
        }
        Ok(())
    }

    fn environments(&self) -> Result<Vec<BoatEnv>> {
        let out = self.call(&["env", "list", "--json"], "boat env list")?;
        parse_envs(&out.stdout)
    }

    /// Creates the environment safe: it injects nothing. The flag also stops
    /// the prompt in a terminal. `configure_environment` then opens only
    /// the agent logins, so a failed `env set` leaves nothing exposed.
    fn create_environment(&self, name: &str) -> Result<()> {
        let args = [
            "env",
            "new",
            name,
            "--safe-for-third-parties",
            "true",
            "--json",
        ];
        self.call(&args, "boat env new").map(|_| ())
    }

    fn configure_environment(&self, name: &str) -> Result<()> {
        let mut args = vec!["env", "set", name];
        args.extend(ENV_SET_ARGS);
        args.push("--json");
        self.call(&args, "boat env set").map(|_| ())
    }

    fn create_key(&self, name: &str, env_id: &str) -> Result<MintedKey> {
        let args = [
            "api-key", "create", name, "--preset", KEY_PRESET, "--ttl", KEY_TTL, "--env", env_id,
            "--json",
        ];
        let out = self.call(&args, "boat api-key create")?;
        parse_minted(&out.stdout)
    }

    fn list_keys(&self) -> Result<Vec<KeyInfo>> {
        let out = self.call(&["api-key", "list", "--json"], "boat api-key list")?;
        parse_keys(&out.stdout)
    }

    fn revoke_key(&self, id: &str) -> Result<()> {
        let args = ["api-key", "revoke", id, "--json"];
        self.call(&args, "boat api-key revoke").map(|_| ())
    }
}

/// True when `boat status --json` holds `account.signedIn: true`.
pub fn parse_signed_in(text: &str) -> bool {
    serde_json::from_str::<Value>(text.trim())
        .ok()
        .and_then(|v| v.pointer("/account/signedIn")?.as_bool())
        .unwrap_or(false)
}

fn json(text: &str, what: &str) -> Result<Value> {
    serde_json::from_str(text.trim())
        .map_err(|e| Error::Config(format!("{what}: cannot parse the JSON: {e}")))
}

fn text_at(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn flag_at(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

/// Parses `boat env list --json`. The `effective` object wins over the
/// top-level toggles, because it is what boat applies.
pub fn parse_envs(text: &str) -> Result<Vec<BoatEnv>> {
    let v = json(text, "boat env list")?;
    let items = v
        .get("environments")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Config("boat env list: no environments array".into()))?;
    Ok(items.iter().map(parse_env).collect())
}

fn parse_env(e: &Value) -> BoatEnv {
    let effective = e.get("effective").unwrap_or(&Value::Null);
    let pass = |key: &str| {
        flag_at(effective, key)
            .or_else(|| flag_at(e, key))
            .unwrap_or(false)
    };
    BoatEnv {
        id: text_at(e, "id"),
        name: text_at(e, "name"),
        safe_for_third_parties: flag_at(e, "safeForThirdParties").unwrap_or(false),
        pass_github: pass("passGithub"),
        pass_agents_credentials: pass("passAgentsCredentials"),
        pass_secrets: pass("passSecrets"),
        pass_sandbox_credentials: pass("passSandboxCredentials"),
        inbound: e
            .pointer("/network/inbound")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

/// Parses `boat api-key list --json`.
pub fn parse_keys(text: &str) -> Result<Vec<KeyInfo>> {
    let v = json(text, "boat api-key list")?;
    let items = v
        .get("apiKeys")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Config("boat api-key list: no apiKeys array".into()))?;
    Ok(items
        .iter()
        .map(|k| KeyInfo {
            id: text_at(k, "id"),
            name: text_at(k, "name"),
            prefix: text_at(k, "keyPrefix"),
            last_four: text_at(k, "keyLastFour"),
        })
        .collect())
}

/// Parses `boat api-key create --json`. The secret sits at `secret` or at
/// `apiKey.secret`, and the id at `id` or `apiKey.id`. No error holds the
/// text, because the text holds the secret.
pub fn parse_minted(text: &str) -> Result<MintedKey> {
    let v: Value = serde_json::from_str(text.trim()).map_err(|_| {
        Error::Config("boat api-key create: the output is not JSON. Revoke the key in boat".into())
    })?;
    let nested = v.get("apiKey").unwrap_or(&Value::Null);
    let pick = |key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .or_else(|| nested.get(key).and_then(Value::as_str))
            .map(str::to_string)
    };
    let secret = pick("secret")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            Error::Config(
                "boat api-key create: the output has no secret. Revoke the key in boat".into(),
            )
        })?;
    Ok(MintedKey {
        id: pick("id"),
        secret: secret.trim().to_string(),
    })
}

/// Turns a host name into a key name part: lower case, `[a-z0-9-]`, no
/// leading or trailing `-`. An empty result gives `host`.
pub fn key_name_for(hostname: &str) -> String {
    let mapped: String = hostname
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = mapped.trim_matches('-');
    let part = if trimmed.is_empty() { "host" } else { trimmed };
    format!("kifune-{part}")
}

/// Returns the host name: `COMPUTERNAME`, `HOSTNAME`, then `/etc/hostname`.
pub fn hostname() -> String {
    let env = |n: &str| std::env::var(n).ok().filter(|v| !v.trim().is_empty());
    env("COMPUTERNAME")
        .or_else(|| env("HOSTNAME"))
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_else(|| "host".to_string())
}
