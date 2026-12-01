//! Reads the token of the pinned GitHub account from the local `gh` CLI.
//!
//! With `gh_signin` true, `up` signs `gh` in on the sandbox with this token, so
//! agents there can push and open PRs as that account. With it false, `up` uses
//! the token only for one private clone, through the exec environment.
//! The token is a secret, so no error, log or `Debug` output in this module
//! holds it.

use std::process::{Command, Stdio};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::t3::{hide_window, run_captured};

/// `gh auth token` only reads local config, so a short limit is enough.
const GH_TIMEOUT: Duration = Duration::from_secs(30);

pub trait GitHubToken: Send + Sync {
    /// Returns the token of the `gh` account named `user`. The caller passes
    /// the configured `github_user`, never a repo owner.
    fn token(&self, user: &str) -> Result<String>;
}

/// Runs `gh auth token --user <user>`. The struct holds no token, so the
/// derived `Debug` cannot print one.
#[derive(Debug, Clone, Default)]
pub struct GhCli;

impl GitHubToken for GhCli {
    fn token(&self, user: &str) -> Result<String> {
        validate_owner(user)?;
        let mut cmd = Command::new("gh");
        cmd.args(["auth", "token", "--user", user])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        // The error drops gh stderr and the io error text. Neither helps the
        // user more than the login hint, and neither must carry the token.
        let no_token = || Error::Config(format!("gh has no token for {user}: run gh auth login"));
        let out = run_captured(cmd, GH_TIMEOUT)
            .map_err(|_| no_token())?
            .ok_or_else(no_token)?;
        let token = out.stdout.trim();
        if !out.status.success() || token.is_empty() {
            return Err(no_token());
        }
        Ok(token.to_string())
    }
}

/// Returns the active local `gh` account for github.com, or `None` when gh
/// cannot tell. `doctor` prints it as information only. kifune never reads
/// a token from the active account.
pub fn active_user() -> Option<String> {
    let mut cmd = Command::new("gh");
    cmd.args(["config", "get", "-h", "github.com", "user"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let out = run_captured(cmd, GH_TIMEOUT).ok()??;
    let user = out.stdout.trim();
    (out.status.success() && !user.is_empty()).then(|| user.to_string())
}

/// Accepts `^[A-Za-z0-9_.-]+$` only. It also refuses a leading `-`, so gh
/// cannot read the owner as a flag.
pub fn validate_owner(owner: &str) -> Result<()> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    if owner.is_empty() || owner.starts_with('-') || !owner.chars().all(allowed) {
        return Err(Error::Usage(format!(
            "{owner:?} is not a valid GitHub owner name"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// An in-memory token source for tests. Its `Debug` hides the values.
    struct FakeGitHub {
        tokens: HashMap<String, String>,
    }

    impl std::fmt::Debug for FakeGitHub {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("FakeGitHub")
                .field("owners", &self.tokens.keys().collect::<Vec<_>>())
                .finish()
        }
    }

    impl GitHubToken for FakeGitHub {
        fn token(&self, owner: &str) -> Result<String> {
            validate_owner(owner)?;
            self.tokens.get(owner).cloned().ok_or_else(|| {
                Error::Config(format!("gh has no token for {owner}: run gh auth login"))
            })
        }
    }

    fn fake() -> FakeGitHub {
        let tokens = HashMap::from([("octo-user".to_string(), "tok-123".to_string())]);
        FakeGitHub { tokens }
    }

    #[test]
    fn accepts_valid_owners() {
        for owner in ["octo-user", "a.b", "a_b", "a-b", "x9"] {
            assert!(validate_owner(owner).is_ok(), "{owner}");
        }
    }

    #[test]
    fn refuses_hostile_owners() {
        for owner in ["", "-x", "a b", "a;b", "$(id)", "a\nb", "a/b", "ü"] {
            assert!(
                matches!(validate_owner(owner), Err(Error::Usage(_))),
                "{owner:?}"
            );
        }
    }

    #[test]
    fn fake_returns_token_and_hides_it_in_debug() {
        let gh = fake();
        assert_eq!(gh.token("octo-user").unwrap(), "tok-123");
        assert!(!format!("{gh:?}").contains("tok-123"));
    }

    #[test]
    fn missing_owner_gives_login_hint() {
        let err = fake().token("someone").unwrap_err().to_string();
        assert!(err.contains("run gh auth login"), "{err}");
    }

    #[test]
    fn gh_cli_refuses_bad_owner_before_spawn() {
        assert!(matches!(GhCli.token("a;rm"), Err(Error::Usage(_))));
    }

    /// Runs the real gh for the account in `KIFUNE_LIVE_GH_USER`. It asserts
    /// on length only, so the token never prints.
    #[test]
    #[ignore]
    fn live_gh_token() {
        let user = std::env::var("KIFUNE_LIVE_GH_USER").expect("set KIFUNE_LIVE_GH_USER");
        let token = GhCli.token(&user).expect("gh token");
        assert!(token.len() > 10);
    }
}
