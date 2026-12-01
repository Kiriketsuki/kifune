//! `kifune init`: set kifune up for one user, interactive or scripted.
//!
//! The run checks every input first (GitHub, T3, the boat environment name
//! and the risk gate), so a refusal changes nothing. Then it imports a v1
//! key, gets a boat key, writes the config and registers the MCP entries.
//! Each step prints one line `init: <step>: <status>`. A second run with
//! the same inputs changes nothing: see `docs/specs/todo/kifune-selfserve-spec.md`,
//! scenario "second init changes nothing".

use std::io::Write;
use std::path::PathBuf;

use crate::boatcli::BoatCli;
use crate::clients::McpClient;
use crate::config::{self, CONFIG_FILE, layers::Values};
use crate::error::{Error, Result, redact};
use crate::secrets::SecretStore;
use crate::t3::T3Cli;

mod finish;
mod gates;
mod key;
mod live;

pub use live::run;

/// The parsed `kifune init` flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    pub non_interactive: bool,
    pub github_user: Option<String>,
    /// `--allow-owner`, in the given order. Repeats are dropped.
    pub allow_owners: Vec<String>,
    /// `--gh-signin` gives `Some(true)`, `--no-gh-signin` gives `Some(false)`.
    pub gh_signin: Option<bool>,
    pub accept_risks: bool,
    pub boat_environment: Option<String>,
    pub no_mcp: bool,
    pub print_plan: bool,
    pub force_new_key: bool,
    pub boat_api_key_stdin: bool,
}

/// Asks the user a question. Only an interactive run calls it.
pub trait Prompter {
    fn yes_no(&mut self, question: &str, default: bool) -> Result<bool>;
    fn text(&mut self, question: &str) -> Result<String>;
    /// Reads one line with no echo, for a secret. Enter ends it.
    fn secret(&mut self, question: &str) -> Result<String>;
}

/// Reads the login of the active `gh` account.
pub trait GhLogin {
    fn login(&self) -> Option<String>;
}

/// A T3 CLI that discovery found, and the settings file it reads.
pub struct T3Found {
    pub cli: Box<dyn T3Cli>,
    pub settings: PathBuf,
}

/// Checks a boat key with one API call: `(api_base, key)`.
pub type VerifyKey<'a> = &'a dyn Fn(&str, &str) -> Result<()>;

/// Every input of `run_with`. `run` builds the live ones, and tests pass
/// fakes.
pub struct Deps<'a> {
    pub config_dir: PathBuf,
    /// The dir of the v1 `api-key` file, if any.
    pub legacy_dir: Option<PathBuf>,
    /// The key from `KIFUNE_BOAT_API_KEY` or `--boat-api-key-stdin`.
    pub env_key: Option<String>,
    /// Names where `env_key` came from, for the output.
    pub env_key_source: &'static str,
    pub store: &'a dyn SecretStore,
    /// The fallback note of the secret store, such as the Linux file store
    /// note. Only `init` prints it.
    pub store_note: Option<String>,
    /// Makes a new install id. `init` calls it only when the config has none.
    pub new_install_id: &'a dyn Fn() -> Result<String>,
    pub verify_key: VerifyKey<'a>,
    /// `None` when the boat CLI is not on PATH.
    pub boat_cli: Option<&'a dyn BoatCli>,
    pub gh: &'a dyn GhLogin,
    pub t3: Result<T3Found>,
    pub clients: Vec<&'a dyn McpClient>,
    /// The kifune exe that the MCP entries start.
    pub exe: PathBuf,
    pub hostname: String,
    pub prompt: &'a mut dyn Prompter,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

/// A refusal or a failure that ends the run with `code`.
#[derive(Debug)]
pub(crate) struct Stop {
    code: i32,
    step: String,
    message: String,
}

pub(crate) type Flow<T> = std::result::Result<T, Stop>;

pub(crate) fn stop(code: i32, step: &str, message: impl Into<String>) -> Stop {
    Stop {
        code,
        step: step.to_string(),
        message: message.into(),
    }
}

/// Maps a crate error to a stop at `step`, with its exit code.
pub(crate) fn at(step: &str) -> impl Fn(Error) -> Stop + '_ {
    move |e| stop(e.exit_code(), step, e.to_string())
}

/// Prints one step line.
pub(crate) fn line(out: &mut dyn Write, step: &str, status: &str) {
    // A closed stdout must not stop the setup half way.
    let _ = writeln!(out, "init: {step}: {status}");
}

/// The values that the gates resolve.
pub(crate) struct Inputs {
    pub github_user: String,
    pub owners: Vec<String>,
    pub environment: String,
    pub gh_signin: bool,
}

/// Runs `init` on the given dependencies and returns the exit code.
pub fn run_with(opts: &Options, d: &mut Deps) -> i32 {
    match flow(opts, d) {
        Ok(code) => code,
        Err(s) => {
            line(d.out, &s.step, "failed");
            let _ = writeln!(d.err, "kifune init: {}", redact(&s.message));
            s.code
        }
    }
}

fn flow(opts: &Options, d: &mut Deps) -> Flow<i32> {
    if let Some(note) = &d.store_note {
        let _ = writeln!(d.err, "{note}");
    }
    if opts.print_plan {
        let _ = writeln!(
            d.out,
            "init: plan only. kifune changes nothing in this run."
        );
    }
    let existing = config::read_file_layer(&d.config_dir)
        .map_err(at("config"))?
        .values;
    let (github_user, owners) = gates::github(opts, &existing, d)?;
    gates::t3(opts, d)?;
    let environment = gates::environment(opts, &existing)?;
    let gh_signin = gates::risks(opts, &existing, &github_user, d)?;
    let inputs = Inputs {
        github_user,
        owners,
        environment,
        gh_signin,
    };
    let pending = key::legacy_import(opts, d)?;
    let api_base =
        text_value(&existing, "api_base").unwrap_or_else(|| config::Config::default().api_base);
    key::boat_key(opts, d, &api_base, &inputs.environment, pending)?;
    let path = finish::write_config(opts, d, &existing, &inputs)?;
    let mcp_ok = finish::mcp(opts, d);
    finish::summary(opts, d, &path, mcp_ok);
    Ok(if mcp_ok { 0 } else { 1 })
}

/// A string value of the file layer.
pub(crate) fn text_value(values: &Values, key: &str) -> Option<String> {
    values
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The config file path in `dir`.
pub(crate) fn config_path(dir: &std::path::Path) -> PathBuf {
    dir.join(CONFIG_FILE)
}
