//! MCP client registration: the `kifune mcp` entry in Claude Code and Codex.
//!
//! Each client shells out to its own CLI with no shell in between. kifune
//! passes the absolute exe path as the server command, so the entry works
//! from any directory. `register` makes the call idempotent: an entry with
//! the same command and args stays, and a different one is replaced.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::error::{Error, Result, redact};
use crate::t3::{RunOutput, hide_window, run_captured};

/// The server name that kifune registers in every client.
pub const SERVER_NAME: &str = "kifune";

/// A client CLI is a Node program, so a cold start can take some seconds.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(60);

/// The text both clients print when no entry has the name.
const NOT_FOUND_TEXT: &str = "No MCP server named";

/// One stdio MCP server entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub command: String,
    pub args: Vec<String>,
}

impl Entry {
    /// The `kifune mcp` entry for the exe at `exe`.
    pub fn kifune(exe: &Path) -> Entry {
        Entry {
            command: exe.display().to_string(),
            args: vec!["mcp".to_string()],
        }
    }
}

/// One MCP client that kifune can register with.
pub trait McpClient {
    /// The client name that `init` prints, such as `claude` or `codex`.
    fn name(&self) -> &'static str;
    /// True when the client CLI is on PATH.
    fn detect(&self) -> bool;
    /// Returns the user-scope `kifune` entry, or `None` when there is none.
    fn get(&self) -> Result<Option<Entry>>;
    fn add(&self, entry: &Entry) -> Result<()>;
    fn remove(&self) -> Result<()>;
}

/// What `register` did, or would do in a dry run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The client CLI is not on PATH.
    NotFound,
    /// The same entry exists.
    Unchanged,
    Added,
    /// A different entry existed, and the new one replaced it.
    Replaced,
}

/// Makes the client hold `want`. With `dry_run`, it only reads.
pub fn register(client: &dyn McpClient, want: &Entry, dry_run: bool) -> Result<Outcome> {
    if !client.detect() {
        return Ok(Outcome::NotFound);
    }
    let outcome = match client.get()? {
        Some(have) if same_entry(&have, want) => return Ok(Outcome::Unchanged),
        Some(_) => Outcome::Replaced,
        None => Outcome::Added,
    };
    if dry_run {
        return Ok(outcome);
    }
    if outcome == Outcome::Replaced {
        client.remove()?;
    }
    client.add(want)?;
    Ok(outcome)
}

/// Compares two entries. The command compares with `/` and `\` as one
/// separator, and with no case on Windows, because Claude Code stores the
/// path with forward slashes.
pub fn same_entry(a: &Entry, b: &Entry) -> bool {
    normalise(&a.command) == normalise(&b.command) && a.args == b.args
}

fn normalise(command: &str) -> String {
    let slashed = command.trim().replace('\\', "/");
    if cfg!(windows) {
        slashed.to_lowercase()
    } else {
        slashed
    }
}

/// Finds `name` on the process PATH. See `find_in`.
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    find_in(
        name,
        std::env::var_os("PATH"),
        std::env::var("PATHEXT").ok(),
        cfg!(windows),
    )
}

/// Finds `name` in the `path` dirs. On Windows it tries each `pathext`
/// extension and never the bare name, because npm puts a sh script with no
/// extension next to each `.cmd` shim.
pub fn find_in(
    name: &str,
    path: Option<OsString>,
    pathext: Option<String>,
    windows: bool,
) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = path.iter().flat_map(std::env::split_paths).collect();
    let names: Vec<String> = if windows {
        let exts = pathext.unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string());
        exts.split(';')
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(|e| format!("{name}{}", e.to_ascii_lowercase()))
            .collect()
    } else {
        vec![name.to_string()]
    };
    dirs.iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

/// Runs `exe` with `args`, no shell, stdin closed, and returns the output.
/// A timeout is an error. The error names the tool and the action only.
pub fn run_tool(exe: &Path, args: &[&str], timeout: Duration, what: &str) -> Result<RunOutput> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    run_captured(cmd, timeout)
        .map_err(|e| Error::Config(format!("cannot run {what}: {e}")))?
        .ok_or_else(|| Error::Config(format!("{what} timed out after {} s", timeout.as_secs())))
}

/// Turns a failed run into an error with the redacted output.
pub fn failure(what: &str, out: &RunOutput) -> Error {
    let detail = if out.stderr.trim().is_empty() {
        &out.stdout
    } else {
        &out.stderr
    };
    let code = out
        .status
        .code()
        .map_or("a signal".to_string(), |c| c.to_string());
    Error::Config(redact(&format!(
        "{what} exited with {code}: {}",
        detail.trim()
    )))
}

/// The two clients that kifune knows, each found on the process PATH.
pub fn live_clients() -> Vec<Box<dyn McpClient>> {
    vec![
        Box::new(ClaudeCode {
            exe: find_on_path("claude"),
        }),
        Box::new(Codex {
            exe: find_on_path("codex"),
        }),
    ]
}

/// Claude Code: `claude mcp get|add|remove` at user scope.
#[derive(Debug, Clone)]
pub struct ClaudeCode {
    pub exe: Option<PathBuf>,
}

