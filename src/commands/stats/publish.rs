//! `kifune stats --publish`: put the stats card in one secret gist.
//!
//! The gist lives on the account in `github_user`, never on the active
//! `gh` account. On a work machine the active account can be a work
//! account. Every `gh` call passes `--hostname github.com`, and each call
//! after the token read carries that token in `GH_TOKEN`, never in argv.
//! kifune checks the login of the token and the owner of the stored gist
//! before any write. The first publish needs `--yes`. Later publishes
//! update the same gist, so the embed URL stays the same.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::json;

use crate::error::{Error, Result};
use crate::github::{GH_TIMEOUT, timeout_error, validate_owner};
use crate::t3::{hide_window, run_captured_tree, run_captured_tree_input};

/// The file name of the card in the gist. The raw URL ends with it.
pub const FILE_NAME: &str = "kifune-stats.svg";

/// The gist description.
const DESCRIPTION: &str = "kifune stats card";

/// The GitHub host. kifune never publishes to another host.
const HOST: &str = "github.com";

/// The output of one `gh` call.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GhOut {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// The message for a `gh` that does not start.
pub const CANNOT_RUN: &str = "cannot run gh. Install the GitHub CLI";

/// Runs `gh`. `token`, when set, goes to the child in `GH_TOKEN`. `input`,
/// when set, goes to the child on stdin. `Ok(None)` is a timeout, and
/// `Err` means that `gh` did not start.
pub trait GhRunner {
    fn run(
        &self,
        args: &[String],
        token: Option<&str>,
        input: Option<&[u8]>,
    ) -> Result<Option<GhOut>>;
}

/// Runs the real `gh` with a limit of `GH_TIMEOUT` per call.
#[derive(Debug)]
pub struct GhProcess {
    pub exe: PathBuf,
    pub timeout: Duration,
}

impl Default for GhProcess {
    fn default() -> Self {
        GhProcess {
            exe: PathBuf::from("gh"),
            timeout: GH_TIMEOUT,
        }
    }
}

impl GhRunner for GhProcess {
    fn run(
        &self,
        args: &[String],
        token: Option<&str>,
        input: Option<&[u8]>,
    ) -> Result<Option<GhOut>> {
        let mut cmd = Command::new(&self.exe);
        cmd.args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env_remove("GH_HOST")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(t) = token {
            cmd.env("GH_TOKEN", t);
        }
        hide_window(&mut cmd);
        let out = match input {
            Some(bytes) => run_captured_tree_input(cmd, self.timeout, bytes.to_vec()),
            None => run_captured_tree(cmd, self.timeout),
        }
        .map_err(|_| Error::Config(CANNOT_RUN.into()))?;
        Ok(out.map(|o| GhOut {
            ok: o.status.success(),
            stdout: o.stdout,
            stderr: o.stderr,
        }))
    }
}

/// One publish: the card, the account and the stored gist id.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub svg: &'a str,
    pub user: &'a str,
    pub gist_id: Option<&'a str>,
    /// The `--yes` flag. The first publish needs it.
    pub yes: bool,
}

/// What a publish did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub gist_id: String,
    /// True when this publish made the gist.
    pub created: bool,
}

/// The raw URL of the card. It names no revision, so it always serves the
/// newest card.
pub fn raw_url(user: &str, gist_id: &str) -> String {
    format!("https://gist.githubusercontent.com/{user}/{gist_id}/raw/{FILE_NAME}")
}

/// The target lines that kifune prints before a publish.
pub fn target_lines(user: &str, gist_id: Option<&str>) -> String {
    let gist = gist_id.map_or("none yet: kifune makes one secret gist".to_string(), |id| {
        format!("{id} (update)")
    });
    format!("  account         {user} on {HOST}\n  gist            {gist}\n")
}

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// Publishes the card. It refuses before any `gh` call when the gist does
/// not exist yet and `yes` is false.
pub fn publish(gh: &dyn GhRunner, r: &Request) -> Result<Published> {
    validate_owner(r.user)?;
    if let Some(id) = r.gist_id
        && !crate::config::gist::is_valid_id(id)
    {
        return Err(Error::Config(format!(
            "stats_gist_id {id:?} is not a gist id"
        )));
    }
    if r.gist_id.is_none() && !r.yes {
        return Err(Error::Usage(format!(
            "kifune stats --publish makes a new secret gist on {}. Run it again with --yes",
            r.user
        )));
    }
    let token = read_token(gh, r.user)?;
    check_login(gh, &token, r.user)?;
    match r.gist_id {
        Some(id) => {
            check_owner(gh, &token, id, r.user)?;
            let route = format!("gists/{id}");
            write(gh, &token, r, &["-X", "PATCH", &route])?;
            Ok(Published {
                gist_id: id.to_string(),
                created: false,
            })
        }
        None => {
            let id = write(gh, &token, r, &["-X", "POST", "gists"])?;
            if !crate::config::gist::is_valid_id(&id) {
                return Err(Error::Config("gh gave no gist id for the new gist".into()));
            }
            Ok(Published {
                gist_id: id,
                created: true,
            })
        }
    }
}

