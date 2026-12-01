//! `kifune doctor`: check the local setup and print one PASS or FAIL line per check.
//!
//! Each check runs on its own, so one FAIL does not hide the others. A check
//! that needs an earlier input, such as the boat check that needs the key,
//! fails with the reason when that input is missing. No line prints a key
//! or a token. INFO lines never change the exit code. One names the active
//! local `gh` account, because kifune reads the token of `github_user`.
//!
//! The gh token rule follows `gh_signin`:
//! - With no valid config, doctor runs no gh check. The config line fails.
//! - With `gh_signin` true, `up` needs the token for every repo, so a
//!   missing token is a FAIL line.
//! - With `gh_signin` false, `up` needs the token only for a private repo.
//!   When `allowed_owners` is not empty, doctor reads the token and prints
//!   the result as an INFO line, never a FAIL. A public repo needs no gh
//!   login at all.

use crate::boat::{BoatApi, HttpBoat};
use crate::commands::reap::KIFUNE_LABEL;
use crate::config::{self, Config};
use crate::error::{Error, Result, redact};
use crate::github::{self, GhCli, GitHubToken};
use crate::state::Store;
use crate::t3::{ProcessT3, T3Cli, version};

/// The config line before `kifune init`. T8 adds the `fix:` line.
const NOT_SET_UP: &str = "kifune is not set up";

/// One check result. `Ok` holds the PASS detail and `Err` the FAIL detail.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub name: String,
    pub outcome: std::result::Result<String, String>,
}

/// The inputs of the checks. `run` builds the live ones, and tests pass fakes.
pub struct Inputs<'a> {
    pub config: Result<Config>,
    /// The config dir that the config line names.
    pub config_dir: Result<std::path::PathBuf>,
    pub api_key: Result<String>,
    pub boat: &'a dyn Fn(&Config, &str) -> Box<dyn BoatApi>,
    pub t3: Result<Box<dyn T3Cli>>,
    pub gh: &'a dyn GitHubToken,
    /// The active local `gh` account, or `None` when gh cannot tell.
    pub gh_active: Option<String>,
    pub store: Result<Store>,
}

/// Returns the process exit code: 0 only when every check passes.
pub fn run() -> Result<i32> {
    let make_boat = |cfg: &Config, key: &str| -> Box<dyn BoatApi> {
        Box::new(HttpBoat::new(cfg.api_base.clone(), key.to_string()))
    };
    let inputs = Inputs {
        config: config::load(),
        config_dir: config::config_dir(),
        api_key: config::api_key(),
        boat: &make_boat,
        t3: ProcessT3::discover().map(|t| Box::new(t) as Box<dyn T3Cli>),
        gh: &GhCli,
        gh_active: github::active_user(),
        store: config::data_dir().map(|d| Store::open(&d)),
    };
    let checks = checks(&inputs);
    print!("{}{}", render(&checks), info(&inputs));
    Ok(exit_code(&checks))
}

/// Runs every check in a fixed order. The gh token check is present only
/// with `gh_signin` true. See the module doc for the rule.
pub fn checks(inp: &Inputs) -> Vec<Check> {
    let mut out = vec![
        check("config", config_check(inp)),
        check(
            "api key",
            inp.api_key.as_ref().map(|_| "present".to_string()),
        ),
        check("boat", boat_check(inp)),
        check("t3 cli", inp.t3.as_ref().map(|_| "found".to_string())),
        check("t3 version", version_check(inp)),
        check("linked environments", linked_check(inp)),
    ];
    out.extend(gh_check(inp));
    out.push(check("state", state_check(inp)));
    out
}