/// Codex: `codex mcp get|add|remove`. Codex has one user config
/// (`~/.codex/config.toml`) and no scope flag.
#[derive(Debug, Clone)]
pub struct Codex {
    pub exe: Option<PathBuf>,
}

fn exe_of<'a>(exe: &'a Option<PathBuf>, name: &str) -> Result<&'a Path> {
    exe.as_deref()
        .ok_or_else(|| Error::Config(format!("{name} is not on PATH")))
}

/// Runs a client call. `Ok(None)` means the client said the entry does not
/// exist.
fn client_call(exe: &Path, args: &[&str], what: &str) -> Result<Option<RunOutput>> {
    let out = run_tool(exe, args, CLIENT_TIMEOUT, what)?;
    if out.status.success() {
        return Ok(Some(out));
    }
    if out.stdout.contains(NOT_FOUND_TEXT) || out.stderr.contains(NOT_FOUND_TEXT) {
        return Ok(None);
    }
    Err(failure(what, &out))
}

/// Turns an add failure into an error that also prints the manual command,
/// because Rust refuses some arguments for a `.cmd` shim on Windows.
fn add_error(e: Error, manual: &str) -> Error {
    Error::Config(format!("{e}. Run it by hand: {manual}"))
}

impl McpClient for ClaudeCode {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn detect(&self) -> bool {
        self.exe.is_some()
    }

    fn get(&self) -> Result<Option<Entry>> {
        let exe = exe_of(&self.exe, "claude")?;
        let args = ["mcp", "get", SERVER_NAME];
        Ok(client_call(exe, &args, "claude mcp get")?.and_then(|o| parse_claude_get(&o.stdout)))
    }

    fn add(&self, entry: &Entry) -> Result<()> {
        let exe = exe_of(&self.exe, "claude")?;
        let mut args = vec!["mcp", "add", SERVER_NAME, "--scope", "user", "--"];
        args.push(&entry.command);
        args.extend(entry.args.iter().map(String::as_str));
        let manual = format!("claude {}", args.join(" "));
        let out = run_tool(exe, &args, CLIENT_TIMEOUT, "claude mcp add")
            .map_err(|e| add_error(e, &manual))?;
        if !out.status.success() {
            return Err(add_error(failure("claude mcp add", &out), &manual));
        }
        Ok(())
    }

    fn remove(&self) -> Result<()> {
        let exe = exe_of(&self.exe, "claude")?;
        let args = ["mcp", "remove", SERVER_NAME, "-s", "user"];
        client_call(exe, &args, "claude mcp remove").map(|_| ())
    }
}

impl McpClient for Codex {
    fn name(&self) -> &'static str {
        "codex"
    }

    fn detect(&self) -> bool {
        self.exe.is_some()
    }

    fn get(&self) -> Result<Option<Entry>> {
        let exe = exe_of(&self.exe, "codex")?;
        let args = ["mcp", "get", SERVER_NAME, "--json"];
        match client_call(exe, &args, "codex mcp get")? {
            Some(out) => parse_codex_get(&out.stdout),
            None => Ok(None),
        }
    }

    fn add(&self, entry: &Entry) -> Result<()> {
        let exe = exe_of(&self.exe, "codex")?;
        let mut args = vec!["mcp", "add", SERVER_NAME, "--"];
        args.push(&entry.command);
        args.extend(entry.args.iter().map(String::as_str));
        let manual = format!("codex {}", args.join(" "));
        let out = run_tool(exe, &args, CLIENT_TIMEOUT, "codex mcp add")
            .map_err(|e| add_error(e, &manual))?;
        if !out.status.success() {
            return Err(add_error(failure("codex mcp add", &out), &manual));
        }
        Ok(())
    }

    fn remove(&self) -> Result<()> {
        let exe = exe_of(&self.exe, "codex")?;
        let args = ["mcp", "remove", SERVER_NAME];
        client_call(exe, &args, "codex mcp remove").map(|_| ())
    }
}

/// Parses `claude mcp get kifune`. It returns `None` unless the entry is
/// at user scope, because `init` manages the user entry only. Claude prints
/// the args joined with spaces, so an arg that holds a space splits here.
pub fn parse_claude_get(text: &str) -> Option<Entry> {
    let field = |name: &str| {
        text.lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix(name).map(str::trim))
    };
    let scope = field("Scope:")?;
    if !scope.starts_with("User") {
        return None;
    }
    let command = field("Command:")?.to_string();
    let args = field("Args:")
        .map(|a| a.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    Some(Entry { command, args })
}

/// Parses `codex mcp get kifune --json`. The command and args sit under
/// `transport`, as `codex mcp list --json` 0.172.0 prints them. A top-level
/// `command` also counts. An entry with no command (a URL server) gives an
/// entry with an empty command, which never matches.
pub fn parse_codex_get(text: &str) -> Result<Option<Entry>> {
    let v: Value = serde_json::from_str(text.trim())
        .map_err(|e| Error::Config(format!("codex mcp get --json: cannot parse: {e}")))?;
    let source = v.get("transport").filter(|t| t.is_object()).unwrap_or(&v);
    let command = source
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let args = source
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(Entry { command, args }))
}
