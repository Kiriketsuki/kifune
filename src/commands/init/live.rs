//! The live dependencies of `init`: the real store, boat CLI, `gh`, T3,
//! MCP clients and terminal.

use std::io::{BufRead, IsTerminal, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::{Deps, GhLogin, Options, Prompter, T3Found, run_with};
use crate::boat::{BoatApi, HttpBoat};
use crate::boatcli::{self, BoatCli, ProcessBoatCli};
use crate::clients::{self, McpClient};
use crate::commands::reap::KIFUNE_LABEL;
use crate::config;
use crate::error::{Error, Result, redact};
use crate::install;
use crate::secrets::ENV_KIFUNE_BOAT_API_KEY;
use crate::t3::{ProcessT3, hide_window, run_captured_tree};

/// Runs `init` with the live dependencies and returns the exit code.
pub fn run(opts: &Options) -> Result<i32> {
    let interactive = !opts.non_interactive && !opts.print_plan;
    if interactive && !std::io::stdin().is_terminal() {
        eprintln!("kifune init: no terminal for the questions. Use --non-interactive in scripts");
        return Ok(2);
    }
    if opts.boat_api_key_stdin && !opts.non_interactive {
        eprintln!("kifune init: --boat-api-key-stdin needs --non-interactive");
        return Ok(2);
    }
    let (env_key, env_key_source) = match given_key(opts) {
        Ok(given) => given,
        Err(e) => {
            eprintln!("kifune init: {}", redact(&e.to_string()));
            return Ok(1);
        }
    };
    let dirs = config::dirs()?;
    let verify = |base: &str, key: &str| -> Result<()> {
        HttpBoat::new(base.to_string(), key.to_string())
            .list_labelled(KIFUNE_LABEL)
            .map(|_| ())
    };
    let boat = ProcessBoatCli::discover();
    let live_clients = clients::live_clients();
    let mut prompt = TerminalPrompter;
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    let mut deps = Deps {
        config_dir: dirs.config.clone(),
        legacy_dir: config::legacy_key_dir(&dirs),
        env_key,
        env_key_source,
        store: config::secret_store(&dirs),
        store_note: config::secret_store_note(&dirs),
        new_install_id: &install::new_id,
        verify_key: &verify,
        boat_cli: boat.as_ref().map(|b| b as &dyn BoatCli),
        gh: &GhCliLogin,
        t3: ProcessT3::discover().map(|t| T3Found {
            settings: t.base_dir().join("userdata").join("settings.json"),
            cli: Box::new(t),
        }),
        clients: live_clients
            .iter()
            .map(|c| c.as_ref() as &dyn McpClient)
            .collect(),
        exe: std::env::current_exe()?,
        hostname: boatcli::hostname(),
        prompt: &mut prompt,
        out: &mut out,
        err: &mut err,
    };
    Ok(run_with(opts, &mut deps))
}

/// Reads the key from stdin or `KIFUNE_BOAT_API_KEY`, and names the source.
fn given_key(opts: &Options) -> Result<(Option<String>, &'static str)> {
    if opts.boat_api_key_stdin {
        let stdin = std::io::stdin();
        let terminal = stdin.is_terminal();
        let key = match stdin_prompt(terminal) {
            Some(prompt) => {
                eprintln!("{prompt}");
                rpassword::read_password()?.trim().to_string()
            }
            None => first_line(&mut stdin.lock())?,
        };
        if key.is_empty() {
            return Err(Error::Config(
                "--boat-api-key-stdin read an empty key".into(),
            ));
        }
        return Ok((Some(key), "--boat-api-key-stdin"));
    }
    let key = std::env::var(ENV_KIFUNE_BOAT_API_KEY)
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    Ok((key, ENV_KIFUNE_BOAT_API_KEY))
}

/// The line that `--boat-api-key-stdin` prints to stderr before it reads
/// from a terminal.
const STDIN_PROMPT: &str = "Paste the boat API key and press Enter:";

/// Returns the prompt line for `--boat-api-key-stdin`. A terminal gets
/// one, so the read does not look hung. A pipe gets none, so a script
/// stays quiet.
fn stdin_prompt(is_terminal: bool) -> Option<&'static str> {
    is_terminal.then_some(STDIN_PROMPT)
}

