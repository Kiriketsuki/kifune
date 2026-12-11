//! `kifune doctor`: check the local setup and print one line per check.
//!
//! Each check runs on its own, so one FAIL does not hide the others. A check
//! that needs an earlier input, such as the boat check that needs the key,
//! fails with the reason when that input is missing. Every FAIL line ends
//! with ` fix: <command>`. The `Outcome` type holds the fix in the FAIL
//! variant, so a FAIL without a fix cannot exist. No line prints a key or a
//! token. WARN and INFO lines never change the exit code. One INFO line
//! names the active local `gh` account, because kifune reads the token of
//! `github_user`.
//!
//! The gh token rule follows `gh_signin`:
//! - With no valid config, doctor runs no gh check. The config line fails.
//! - With `gh_signin` true, `up` needs the token for every repo, so a
//!   missing token is a FAIL line.
//! - With `gh_signin` false, `up` needs the token only for a private repo.
//!   When `allowed_owners` is not empty, doctor reads the token and prints
//!   the result as an INFO line, never a FAIL. A public repo needs no gh
//!   login at all.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::boat::{BoatApi, HttpBoat};
use crate::commands::reap::KIFUNE_LABEL;
use crate::config::{self, CONFIG_FILE, Config};
use crate::error::{Error, Result, redact};
use crate::github::{GhCli, GitHubToken};
use crate::secrets;
use crate::state::Store;
use crate::stats::email;
use crate::t3::{ProcessT3, T3Cli, version};

pub mod expiry;
pub mod explicit;
pub mod plan;

pub use expiry::KeyExpiry;

/// The config detail before `kifune init`.
const NOT_SET_UP: &str = "kifune is not set up";

/// The fix for a missing setup, a missing key and a refused key.
pub const FIX_INIT: &str = "kifune init";
/// The fix when boat does not answer.
pub const FIX_BOAT_DOWN: &str = "check https://status.boat.dev, then kifune doctor";
/// The fix when the t3 CLI is missing or broken.
pub const FIX_T3_INSTALL: &str = "install T3 Code and open it once, then kifune doctor";
/// The fix when linked environments are off.
pub const FIX_LINKED: &str = "open T3 Code > Settings > Labs > Linked environments";
/// The fix for a key that expires soon or has expired.
pub const FIX_NEW_KEY: &str = "kifune init --force-new-key";

/// Doctor warns when the key expires within this many days.
pub const EXPIRY_WARN_DAYS: u64 = 14;

const DAY: u64 = 86_400;

/// The result of one check. A FAIL and a WARN always carry a fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Pass(String),
    Warn {
        detail: String,
        fix: String,
    },
    Fail {
        detail: String,
        fix: String,
    },
    /// Information only. It never changes the exit code.
    Info(String),
}

/// One named check result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub outcome: Outcome,
}

impl Check {
    pub fn status(&self) -> &'static str {
        match self.outcome {
            Outcome::Pass(_) => "PASS",
            Outcome::Warn { .. } => "WARN",
            Outcome::Fail { .. } => "FAIL",
            Outcome::Info(_) => "INFO",
        }
    }

    pub fn detail(&self) -> &str {
        match &self.outcome {
            Outcome::Pass(d) | Outcome::Info(d) => d,
            Outcome::Warn { detail, .. } | Outcome::Fail { detail, .. } => detail,
        }
    }

    pub fn fix(&self) -> Option<&str> {
        match &self.outcome {
            Outcome::Warn { fix, .. } | Outcome::Fail { fix, .. } => Some(fix),
            _ => None,
        }
    }
}

/// A failed check: what is wrong and the command that fixes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub detail: String,
    pub fix: String,
}

fn fail(detail: impl ToString, fix: impl ToString) -> Failure {
    Failure {
        detail: detail.to_string(),
        fix: fix.to_string(),
    }
}

type CheckResult = std::result::Result<String, Failure>;

/// Looks up the expiry of a boat key. `None` skips the expiry check.
pub type ExpiryLookup<'a> = &'a dyn Fn(&str) -> Option<KeyExpiry>;

