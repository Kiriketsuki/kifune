//! The local T3 CLI seam: the `T3Cli` trait and its process wrapper.
//!
//! On Windows the wrapper does not run `t3.cmd`. cmd.exe treats `&` in a
//! link URL as a command separator, so the wrapper parses `t3.cmd` and starts
//! the bundled exe directly with the same arguments and environment.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::error::{Error, Result};

mod interrupt;
mod parse;
mod run;
pub mod version;

pub use parse::{
    CmdLaunch, parse_env_list, parse_link_output, parse_t3_cmd, parse_version, pick_linked,
    resolve_link, settings_enabled, urls_match,
};
pub use run::{
    RunOutput, hide_window, run_captured, run_captured_tree, run_captured_tree_capped,
    run_captured_tree_capped_input, run_captured_tree_input, scrub,
};

/// A link waits for the remote server to answer the pairing, so it gets more time.
const LINK_TIMEOUT: Duration = Duration::from_secs(90);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// One entry of `t3 environment list --json`. Serde ignores unknown fields.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedEnv {
    pub environment_id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub access: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

pub trait T3Cli: Send + Sync {
    /// Returns the bare version, for example "0.1.13".
    fn version(&self) -> Result<String>;
    fn linked_environments_enabled(&self) -> Result<bool>;
    fn link(&self, url: &str, pairing_code: &str, access: &str) -> Result<LinkedEnv>;
    fn list(&self) -> Result<Vec<LinkedEnv>>;
    /// Removes a link. An id that is not linked counts as success.
    fn unlink(&self, environment_id: &str) -> Result<()>;
}

#[derive(Debug, Clone)]
enum Launch {
    Direct(PathBuf),
    Electron {
        cli_path: PathBuf,
        launch: CmdLaunch,
        child_home: Option<PathBuf>,
    },
}

/// The environment values that discovery reads. Tests build one by hand,
/// because edition 2024 makes `std::env::set_var` unsafe.
#[derive(Debug, Clone, Default)]
pub struct DiscoverEnv {
    pub override_cli: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub t3_home: Option<PathBuf>,
    pub path: Option<OsString>,
    pub windows: bool,
}

impl DiscoverEnv {
    pub fn from_process() -> Self {
        let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let non_empty = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        Self {
            override_cli: non_empty("KIFUNE_T3_CLI").map(PathBuf::from),
            home: non_empty(home_var).map(PathBuf::from),
            t3_home: non_empty("T3CODE_HOME").map(PathBuf::from),
            path: non_empty("PATH"),
            windows: cfg!(windows),
        }
    }
}

/// Returns the CLI paths to try, best first. `KIFUNE_T3_CLI` wins outright.
pub fn cli_candidates(env: &DiscoverEnv) -> Vec<PathBuf> {
    if let Some(cli) = &env.override_cli {
        return vec![cli.clone()];
    }
    if env.windows {
        return env
            .home
            .iter()
            .map(|h| h.join(".t3").join("bin").join("t3.cmd"))
            .collect();
    }
    let on_path = env.path.iter().flat_map(std::env::split_paths);
    let mut out: Vec<PathBuf> = on_path.map(|dir| dir.join("t3")).collect();
    if let Some(home) = &env.home {
        out.push(home.join(".t3").join("bin").join("t3"));
        out.push(home.join(".local").join("bin").join("t3"));
    }
    out
}

/// Runs the local `t3` CLI as a child process.
#[derive(Debug, Clone)]
pub struct ProcessT3 {
    launch: Launch,
    base_dir: PathBuf,
}

impl ProcessT3 {
    /// Finds the CLI from the process environment. It starts no process,
    /// because `main` calls it before every command.
    pub fn discover() -> Result<Self> {
        Self::discover_in(&DiscoverEnv::from_process())
    }

    pub fn discover_in(env: &DiscoverEnv) -> Result<Self> {
        let candidates = cli_candidates(env);
        match candidates.iter().find(|p| p.is_file()) {
            Some(cli) => Self::from_cli_path(cli, env),
            None if env.override_cli.is_some() => Err(Error::Config(format!(
                "KIFUNE_T3_CLI points to {}, which is not a file",
                candidates[0].display()
            ))),
            None => Err(Error::Config(
                "t3 CLI not found: open T3 Code once, or set KIFUNE_T3_CLI".into(),
            )),
        }
    }

