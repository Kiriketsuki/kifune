//! The live dependencies of `init`: the real store, boat CLI, `gh`, T3,
//! MCP clients and terminal.

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::time::Duration;

use super::{Deps, GhLogin, Options, Prompter, T3Found, run_with};
use crate::boat::{BoatApi, HttpBoat};
use crate::boatcli::{self, BoatCli, ProcessBoatCli};
use crate::clients::{self, McpClient, run_tool};
use crate::commands::reap::KIFUNE_LABEL;
use crate::config;
use crate::error::{Error, Result};
use crate::install;
use crate::secrets::ENV_KIFUNE_BOAT_API_KEY;
use crate::t3::ProcessT3;

/// `gh api user` makes one API call.
const GH_TIMEOUT: Duration = Duration::from_secs(30);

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
    let (env_key, env_key_source) = given_key(opts)?;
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
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        let key = text.trim().to_string();
        if key.is_empty() {
            return Err(Error::Usage(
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

/// Runs `gh api user --jq .login`, which reads the active account.
struct GhCliLogin;

impl GhLogin for GhCliLogin {
    fn login(&self) -> Option<String> {
        let args = ["api", "user", "--jq", ".login"];
        let out = run_tool(Path::new("gh"), &args, GH_TIMEOUT, "gh api user").ok()?;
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
}