/// The inputs of the checks. `run` builds the live ones, and tests pass fakes.
pub struct Inputs<'a> {
    pub config: Result<Config>,
    /// The config dir that the config line names.
    pub config_dir: Result<PathBuf>,
    pub api_key: Result<String>,
    pub boat: &'a dyn Fn(&Config, &str) -> Box<dyn BoatApi>,
    pub t3: Result<Box<dyn T3Cli>>,
    pub gh: &'a dyn GitHubToken,
    /// The active local `gh` account, or `None` when gh cannot tell.
    pub gh_active: Option<String>,
    pub store: Result<Store>,
    /// The INFO detail of the secret store: `os`, or `file <dir>`. `None`
    /// when the dirs cannot be resolved.
    pub secret_store: Option<String>,
    pub key_expiry: ExpiryLookup<'a>,
    /// The current time in Unix seconds.
    pub now: u64,
    /// The legacy items that `kifune init` cleans up. See
    /// `config::legacy_notes`.
    pub legacy: Result<Vec<String>>,
}

/// Returns the process exit code: 0 when no check fails.
pub fn run(as_json: bool) -> Result<i32> {
    let make_boat = |cfg: &Config, key: &str| -> Box<dyn BoatApi> {
        Box::new(HttpBoat::new(cfg.api_base.clone(), key.to_string()))
    };
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
    // The latch stops doctor after the first gh timeout, so a locked
    // keyring costs one wait, not one wait per gh line (#21).
    let gh = GhCli::default().latched();
    let inputs = Inputs {
        config: config::load_no_write(),
        config_dir: config::config_dir(),
        api_key: config::api_key(),
        boat: &make_boat,
        t3: ProcessT3::discover().map(|t| Box::new(t) as Box<dyn T3Cli>),
        gh: &gh,
        gh_active: gh.active_user(),
        store: config::data_dir().map(|d| Store::open(&d)),
        secret_store: config::dirs()
            .ok()
            .map(|d| secrets::store_info(config::secret_store(&d).kind(), &d.config)),
        key_expiry: &expiry::live,
        now,
        legacy: config::legacy_notes(),
    };
    let all = all_checks(&inputs);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&to_json(&all))?);
    } else {
        print!("{}", render(&all));
    }
    Ok(exit_code(&all))
}

/// Every check and then every INFO line, in print order.
pub fn all_checks(inp: &Inputs) -> Vec<Check> {
    let mut all = checks(inp);
    all.extend(info(inp));
    all
}

/// Runs every check in a fixed order. The gh token check is present only
/// with `gh_signin` true. See the module doc for the rule.
pub fn checks(inp: &Inputs) -> Vec<Check> {
    let mut out = vec![check("config", config_check(inp))];
    out.extend(legacy_check(inp));
    out.push(check("api key", key_check(inp)));
    out.extend(expiry_check(inp));
    out.push(check("boat", boat_check(inp)));
    out.extend(plan::check(inp));
    out.extend([
        check("t3 cli", t3_check(inp)),
        check("t3 version", version_check(inp)),
        check("linked environments", linked_check(inp)),
    ]);
    out.extend(gh_check(inp));
    out.push(check("state", state_check(inp)));
    out
}

fn check(name: &str, result: CheckResult) -> Check {
    let outcome = match result {
        Ok(detail) => Outcome::Pass(detail),
        Err(f) => Outcome::Fail {
            detail: redact(&f.detail),
            fix: f.fix,
        },
    };
    Check {
        name: name.to_string(),
        outcome,
    }
}

fn config_file(inp: &Inputs) -> String {
    match &inp.config_dir {
        Ok(dir) => dir.join(CONFIG_FILE).display().to_string(),
        Err(_) => CONFIG_FILE.to_string(),
    }
}

/// Passes with the config dir. Before `kifune init` the detail is exactly
/// `kifune is not set up`.
fn config_check(inp: &Inputs) -> CheckResult {
    match &inp.config {
        Ok(_) => Ok(match &inp.config_dir {
            Ok(dir) => format!("loaded from {}", dir.display()),
            Err(_) => "loaded".to_string(),
        }),
        Err(e) if config::is_not_set_up(e) => Err(fail(NOT_SET_UP, FIX_INIT)),
        Err(e) => Err(fail(
            e,
            format!("edit {}, then kifune doctor", config_file(inp)),
        )),
    }
}

fn key_check(inp: &Inputs) -> CheckResult {
    match &inp.api_key {
        Ok(_) => Ok("present".to_string()),
        Err(e) => Err(fail(e, FIX_INIT)),
    }
}