/// Reads the first line of `reader` and trims the whitespace around it.
/// It never waits for the end of the input, so a terminal user ends the
/// key with Enter.
fn first_line(reader: &mut dyn BufRead) -> Result<String> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// The limit for `gh api user`. The call goes to the GitHub API, and a slow
/// link can take more than the 10 s of `GH_TIMEOUT` (#23).
const GH_LOGIN_TIMEOUT: Duration = Duration::from_secs(30);

/// Runs `gh api user --jq .login`, which reads the active account.
struct GhCliLogin;

impl GhLogin for GhCliLogin {
    fn login(&self) -> Option<String> {
        // `gh api user` reads the token from the keyring, so it gets the
        // tree kill. It also goes to the network, so it gets the longer
        // login limit. A timeout counts as no login (#21, #23).
        let mut cmd = Command::new("gh");
        cmd.args(["api", "user", "--jq", ".login"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        let out = run_captured_tree(cmd, GH_LOGIN_TIMEOUT).ok()??;
        let login = out.stdout.trim();
        (out.status.success() && !login.is_empty()).then(|| login.to_string())
    }
}

/// Asks on stderr and reads one line from stdin.
struct TerminalPrompter;

impl TerminalPrompter {
    fn read_line(&self, question: &str) -> Result<String> {
        let mut err = std::io::stderr();
        write!(err, "{question}")?;
        err.flush()?;
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        Ok(answer.trim().to_string())
    }
}

impl Prompter for TerminalPrompter {
    fn yes_no(&mut self, question: &str, default: bool) -> Result<bool> {
        let hint = if default { "[Y/n]" } else { "[y/N]" };
        let answer = self.read_line(&format!("{question} {hint} "))?;
        Ok(match answer.to_ascii_lowercase().as_str() {
            "y" | "yes" => true,
            "n" | "no" => false,
            _ => default,
        })
    }

    fn text(&mut self, question: &str) -> Result<String> {
        self.read_line(question)
    }

    fn secret(&mut self, question: &str) -> Result<String> {
        let mut err = std::io::stderr();
        write!(err, "{question}")?;
        err.flush()?;
        Ok(rpassword::read_password()?.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::GH_TIMEOUT;

    /// Issue #23: the network call gets 30 s, more than the keyring limit.
    #[test]
    fn the_login_call_gets_a_longer_limit_than_other_gh_calls() {
        assert_eq!(GH_LOGIN_TIMEOUT, Duration::from_secs(30));
        assert!(GH_LOGIN_TIMEOUT > GH_TIMEOUT);
    }

    /// Issue #12: a terminal gets the prompt line, a pipe gets none.
    #[test]
    fn only_a_terminal_gets_the_stdin_prompt() {
        assert_eq!(
            stdin_prompt(true),
            Some("Paste the boat API key and press Enter:")
        );
        assert_eq!(stdin_prompt(false), None);
    }

    #[test]
    fn a_terminal_style_single_line_is_the_key() {
        let mut input: &[u8] = b"boat_terminalkey1234";
        assert_eq!(first_line(&mut input).unwrap(), "boat_terminalkey1234");
    }

    #[test]
    fn a_pipe_gives_the_trimmed_first_line() {
        let mut input: &[u8] = b"  boat_pipedkey1234 
next line
";
        assert_eq!(first_line(&mut input).unwrap(), "boat_pipedkey1234");
        let mut input: &[u8] = b"boat_pipedkey1234
";
        assert_eq!(first_line(&mut input).unwrap(), "boat_pipedkey1234");
    }

    #[test]
    fn an_empty_pipe_gives_an_empty_key() {
        let mut input: &[u8] = b"";
        assert_eq!(first_line(&mut input).unwrap(), "");
    }
}
