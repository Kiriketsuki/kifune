//! Reads the token of the pinned GitHub account from the local `gh` CLI.
//!
//! With `gh_signin` true, `up` signs `gh` in on the sandbox with this token, so
//! agents there can push and open PRs as that account. With it false, `up` uses
//! the token only for one private clone, through the exec environment.
//! The token is a secret, so no error, log or `Debug` output in this module
//! holds it.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::t3::{RunOutput, hide_window, run_captured_tree};

/// The limit for one `gh` call. `gh auth token` waits on the OS keyring, and
/// a locked keyring with no prompt makes it wait forever (#21).
pub const GH_TIMEOUT: Duration = Duration::from_secs(10);

/// The second half of each timeout message. It names the common cause and
/// both fixes.
pub const KEYRING_HINT: &str = "A locked keyring is a common cause. Unlock it, or store the token with gh auth login --insecure-storage.";

pub trait GitHubToken: Send + Sync {
    /// Returns the token of the `gh` account named `user`. The caller passes
    /// the configured `github_user`, never a repo owner.
    fn token(&self, user: &str) -> Result<String>;
}

/// Runs the local `gh` CLI. The struct holds no token, so the derived
/// `Debug` cannot print one.
///
/// Each call has a limit of `GH_TIMEOUT`. A timeout kills the `gh` process
/// tree and gives `Error::Timeout`. A latched `GhCli` also runs no more
/// `gh` after its first timeout, so `doctor` waits once, not once per line.
#[derive(Debug)]
pub struct GhCli {
    exe: PathBuf,
    timeout: Duration,
    latch: bool,
    hung: AtomicBool,
}

impl Default for GhCli {
    fn default() -> Self {
        GhCli::at(PathBuf::from("gh"), GH_TIMEOUT)
    }
}

impl GhCli {
    /// A `GhCli` that runs `exe` with the limit `timeout`. Tests use it to
    /// run a fake `gh` with a short limit.
    pub fn at(exe: PathBuf, timeout: Duration) -> Self {
        GhCli {
            exe,
            timeout,
            latch: false,
            hung: AtomicBool::new(false),
        }
    }

    /// Returns this `GhCli` with the latch on. See the type doc.
    pub fn latched(self) -> Self {
        GhCli {
            latch: true,
            ..self
        }
    }

    fn secs(&self) -> u64 {
        self.timeout.as_secs().max(1)
    }

    /// Runs `gh` with `args`. `Ok(None)` is a timeout, and `Err` is a spawn
    /// failure or a skip after an earlier timeout. `for_what` names the
    /// call in the timeout message.
    fn run(&self, args: &[&str], for_what: &str) -> Result<Option<RunOutput>> {
        if self.hung.load(Ordering::SeqCst) {
            return Err(Error::Timeout(format!(
                "kifune did not run gh for {for_what}, because an earlier gh call did not return within {} s. {KEYRING_HINT}",
                self.secs()
            )));
        }
        let mut cmd = Command::new(&self.exe);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        let out = run_captured_tree(cmd, self.timeout)?;
        if out.is_none() && self.latch {
            self.hung.store(true, Ordering::SeqCst);
        }
        Ok(out)
    }

    /// Returns the active local `gh` account for github.com, or `None` when
    /// gh cannot tell. `doctor` prints it as information only. kifune never
    /// reads a token from the active account.
    pub fn active_user(&self) -> Option<String> {
        let args = ["config", "get", "-h", "github.com", "user"];
        let out = self.run(&args, "the active account").ok()??;
        let user = out.stdout.trim();
        (out.status.success() && !user.is_empty()).then(|| user.to_string())
    }
}

impl GitHubToken for GhCli {
    /// Runs `gh auth token --user <user>`.
    fn token(&self, user: &str) -> Result<String> {
        validate_owner(user)?;
        // The error drops gh stderr and the io error text. Neither helps the
        // user more than the login hint, and neither must carry the token.
        let no_token = || Error::Config(format!("gh has no token for {user}: run gh auth login"));
        let args = ["auth", "token", "--user", user];
        let out = match self.run(&args, user) {
            Ok(Some(out)) => out,
            Ok(None) => return Err(timeout_error(user, self.secs())),
            Err(e @ Error::Timeout(_)) => return Err(e),
            Err(_) => return Err(no_token()),
        };
        let token = out.stdout.trim();
        if !out.status.success() || token.is_empty() {
            return Err(no_token());
        }
        Ok(token.to_string())
    }
}

/// The error for a `gh auth token` call that outlived its limit.
pub fn timeout_error(user: &str, secs: u64) -> Error {
    Error::Timeout(format!(
        "gh did not return a token for {user} within {secs} s. {KEYRING_HINT}"
    ))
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
        assert!(matches!(
            GhCli::default().token("a;rm"),
            Err(Error::Usage(_))
        ));
    }

    #[test]
    fn timeout_message_matches_the_issue() {
        let got = timeout_error("octo-user", GH_TIMEOUT.as_secs()).to_string();
        let want = "gh did not return a token for octo-user within 10 s. A locked keyring is a common cause. Unlock it, or store the token with gh auth login --insecure-storage.";
        assert_eq!(got, want);
    }

    /// Runs the real gh for the account in `KIFUNE_LIVE_GH_USER`. It asserts
    /// on length only, so the token never prints.
    #[test]
    #[ignore]
    fn live_gh_token() {
        let user = std::env::var("KIFUNE_LIVE_GH_USER").expect("set KIFUNE_LIVE_GH_USER");
        let token = GhCli::default().token(&user).expect("gh token");
        assert!(token.len() > 10);
    }
}