/// Passes, warns or fails on the key expiry. It is absent when the key or
/// its expiry is unknown.
fn expiry_check(inp: &Inputs) -> Option<Check> {
    let key = inp.api_key.as_ref().ok()?;
    let expires = match (inp.key_expiry)(key)? {
        KeyExpiry::Never => {
            return Some(check("api key expiry", Ok("never expires".to_string())));
        }
        KeyExpiry::At(t) => t,
    };
    let date = expiry::format_date(expires);
    if expires <= inp.now {
        let detail = format!("the key expired on {date}");
        return Some(check("api key expiry", Err(fail(detail, FIX_NEW_KEY))));
    }
    let days = (expires - inp.now).div_ceil(DAY);
    let detail = format!("expires on {date}, in {days} days");
    let outcome = if expires - inp.now <= EXPIRY_WARN_DAYS * DAY {
        Outcome::Warn {
            detail,
            fix: FIX_NEW_KEY.to_string(),
        }
    } else {
        Outcome::Pass(detail)
    };
    Some(Check {
        name: "api key expiry".to_string(),
        outcome,
    })
}

/// Warns on each legacy item that `kifune init` cleans up. It is absent
/// when there is none. Doctor reports the items and changes no file.
fn legacy_check(inp: &Inputs) -> Option<Check> {
    let detail = match &inp.legacy {
        Ok(notes) if notes.is_empty() => return None,
        Ok(notes) => notes.join(". "),
        Err(e) => format!("cannot check the legacy config: {}", redact(&e.to_string())),
    };
    Some(Check {
        name: "legacy config".to_string(),
        outcome: Outcome::Warn {
            detail,
            fix: FIX_INIT.to_string(),
        },
    })
}

/// True for the boat answer to a bad key.
fn is_refused(e: &Error) -> bool {
    matches!(e, Error::Boat { status, .. } if *status == 401 || *status == 403)
}

fn boat_check(inp: &Inputs) -> CheckResult {
    let cfg = inp
        .config
        .as_ref()
        .map_err(|_| fail("needs a valid config", FIX_INIT))?;
    let key = inp
        .api_key
        .as_ref()
        .map_err(|_| fail("needs the API key", FIX_INIT))?;
    match (inp.boat)(cfg, key).list_labelled(KIFUNE_LABEL) {
        Ok(list) => Ok(format!("reachable, {} kifune sandboxes", list.len())),
        Err(e) if is_refused(&e) => Err(fail(e, FIX_INIT)),
        Err(e) => Err(fail(e, FIX_BOAT_DOWN)),
    }
}

fn t3_check(inp: &Inputs) -> CheckResult {
    match &inp.t3 {
        Ok(_) => Ok("found".to_string()),
        Err(e) => Err(fail(e, FIX_T3_INSTALL)),
    }
}

fn with_t3<T>(
    inp: &Inputs,
    f: impl Fn(&dyn T3Cli) -> Result<T>,
) -> std::result::Result<T, Failure> {
    let t3 = inp
        .t3
        .as_ref()
        .map_err(|_| fail("needs the t3 CLI", FIX_T3_INSTALL))?;
    f(t3.as_ref()).map_err(|e| fail(e, FIX_T3_INSTALL))
}

/// The fix for a T3 version outside the supported range.
pub fn fix_t3_version() -> String {
    format!("update T3 Code to a version in {}", version::SUPPORTED)
}

/// Fails outside the supported T3 range. The FAIL detail is the bare
/// policy message, without the `t3 error:` prefix.
fn version_check(inp: &Inputs) -> CheckResult {
    let found = with_t3(inp, |t| t.version())?;
    match version::check(&found) {
        Ok(()) => Ok(found),
        Err(Error::T3(msg)) => Err(fail(msg, fix_t3_version())),
        Err(other) => Err(fail(other, fix_t3_version())),
    }
}

fn linked_check(inp: &Inputs) -> CheckResult {
    let t3 = inp
        .t3
        .as_ref()
        .map_err(|_| fail("needs the t3 CLI", FIX_T3_INSTALL))?;
    let enabled = t3
        .linked_environments_enabled()
        .map_err(|e| fail(e, "check the T3 version and run t3 environment list --json"))?;
    if enabled {
        Ok("on".to_string())
    } else {
        Err(fail("off", FIX_LINKED))
    }
}