    /// Builds the wrapper for a known CLI path. It parses a `.cmd` path.
    pub fn from_cli_path(cli: &Path, env: &DiscoverEnv) -> Result<Self> {
        let default_base = || {
            env.home
                .as_ref()
                .map_or(PathBuf::from(".t3"), |h| h.join(".t3"))
        };
        if !is_cmd_file(cli) {
            let base_dir = env.t3_home.clone().unwrap_or_else(default_base);
            return Ok(Self {
                launch: Launch::Direct(cli.to_path_buf()),
                base_dir,
            });
        }
        let text = std::fs::read_to_string(cli)
            .map_err(|e| Error::Config(format!("cannot read {}: {e}", cli.display())))?;
        let launch = parse_t3_cmd(&text)?;
        if !launch.exe.is_file() {
            return Err(Error::Config(format!(
                "T3 Code has moved or been removed. Open the app once to update {}",
                cli.display()
            )));
        }
        // t3.cmd sets T3CODE_HOME only when the caller has not set it.
        let child_home = env
            .t3_home
            .is_none()
            .then(|| launch.t3_home.clone())
            .flatten();
        let base_dir = env.t3_home.clone().or_else(|| launch.t3_home.clone());
        let cli_path = launch.cli_path.clone().unwrap_or_else(|| cli.to_path_buf());
        Ok(Self {
            base_dir: base_dir.unwrap_or_else(default_base),
            launch: Launch::Electron {
                cli_path,
                launch,
                child_home,
            },
        })
    }

    /// The T3 home directory that holds `userdata/settings.json`.
    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    fn command(&self) -> Command {
        let mut cmd = match &self.launch {
            Launch::Direct(cli) => Command::new(cli),
            Launch::Electron {
                cli_path,
                launch,
                child_home,
            } => {
                let mut c = Command::new(&launch.exe);
                c.arg(&launch.script)
                    .env("ELECTRON_RUN_AS_NODE", "1")
                    .env("T3CODE_DESKTOP_CLI_LAUNCHER", "1")
                    .env("T3CODE_CLI_PATH", cli_path);
                if let Some(home) = child_home {
                    c.env("T3CODE_HOME", home);
                }
                c
            }
        };
        // kifune mcp owns stdin and stdout for JSON-RPC. A child must not inherit them.
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        cmd
    }

    /// Runs one t3 call and returns stdout. Errors never hold the args. The
    /// wrapper masks `secret` in every error text.
    fn call(
        &self,
        what: &str,
        args: &[&str],
        timeout: Duration,
        secret: Option<&str>,
    ) -> Result<String> {
        let mut cmd = self.command();
        cmd.args(args);
        let out = run_captured(cmd, timeout)
            .map_err(|e| Error::T3(scrub(&format!("cannot run t3 {what}: {e}"), secret)))?
            .ok_or_else(|| {
                Error::T3(format!("t3 {what} timed out after {} s", timeout.as_secs()))
            })?;
        if out.status.success() {
            return Ok(out.stdout);
        }
        let detail = if out.stderr.trim().is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };
        let code = out
            .status
            .code()
            .map_or("a signal".to_string(), |c| c.to_string());
        let text = format!("t3 {what} exited with {code}: {}", detail.trim());
        Err(Error::T3(scrub(&text, secret)))
    }
}

impl T3Cli for ProcessT3 {
    fn version(&self) -> Result<String> {
        parse_version(&self.call("--version", &["--version"], CALL_TIMEOUT, None)?)
    }

    fn linked_environments_enabled(&self) -> Result<bool> {
        let installed = self.version()?;
        let version = version::parse(&installed).ok_or_else(|| {
            Error::T3("cannot determine environment support from T3 version".into())
        })?;
        if version.environments_always_enabled() {
            return self.list().map(|_| true);
        }
        let path = self.base_dir.join("userdata").join("settings.json");
        match std::fs::read_to_string(&path) {
            Ok(text) if settings_enabled(&text)? => self.list().map(|_| true),
            Ok(_) => Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(Error::Config(format!(
                "cannot read {}: {e}",
                path.display()
            ))),
        }
    }

    fn link(&self, url: &str, pairing_code: &str, access: &str) -> Result<LinkedEnv> {
        let mut args = vec!["environment", "link", url];
        args.extend(["--pairing-code", pairing_code, "--access", access]);
        let out = self.call("environment link", &args, LINK_TIMEOUT, Some(pairing_code))?;
        resolve_link(self.list(), url, parse_link_output(&out))
    }

    fn list(&self) -> Result<Vec<LinkedEnv>> {
        let args = ["environment", "list", "--json"];
        parse_env_list(&self.call("environment list", &args, CALL_TIMEOUT, None)?)
    }

    /// Runs unlink first. On a failure it checks the list, and an id that is
    /// absent counts as success. Nobody has measured the "not linked" error
    /// text, so the wrapper does not match on it.
    fn unlink(&self, environment_id: &str) -> Result<()> {
        let args = ["environment", "unlink", environment_id];
        let Err(err) = self.call("environment unlink", &args, CALL_TIMEOUT, None) else {
            return Ok(());
        };
        match self.list() {
            Ok(envs) if !envs.iter().any(|e| e.environment_id == environment_id) => Ok(()),
            _ => Err(err),
        }
    }
}

fn is_cmd_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}