/// Passes with the config dir. Before `kifune init` the detail is exactly
/// `kifune is not set up`.
fn config_check(inp: &Inputs) -> std::result::Result<String, String> {
    match &inp.config {
        Ok(_) => Ok(match &inp.config_dir {
            Ok(dir) => format!("loaded from {}", dir.display()),
            Err(_) => "loaded".to_string(),
        }),
        Err(e) if config::is_not_set_up(e) => Err(NOT_SET_UP.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

fn check(name: &str, outcome: std::result::Result<String, impl ToString>) -> Check {
    Check {
        name: name.to_string(),
        outcome: outcome.map_err(|e| redact(&e.to_string())),
    }
}

fn boat_check(inp: &Inputs) -> std::result::Result<String, String> {
    let cfg = inp.config.as_ref().map_err(|_| "needs a valid config")?;
    let key = inp.api_key.as_ref().map_err(|_| "needs the API key")?;
    let n = (inp.boat)(cfg, key)
        .list_labelled(KIFUNE_LABEL)
        .map_err(|e| e.to_string())?
        .len();
    Ok(format!("reachable, {n} kifune sandboxes"))
}

fn with_t3(
    inp: &Inputs,
    f: impl Fn(&dyn T3Cli) -> Result<String>,
) -> std::result::Result<String, String> {
    let t3 = inp.t3.as_ref().map_err(|_| "needs the t3 CLI")?;
    f(t3.as_ref()).map_err(|e| e.to_string())
}

/// Fails outside the supported T3 range. The FAIL detail is the bare
/// policy message, without the `t3 error:` prefix.
fn version_check(inp: &Inputs) -> std::result::Result<String, String> {
    let found = with_t3(inp, |t| t.version())?;
    match version::check(&found) {
        Ok(()) => Ok(found),
        Err(Error::T3(msg)) => Err(msg),
        Err(other) => Err(other.to_string()),
    }
}

fn linked_check(inp: &Inputs) -> std::result::Result<String, String> {
    match with_t3(inp, |t| {
        t.linked_environments_enabled().map(|on| on.to_string())
    })?
    .as_str()
    {
        "true" => Ok("on".to_string()),
        _ => Err("off: turn on linked environments in T3 Code settings".to_string()),
    }
}

/// Checks the token of `github_user`, the one account kifune uses. It
/// runs only with `gh_signin` true.
fn gh_check(inp: &Inputs) -> Option<Check> {
    let cfg = inp.config.as_ref().ok().filter(|c| c.gh_signin)?;
    let user = &cfg.github_user;
    if user.is_empty() {
        let detail = "gh_signin is true and github_user is empty";
        return Some(check("gh token", Err::<String, _>(detail)));
    }
    let outcome = inp.gh.token(user).map(|_| "present".to_string());
    Some(check(&format!("gh token {user}"), outcome))
}

/// Renders the INFO lines. They never count as a FAIL.
pub fn info(inp: &Inputs) -> String {
    let active = inp.gh_active.as_deref().unwrap_or("unknown");
    let mut out = format!(
        "INFO gh active account: {active} (information only)
"
    );
    if let Some(line) = gh_info(inp) {
        out.push_str(&line);
    }
    out
}

/// With `gh_signin` false and at least one allowed owner, reports whether a
/// private-repo clone can get a token. It never fails doctor.
fn gh_info(inp: &Inputs) -> Option<String> {
    let cfg = inp.config.as_ref().ok()?;
    if cfg.gh_signin || cfg.allowed_owners.is_empty() {
        return None;
    }
    let user = &cfg.github_user;
    if user.is_empty() {
        return Some(
            "INFO gh token: github_user is empty. Public repos need no token. A private repo needs github_user and a gh login
"
                .to_string(),
        );
    }
    let line = match inp.gh.token(user) {
        Ok(_) => format!("INFO gh token {user}: present, used only to clone private repos
"),
        Err(_) => format!(
            "INFO gh token {user}: missing. Public repos need no token. A private repo needs: gh auth login
"
        ),
    };
    Some(line)
}

fn state_check(inp: &Inputs) -> std::result::Result<String, String> {
    let store = inp.store.as_ref().map_err(|e| e.to_string())?;
    let n = store.load().map_err(|e| e.to_string())?.sandboxes.len();
    Ok(format!("readable, {n} tracked"))
}

/// Renders one `PASS name: detail` or `FAIL name: detail` line per check.
pub fn render(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| match &c.outcome {
            Ok(d) => format!("PASS {}: {d}\n", c.name),
            Err(d) => format!("FAIL {}: {d}\n", c.name),
        })
        .collect()
}

pub fn exit_code(checks: &[Check]) -> i32 {
    i32::from(checks.iter().any(|c| c.outcome.is_err()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boat::{CreateSandbox, ExecRequest, ExecResult, HostedPort, Sandbox};
    use crate::t3::LinkedEnv;

    /// A boat fake that answers only the list call.
    struct ListOnly(std::result::Result<usize, String>);

    fn unused<T>() -> Result<T> {
        Err(Error::Http("not used by doctor".into()))
    }

    impl BoatApi for ListOnly {
        fn create(&self, _: &CreateSandbox) -> Result<Sandbox> {
            unused()
        }
        fn get(&self, _: &str) -> Result<Sandbox> {
            unused()
        }
        fn list_labelled(&self, _: &str) -> Result<Vec<Sandbox>> {
            match &self.0 {
                Ok(n) => Ok(vec![Sandbox::default(); *n]),
                Err(m) => Err(Error::Http(m.clone())),
            }
        }
        fn delete(&self, _: &str) -> Result<()> {
            unused()
        }
        fn exec(&self, _: &str, _: &ExecRequest) -> Result<ExecResult> {
            unused()
        }
        fn write_file(&self, _: &str, _: &str, _: &str) -> Result<()> {
            unused()
        }
        fn host(&self, _: &str, _: u16, _: bool, _: bool) -> Result<HostedPort> {
            unused()
        }
    }

    /// Reports linked environments on or off, and a fixed version.
    struct T3(bool, &'static str);

    impl T3Cli for T3 {
        fn version(&self) -> Result<String> {
            Ok(self.1.into())
        }
        fn linked_environments_enabled(&self) -> Result<bool> {
            Ok(self.0)
        }
        fn link(&self, _: &str, _: &str, _: &str) -> Result<LinkedEnv> {
            Err(Error::T3("not used".into()))
        }
        fn list(&self) -> Result<Vec<LinkedEnv>> {
            Ok(Vec::new())
        }
        fn unlink(&self, _: &str) -> Result<()> {
            Ok(())
        }
    }

    /// Hands out a token only for `octo-user`.
    struct Gh;

    impl GitHubToken for Gh {
        fn token(&self, owner: &str) -> Result<String> {
            match owner {
                "octo-user" => Ok(concat!("gh", "o_secretvalue").into()),
                _ => Err(Error::Config(format!("gh has no token for {owner}"))),
            }
        }
    }

    fn temp_store() -> Store {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("kifune-doctor-{nanos}"));
        Store::open(&dir)
    }

    fn run_cfg(
        boat_list: std::result::Result<usize, String>,
        linked: bool,
        cfg: Config,
        gh_active: Option<&str>,
    ) -> String {
        let make = move |_: &Config, _: &str| -> Box<dyn BoatApi> {
            Box::new(ListOnly(boat_list.clone()))
        };
        let inputs = Inputs {
            config: Ok(cfg),
            config_dir: Ok(std::path::PathBuf::from("/cfg/kifune")),
            api_key: Ok(concat!("boat", "_doctorsecret1234").into()),
            boat: &make,
            t3: Ok(Box::new(T3(linked, "0.1.13"))),
            gh: &Gh,
            gh_active: gh_active.map(str::to_string),
            store: Ok(temp_store()),
        };
        let checks = checks(&inputs);
        format!(
            "{}{}exit={}",
            render(&checks),
            info(&inputs),
            exit_code(&checks)
        )
    }

    /// The owner list holds an owner with no login, to prove the gh check
    /// reads only `github_user`.
    fn run_with(boat_list: std::result::Result<usize, String>, linked: bool) -> String {
        let cfg = Config {
            allowed_owners: vec!["octo-user".into(), "other".into()],
            github_user: "octo-user".into(),
            gh_signin: true,
            ..Config::default()
        };
        run_cfg(boat_list, linked, cfg, Some("other-user"))
    }

    #[test]
    fn healthy_setup_passes_and_checks_only_github_user() {
        let out = run_with(Ok(2), true);
        assert!(
            out.contains("PASS config: loaded from /cfg/kifune"),
            "{out}"
        );
        assert!(
            out.contains("PASS boat: reachable, 2 kifune sandboxes"),
            "{out}"
        );
        assert!(out.contains("PASS t3 version: 0.1.13"), "{out}");
        assert!(out.contains("PASS linked environments: on"), "{out}");
        assert!(out.contains("PASS gh token octo-user: present"), "{out}");
        assert!(!out.contains("gh token other"), "{out}");
        assert!(out.contains("PASS state: readable, 0 tracked"), "{out}");
        assert!(
            out.contains("INFO gh active account: other-user (information only)"),
            "{out}"
        );
        assert!(out.ends_with("exit=0"), "{out}");
    }

    #[test]
    fn missing_github_user_token_fails_and_names_the_user() {
        let cfg = Config {
            github_user: "nobody".into(),
            gh_signin: true,
            ..Config::default()
        };
        let out = run_cfg(Ok(0), true, cfg, None);
        assert!(out.contains("FAIL gh token nobody:"), "{out}");
        assert!(
            out.contains("INFO gh active account: unknown (information only)"),
            "{out}"
        );
        assert!(out.ends_with("exit=1"), "{out}");
    }

    #[test]
    fn failures_do_not_stop_later_checks_and_hide_secrets() {
        let out = run_with(Err("down".into()), false);
        assert!(out.contains("FAIL boat: http error: down"), "{out}");
        assert!(out.contains("FAIL linked environments: off"), "{out}");
        assert!(out.contains("PASS state:"), "{out}");
        assert!(!out.contains("secret"), "{out}");
        assert_eq!(
            out.lines()
                .filter(|l| l.starts_with("PASS") || l.starts_with("FAIL"))
                .count(),
            8
        );
    }

    #[test]
    fn missing_inputs_fail_dependent_checks() {
        let make = |_: &Config, _: &str| -> Box<dyn BoatApi> { Box::new(ListOnly(Ok(0))) };
        let inputs = Inputs {
            config: Err(Error::Config("bad".into())),
            config_dir: Ok(std::path::PathBuf::from("/cfg/kifune")),
            api_key: Err(Error::Config("no key".into())),
            boat: &make,
            t3: Err(Error::Config("t3 CLI not found".into())),
            gh: &Gh,
            gh_active: None,
            store: Ok(temp_store()),
        };
        let out = render(&checks(&inputs));
        assert!(out.contains("FAIL boat: needs a valid config"), "{out}");
        assert!(out.contains("FAIL t3 version: needs the t3 CLI"), "{out}");
        assert!(
            out.lines().next().unwrap().starts_with("FAIL config: "),
            "{out}"
        );
        assert!(out.lines().next().unwrap().ends_with("bad"), "{out}");
        assert!(
            !out.contains("gh token"),
            "no gh check without a config: {out}"
        );
        assert!(out.contains("PASS state:"), "{out}");
    }

    /// Returns the rendered `t3 version` line for a local t3 that reports `v`.
    /// Other lines can fail here, so the test reads only this one.
    fn version_line(v: &'static str) -> String {
        let make = |_: &Config, _: &str| -> Box<dyn BoatApi> { Box::new(ListOnly(Ok(0))) };
        let inputs = Inputs {
            config: Ok(Config::default()),
            config_dir: Ok(std::path::PathBuf::from("/cfg/kifune")),
            api_key: Ok(concat!("boat", "_doctorsecret1234").into()),
            boat: &make,
            t3: Ok(Box::new(T3(true, v))),
            gh: &Gh,
            gh_active: None,
            store: Ok(temp_store()),
        };
        render(&checks(&inputs))
            .lines()
            .find(|l| l.contains("t3 version"))
            .unwrap()
            .to_string()
    }

    #[test]
    fn unsupported_t3_version_fails_and_names_the_range() {
        let line = version_line("0.0.9");
        assert_eq!(
            line,
            "FAIL t3 version: T3 Code 0.0.9 is not supported. kifune supports T3 Code >=0.1.13, <0.2.0. Update T3 Code or kifune."
        );
        assert!(version_line("0.2.0").starts_with("FAIL t3 version: T3 Code 0.2.0 "));
        assert!(version_line("garbage").starts_with("FAIL t3 version: "));
    }

    #[test]
    fn supported_nightly_passes_unredacted() {
        let line = version_line("0.1.14-nightly.20261201.5530");
        assert!(
            line == "PASS t3 version: 0.1.14-nightly.20261201.5530",
            "{line}"
        );
    }

    fn signin_off(owners: &[&str], user: &str) -> Config {
        Config {
            allowed_owners: owners.iter().map(|o| o.to_string()).collect(),
            github_user: user.into(),
            gh_signin: false,
            ..Config::default()
        }
    }

    #[test]
    fn signin_off_with_a_missing_token_is_info_only() {
        let out = run_cfg(Ok(0), true, signin_off(&["octo-user"], "nobody"), None);
        assert!(!out.contains("FAIL gh"), "{out}");
        assert!(!out.contains("PASS gh"), "{out}");
        assert!(
            out.contains(
                "INFO gh token nobody: missing. Public repos need no token. A private repo needs: gh auth login"
            ),
            "{out}"
        );
        assert!(out.ends_with("exit=0"), "{out}");
    }

    #[test]
    fn signin_off_with_a_token_reports_it_as_info() {
        let out = run_cfg(Ok(0), true, signin_off(&["octo-user"], "octo-user"), None);
        assert!(
            out.contains("INFO gh token octo-user: present, used only to clone private repos"),
            "{out}"
        );
        assert!(!out.contains("secret"), "{out}");
        assert!(out.ends_with("exit=0"), "{out}");
    }

    #[test]
    fn signin_off_with_no_owners_runs_no_gh_check() {
        let out = run_cfg(Ok(0), true, signin_off(&[], "nobody"), None);
        assert!(!out.contains("gh token"), "{out}");
        assert!(out.ends_with("exit=0"), "{out}");
    }

    #[test]
    fn signin_off_with_no_github_user_is_info_only() {
        let out = run_cfg(Ok(0), true, signin_off(&["octo-user"], ""), None);
        assert!(
            out.contains("INFO gh token: github_user is empty."),
            "{out}"
        );
        assert!(out.ends_with("exit=0"), "{out}");
    }

    #[test]
    fn signin_on_with_no_github_user_fails() {
        let cfg = Config {
            gh_signin: true,
            ..signin_off(&["octo-user"], "")
        };
        let out = run_cfg(Ok(0), true, cfg, None);
        assert!(
            out.contains("FAIL gh token: gh_signin is true and github_user is empty"),
            "{out}"
        );
        assert!(out.ends_with("exit=1"), "{out}");
    }

    #[test]
    fn not_set_up_config_line_is_exact() {
        let make = |_: &Config, _: &str| -> Box<dyn BoatApi> { Box::new(ListOnly(Ok(0))) };
        let inputs = Inputs {
            config: Err(Error::Guard(config::NOT_SET_UP.into())),
            config_dir: Ok(std::path::PathBuf::from("/cfg/kifune")),
            api_key: Err(Error::Config("no key".into())),
            boat: &make,
            t3: Ok(Box::new(T3(true, "0.1.13"))),
            gh: &Gh,
            gh_active: None,
            store: Ok(temp_store()),
        };
        let out = render(&checks(&inputs));
        assert_eq!(
            out.lines().next(),
            Some("FAIL config: kifune is not set up")
        );
        assert!(!out.contains("gh token"), "{out}");
        assert!(!info(&inputs).contains("gh token"));
    }
}