/// Checks the token of `github_user`, the one account kifune uses. It
/// runs only with `gh_signin` true.
fn gh_check(inp: &Inputs) -> Option<Check> {
    let cfg = inp.config.as_ref().ok().filter(|c| c.gh_signin)?;
    let user = &cfg.github_user;
    if user.is_empty() {
        let f = fail(
            "gh_signin is true and github_user is empty",
            "kifune init --github-user <login>",
        );
        return Some(check("gh token", Err(f)));
    }
    let name = format!("gh token {user}");
    let result = match inp.gh.token(user) {
        Ok(_) => Ok("present".to_string()),
        Err(e @ Error::Timeout(_)) => return Some(gh_timeout_warn(&name, &e)),
        Err(e) => Err(fail(e, format!("gh auth login, and sign in as {user}"))),
    };
    Some(check(&name, result))
}

/// The fix line for a gh call that did not answer in time.
pub const FIX_GH_TIMEOUT: &str = "unlock the keyring, or gh auth login --insecure-storage";

/// A WARN line for a gh timeout. A locked keyring is a state of the
/// machine, not of the kifune setup, so it never fails doctor.
fn gh_timeout_warn(name: &str, e: &Error) -> Check {
    Check {
        name: name.to_string(),
        outcome: Outcome::Warn {
            detail: redact(&e.to_string()),
            fix: FIX_GH_TIMEOUT.to_string(),
        },
    }
}

/// The INFO lines. They never count as a FAIL.
pub fn info(inp: &Inputs) -> Vec<Check> {
    let active = inp.gh_active.as_deref().unwrap_or("unknown");
    let mut out = vec![info_line(
        "gh active account",
        format!("{active} (information only)"),
    )];
    out.extend(plan::account_info(inp));
    out.extend(gh_info(inp));
    out.extend(explicit::lines(inp));
    if let Some(detail) = &inp.secret_store {
        out.push(info_line("secret store", detail.clone()));
    }
    out
}

fn info_line(name: &str, detail: String) -> Check {
    Check {
        name: name.to_string(),
        outcome: Outcome::Info(detail),
    }
}

/// With `gh_signin` false and at least one allowed owner, reports whether a
/// private-repo clone can get a token. It never fails doctor.
fn gh_info(inp: &Inputs) -> Option<Check> {
    let cfg = inp.config.as_ref().ok()?;
    if cfg.gh_signin || cfg.allowed_owners.is_empty() {
        return None;
    }
    let user = &cfg.github_user;
    if user.is_empty() {
        return Some(info_line(
            "gh token",
            "github_user is empty. Public repos need no token. A private repo needs github_user and a gh login".to_string(),
        ));
    }
    let name = format!("gh token {user}");
    let detail = match inp.gh.token(user) {
        Ok(_) => "present, used only to clone private repos".to_string(),
        Err(e @ Error::Timeout(_)) => return Some(gh_timeout_warn(&name, &e)),
        Err(_) => {
            "missing. Public repos need no token. A private repo needs: gh auth login".to_string()
        }
    };
    Some(info_line(&name, detail))
}

fn state_check(inp: &Inputs) -> CheckResult {
    let store = inp
        .store
        .as_ref()
        .map_err(|e| fail(e, "set KIFUNE_HOME to a writable dir, then kifune doctor"))?;
    let aside = || format!("move {} aside, then kifune doctor", store.path().display());
    let n = store.load().map_err(|e| fail(e, aside()))?.sandboxes.len();
    Ok(format!("readable, {n} tracked"))
}

/// Renders one `STATUS name: detail` line per check. A FAIL or WARN line
/// ends with ` fix: <command>`.
pub fn render(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| match c.fix() {
            Some(fix) => format!("{} {}: {} fix: {fix}\n", c.status(), c.name, c.detail()),
            None => format!("{} {}: {}\n", c.status(), c.name, c.detail()),
        })
        .collect()
}

/// The `doctor --json` document: `{"checks":[{name,status,detail,fix}],"ok"}`.
/// Each detail and fix passes through `stats::email::mask`, because a boat
/// account that signs in with email names that email. The text output
/// keeps the full value.
pub fn to_json(checks: &[Check]) -> Value {
    let items: Vec<Value> = checks
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "status": c.status(),
                "detail": email::mask(c.detail()),
                "fix": c.fix().map(email::mask),
            })
        })
        .collect();
    json!({ "checks": items, "ok": exit_code(checks) == 0 })
}

/// 1 when any check fails, else 0.
pub fn exit_code(checks: &[Check]) -> i32 {
    i32::from(
        checks
            .iter()
            .any(|c| matches!(c.outcome, Outcome::Fail { .. })),
    )
}