/// Runs `gh auth token --hostname github.com --user <user>`.
fn read_token(gh: &dyn GhRunner, user: &str) -> Result<String> {
    let a = args(&["auth", "token", "--hostname", HOST, "--user", user]);
    let no_token = || {
        Error::Config(format!(
            "gh has no token for {user} on {HOST}. Fix: gh auth login --hostname {HOST}, and sign in as {user}"
        ))
    };
    let out = match gh.run(&a, None, None) {
        Ok(Some(out)) => out,
        Ok(None) => return Err(timeout_error(user, GH_TIMEOUT.as_secs())),
        // A gh that does not start says so, not that it has no token.
        Err(_) => return Err(Error::Config(CANNOT_RUN.into())),
    };
    let token = out.stdout.trim();
    if !out.ok || token.is_empty() {
        return Err(no_token());
    }
    Ok(token.to_string())
}

/// Runs one `gh api` call with the token. A failure names the call and the
/// HTTP status, never the token and never the raw gh error.
fn api(
    gh: &dyn GhRunner,
    token: &str,
    rest: &[&str],
    input: Option<&[u8]>,
    what: &str,
) -> Result<String> {
    let mut a = args(&["api", "--hostname", HOST]);
    a.extend(args(rest));
    match gh.run(&a, Some(token), input) {
        Ok(Some(out)) if out.ok => Ok(out.stdout.trim().to_string()),
        Ok(Some(out)) => Err(Error::Config(format!(
            "gh could not {what} ({})",
            http_status(&out.stderr)
        ))),
        Ok(None) => Err(Error::Timeout(format!(
            "gh did not {what} within {} s",
            GH_TIMEOUT.as_secs()
        ))),
        Err(_) => Err(Error::Config(CANNOT_RUN.into())),
    }
}

/// The `HTTP <code>` part of a gh error, or `no HTTP status`.
fn http_status(stderr: &str) -> String {
    let code = stderr.split("HTTP ").nth(1).and_then(|rest| {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        (digits.len() == 3).then_some(digits)
    });
    code.map_or("no HTTP status".to_string(), |c| format!("HTTP {c}"))
}

/// Refuses when the token belongs to another account.
fn check_login(gh: &dyn GhRunner, token: &str, user: &str) -> Result<()> {
    let login = api(
        gh,
        token,
        &["user", "--jq", ".login"],
        None,
        "read the account",
    )?;
    if !login.eq_ignore_ascii_case(user) {
        return Err(Error::Config(format!(
            "the gh token for {user} signs in as another account. kifune publishes only to {user}. Fix: gh auth login --hostname {HOST}, and sign in as {user}"
        )));
    }
    Ok(())
}

/// Refuses when the stored gist is gone or belongs to another account.
fn check_owner(gh: &dyn GhRunner, token: &str, id: &str, user: &str) -> Result<()> {
    let route = format!("gists/{id}");
    let what = format!("read gist {id}");
    let owner = api(gh, token, &[&route, "--jq", ".owner.login"], None, &what).map_err(|e| match e {
        Error::Config(m) => Error::Config(format!(
            "{m}. If the gist is gone, remove stats_gist_id from the config, and kifune makes a new one"
        )),
        other => other,
    })?;
    if !owner.eq_ignore_ascii_case(user) {
        return Err(Error::Config(format!(
            "gist {id} does not belong to {user}. Remove stats_gist_id from the config"
        )));
    }
    Ok(())
}

/// Runs the create or update call with the body on stdin, so the body
/// never sits in a temp file and never reaches argv. It returns the gist
/// id that GitHub sends back.
fn write(gh: &dyn GhRunner, token: &str, r: &Request, method: &[&str]) -> Result<String> {
    let create = r.gist_id.is_none();
    let mut body = json!({
        "description": DESCRIPTION,
        "files": { FILE_NAME: { "content": r.svg } },
    });
    if create {
        body["public"] = json!(false);
    }
    let bytes = serde_json::to_vec(&body)?;
    let mut rest: Vec<&str> = method.to_vec();
    rest.extend(["--input", "-", "--jq", ".id"]);
    let what = if create {
        "make the gist"
    } else {
        "update the gist"
    };
    let result = api(gh, token, &rest, Some(&bytes), what);
    result.map_err(|e| match e {
        Error::Config(m) => Error::Config(format!(
            "{}. The token needs the gist scope: gh auth refresh --hostname {HOST} --scopes gist",
            m.trim_end_matches('.')
        )),
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_status_reads_the_code_only() {
        assert_eq!(http_status("gh: Not Found (HTTP 404)"), "HTTP 404");
        assert_eq!(http_status("boom"), "no HTTP status");
    }

    #[test]
    fn raw_url_names_no_revision() {
        assert_eq!(
            raw_url("octo-user", "abc123"),
            "https://gist.githubusercontent.com/octo-user/abc123/raw/kifune-stats.svg"
        );
    }
}
