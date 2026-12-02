//! `kifune doctor` on fakes: the PASS, WARN, FAIL and INFO lines, the
//! ` fix:` rule, the key expiry warning and `--json`.

use std::path::PathBuf;

use kifune::boat::{
    BoatApi, CreateSandbox, ExecRequest, ExecResult, HostedPort, Limits, Me, Sandbox,
};
use kifune::commands::doctor::{
    self, Check, FIX_BOAT_DOWN, FIX_INIT, FIX_LINKED, FIX_NEW_KEY, Inputs, KeyExpiry,
};
use kifune::config::{self, Config};
use kifune::error::{Error, Result};
use kifune::github::GitHubToken;
use kifune::state::Store;
use kifune::t3::{LinkedEnv, T3Cli};

/// A boat fake that answers the list call, and the plan calls when the
/// test sets them. `None` keeps the trait default, which makes no call.
struct ListOnly(std::result::Result<usize, Error>, Plan);

#[derive(Default)]
struct Plan {
    limits: Option<std::result::Result<Limits, Error>>,
    me: Option<std::result::Result<Me, Error>>,
}

fn copy_opt<T: Clone>(v: &Option<std::result::Result<T, Error>>) -> Result<Option<T>> {
    match v {
        None => Ok(None),
        Some(Ok(t)) => Ok(Some(t.clone())),
        Some(Err(e)) => Err(clone_err(e)),
    }
}

fn unused<T>() -> Result<T> {
    Err(Error::Http("not used by doctor".into()))
}

fn clone_err(e: &Error) -> Error {
    match e {
        Error::Boat {
            status,
            code,
            message,
        } => Error::Boat {
            status: *status,
            code: code.clone(),
            message: message.clone(),
        },
        Error::Http(m) => Error::Http(m.clone()),
        other => Error::Http(other.to_string()),
    }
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
            Err(e) => Err(clone_err(e)),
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
    fn limits(&self) -> Result<Option<Limits>> {
        copy_opt(&self.1.limits)
    }
    fn me(&self) -> Result<Option<Me>> {
        copy_opt(&self.1.me)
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

const KEY: &str = concat!("boat", "_doctorsecret1234");
const NOW: u64 = 1_796_000_000;

/// The healthy inputs. Each test changes the fields it needs.
struct Setup {
    config: Result<Config>,
    api_key: Result<String>,
    boat: std::result::Result<usize, Error>,
    t3: Result<(bool, &'static str)>,
    gh_active: Option<&'static str>,
    expiry: Option<KeyExpiry>,
    secret_store: Option<String>,
    legacy: Vec<&'static str>,
    limits: Option<std::result::Result<Limits, Error>>,
    me: Option<std::result::Result<Me, Error>>,
}

impl Setup {
    fn healthy() -> Setup {
        Setup {
            config: Ok(Config {
                allowed_owners: vec!["octo-user".into(), "other".into()],
                github_user: "octo-user".into(),
                gh_signin: true,
                ..Config::default()
            }),
            api_key: Ok(KEY.into()),
            boat: Ok(2),
            t3: Ok((true, "0.1.13")),
            gh_active: Some("other-user"),
            expiry: None,
            secret_store: None,
            legacy: Vec::new(),
            limits: None,
            me: None,
        }
    }

    fn checks(self) -> Vec<Check> {
        let boat = self.boat;
        let (limits, me) = (self.limits, self.me);
        let make = move |_: &Config, _: &str| -> Box<dyn BoatApi> {
            let plan = Plan {
                limits: limits
                    .as_ref()
                    .map(|r| r.as_ref().map_err(clone_err).cloned()),
                me: me.as_ref().map(|r| r.as_ref().map_err(clone_err).cloned()),
            };
            Box::new(ListOnly(
                match &boat {
                    Ok(n) => Ok(*n),
                    Err(e) => Err(clone_err(e)),
                },
                plan,
            ))
        };
        let expiry = self.expiry;
        let lookup = move |_: &str| expiry;
        let inputs = Inputs {
            config: self.config,
            config_dir: Ok(PathBuf::from("/cfg/kifune")),
            api_key: self.api_key,
            boat: &make,
            t3: self.t3.map(|(on, v)| Box::new(T3(on, v)) as Box<dyn T3Cli>),
            gh: &Gh,
            gh_active: self.gh_active.map(str::to_string),
            store: Ok(temp_store()),
            secret_store: self.secret_store,
            key_expiry: &lookup,
            now: NOW,
            legacy: Ok(self.legacy.iter().map(|s| s.to_string()).collect()),
        };
        doctor::all_checks(&inputs)
    }

    fn text(self) -> String {
        let all = self.checks();
        format!("{}exit={}", doctor::render(&all), doctor::exit_code(&all))
    }
}

fn line_of(out: &str, name: &str) -> String {
    out.lines()
        .find(|l| l.split_once(' ').is_some_and(|(_, r)| r.starts_with(name)))
        .unwrap_or_else(|| panic!("no {name} line in {out}"))
        .to_string()
}

#[test]
fn healthy_setup_passes_and_checks_only_github_user() {
    let out = Setup::healthy().text();
    assert!(
        out.contains("PASS config: loaded from /cfg/kifune"),
        "{out}"
    );
    assert!(
        out.contains("PASS boat: reachable, 2 kifune sandboxes"),
        "{out}"
    );
    assert!(out.contains("PASS t3 version: 0.1.13\n"), "{out}");
    assert!(out.contains("PASS linked environments: on\n"), "{out}");
    assert!(out.contains("PASS gh token octo-user: present"), "{out}");
    assert!(!out.contains("gh token other"), "{out}");
    assert!(out.contains("PASS state: readable, 0 tracked"), "{out}");
    assert!(
        out.contains("INFO gh active account: other-user (information only)"),
        "{out}"
    );
    assert!(!out.contains("fix:"), "{out}");
    assert!(out.ends_with("exit=0"), "{out}");
}

/// Issue #10: doctor reports a legacy config as a WARN line and keeps
/// exit code 0.
#[test]
fn legacy_config_is_a_warn_line_with_fix_kifune_init() {
    let setup = Setup {
        legacy: vec!["the config is still in the legacy dir /h/.kifune/config.json"],
        ..Setup::healthy()
    };
    let out = setup.text();
    assert!(
        out.contains(
            "WARN legacy config: the config is still in the legacy dir /h/.kifune/config.json fix: kifune init
"
        ),
        "{out}"
    );
    assert!(out.ends_with("exit=0"), "{out}");
    assert!(!Setup::healthy().text().contains("legacy config"));
}

/// Spec scenario "missing key": no boat key in any layer or store.
#[test]
fn missing_key_json_fails_api_key_with_fix_kifune_init() {
    let setup = Setup {
        api_key: Err(Error::Config(
            "no boat API key: run kifune init, or set KIFUNE_BOAT_API_KEY for this process".into(),
        )),
        ..Setup::healthy()
    };
    let all = setup.checks();
    let doc = doctor::to_json(&all);
    let checks = doc["checks"].as_array().unwrap();
    let key = checks.iter().find(|c| c["name"] == "api key").unwrap();
    assert_eq!(key["status"], "FAIL");
    assert_eq!(key["fix"], "kifune init");
    assert_eq!(doc["ok"], false);
    let boat = checks.iter().find(|c| c["name"] == "boat").unwrap();
    assert_eq!(boat["detail"], "needs the API key");
    assert_eq!(boat["fix"], FIX_INIT);
    for c in checks {
        let keys: Vec<&String> = c.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["detail", "fix", "name", "status"], "{c}");
        if c["status"] == "PASS" || c["status"] == "INFO" {
            assert!(c["fix"].is_null(), "{c}");
        }
    }
}

#[test]
fn every_failure_path_ends_with_a_fix() {
    let cases = [
        Setup {
            config: Err(Error::Guard(config::NOT_SET_UP.into())),
            api_key: Err(Error::Config("no key".into())),
            t3: Err(Error::Config("t3 CLI not found".into())),
            ..Setup::healthy()
        },
        Setup {
            config: Err(Error::Config("idle_minutes: out of range".into())),
            ..Setup::healthy()
        },
        Setup {
            boat: Err(Error::Http("connection refused".into())),
            t3: Ok((false, "0.0.9")),
            ..Setup::healthy()
        },
        Setup {
            config: Ok(Config {
                github_user: "nobody".into(),
                gh_signin: true,
                ..Config::default()
            }),
            expiry: Some(KeyExpiry::At(NOW - 1)),
            ..Setup::healthy()
        },
        Setup {
            config: Ok(Config {
                gh_signin: true,
                ..Config::default()
            }),
            expiry: Some(KeyExpiry::At(NOW + 3 * 86_400)),
            ..Setup::healthy()
        },
    ];
    let mut failures = 0;
    for setup in cases {
        let out = setup.text();
        for line in out
            .lines()
            .filter(|l| l.starts_with("FAIL") || l.starts_with("WARN"))
        {
            failures += 1;
            let (_, fix) = line
                .rsplit_once(" fix: ")
                .unwrap_or_else(|| panic!("{line}"));
            assert!(!fix.trim().is_empty(), "{line}");
        }
        for line in out
            .lines()
            .filter(|l| l.starts_with("PASS") || l.starts_with("INFO"))
        {
            assert!(!line.contains(" fix: "), "{line}");
        }
    }
    assert!(failures >= 14, "only {failures} failure lines swept");
}

#[test]
fn spec_fix_lines_are_exact() {
    let out = Setup {
        config: Err(Error::Guard(config::NOT_SET_UP.into())),
        t3: Ok((false, "0.0.9")),
        ..Setup::healthy()
    }
    .text();
    assert_eq!(
        line_of(&out, "config"),
        "FAIL config: kifune is not set up fix: kifune init"
    );
    assert_eq!(
        line_of(&out, "linked environments"),
        format!("FAIL linked environments: off fix: {FIX_LINKED}")
    );
    assert_eq!(
        line_of(&out, "t3 version"),
        "FAIL t3 version: T3 Code 0.0.9 is not supported. kifune supports T3 Code >=0.1.13, <0.2.0. Update T3 Code or kifune. fix: update T3 Code to a version in >=0.1.13, <0.2.0"
    );
    assert_eq!(
        line_of(&out, "boat"),
        "FAIL boat: needs a valid config fix: kifune init"
    );
}

#[test]
fn boat_refusal_and_outage_have_different_fixes() {
    let refused = Setup {
        boat: Err(Error::Boat {
            status: 401,
            code: "unauthorized".into(),
            message: "bad key".into(),
        }),
        ..Setup::healthy()
    }
    .text();
    assert!(
        line_of(&refused, "boat").ends_with(" fix: kifune init"),
        "{refused}"
    );
    let down = Setup {
        boat: Err(Error::Http("down".into())),
        ..Setup::healthy()
    }
    .text();
    assert_eq!(
        line_of(&down, "boat"),
        format!("FAIL boat: http error: down fix: {FIX_BOAT_DOWN}")
    );
}

#[test]
fn failures_do_not_stop_later_checks_and_hide_secrets() {
    let out = Setup {
        boat: Err(Error::Http("down".into())),
        t3: Ok((false, "0.1.13")),
        ..Setup::healthy()
    }
    .text();
    assert!(out.contains("FAIL linked environments: off"), "{out}");
    assert!(out.contains("PASS state:"), "{out}");
    assert!(!out.contains("secret"), "{out}");
    let counted = out
        .lines()
        .filter(|l| l.starts_with("PASS") || l.starts_with("FAIL"))
        .count();
    assert_eq!(counted, 8, "{out}");
    assert!(out.ends_with("exit=1"), "{out}");
}

#[test]
fn key_expiry_warns_within_fourteen_days_and_never_fails_doctor() {
    let at = |days: u64| Setup {
        expiry: Some(KeyExpiry::At(NOW + days * 86_400)),
        ..Setup::healthy()
    };
    let soon = at(14).text();
    let line = line_of(&soon, "api key expiry");
    assert!(
        line.starts_with("WARN api key expiry: expires on "),
        "{line}"
    );
    assert!(
        line.ends_with(&format!("in 14 days fix: {FIX_NEW_KEY}")),
        "{line}"
    );
    assert!(soon.ends_with("exit=0"), "{soon}");

    let later = at(15).text();
    let line = line_of(&later, "api key expiry");
    assert!(
        line.starts_with("PASS api key expiry: expires on "),
        "{line}"
    );
    assert!(!line.contains("fix:"), "{line}");

    let never = Setup {
        expiry: Some(KeyExpiry::Never),
        ..Setup::healthy()
    }
    .text();
    assert!(
        never.contains("PASS api key expiry: never expires"),
        "{never}"
    );

    let gone = Setup {
        expiry: Some(KeyExpiry::At(NOW)),
        ..Setup::healthy()
    }
    .text();
    assert!(
        gone.contains("FAIL api key expiry: the key expired on "),
        "{gone}"
    );
    assert!(gone.ends_with("exit=1"), "{gone}");

    let unknown = Setup::healthy().text();
    assert!(!unknown.contains("api key expiry"), "{unknown}");
}

#[test]
fn json_lists_info_lines_and_ok_is_true_when_nothing_fails() {
    let doc = doctor::to_json(&Setup::healthy().checks());
    assert_eq!(doc["ok"], true);
    let checks = doc["checks"].as_array().unwrap();
    let info = checks
        .iter()
        .find(|c| c["name"] == "gh active account")
        .unwrap();
    assert_eq!(info["status"], "INFO");
    assert_eq!(info["detail"], "other-user (information only)");
}

fn signin_off(owners: &[&str], user: &str) -> Setup {
    Setup {
        config: Ok(Config {
            allowed_owners: owners.iter().map(|o| o.to_string()).collect(),
            github_user: user.into(),
            gh_signin: false,
            ..Config::default()
        }),
        gh_active: None,
        ..Setup::healthy()
    }
}

#[test]
fn signin_rules_follow_gh_signin() {
    let out = signin_off(&["octo-user"], "nobody").text();
    assert!(
        !out.contains("FAIL gh") && !out.contains("PASS gh"),
        "{out}"
    );
    assert!(
        out.contains(
            "INFO gh token nobody: missing. Public repos need no token. A private repo needs: gh auth login"
        ),
        "{out}"
    );
    assert!(out.ends_with("exit=0"), "{out}");

    let out = signin_off(&["octo-user"], "octo-user").text();
    assert!(
        out.contains("INFO gh token octo-user: present, used only to clone private repos"),
        "{out}"
    );
    assert!(!out.contains("secret"), "{out}");

    let out = signin_off(&[], "nobody").text();
    assert!(!out.contains("gh token"), "{out}");

    let out = signin_off(&["octo-user"], "").text();
    assert!(
        out.contains("INFO gh token: github_user is empty."),
        "{out}"
    );

    let mut on = signin_off(&["octo-user"], "");
    if let Ok(c) = on.config.as_mut() {
        c.gh_signin = true;
    }
    let out = on.text();
    assert!(
        out.contains("FAIL gh token: gh_signin is true and github_user is empty fix: kifune init --github-user <login>"),
        "{out}"
    );
    assert!(out.ends_with("exit=1"), "{out}");

    let mut nobody = signin_off(&[], "nobody");
    if let Ok(c) = nobody.config.as_mut() {
        c.gh_signin = true;
    }
    let out = nobody.text();
    assert!(
        out.contains("FAIL gh token nobody: config error: gh has no token for nobody fix: gh auth login, and sign in as nobody"),
        "{out}"
    );
    assert!(
        out.contains("INFO gh active account: unknown (information only)"),
        "{out}"
    );
}

#[test]
fn supported_nightly_passes_unredacted() {
    let out = Setup {
        t3: Ok((true, "0.1.14-nightly.20261201.5530")),
        ..Setup::healthy()
    }
    .text();
    assert_eq!(
        line_of(&out, "t3 version"),
        "PASS t3 version: 0.1.14-nightly.20261201.5530"
    );
}

#[test]
fn file_secret_store_is_an_info_line() {
    let dir = std::path::Path::new("/cfg/kifune");
    let setup = Setup {
        secret_store: Some(kifune::secrets::store_info("file", dir)),
        ..Setup::healthy()
    };
    let all = setup.checks();
    let out = doctor::render(&all);
    let want = format!(
        "INFO secret store: file {}",
        dir.join(kifune::secrets::SECRETS_DIR).display()
    );
    assert!(out.contains(&want), "{out}");
    assert_eq!(doctor::exit_code(&all), 0);
    let doc = doctor::to_json(&all);
    let line = doc["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "secret store")
        .unwrap()
        .clone();
    assert_eq!(line["status"], "INFO");
    assert!(line["fix"].is_null());
    assert_eq!(kifune::secrets::store_info("os", dir), "os");
}

#[test]
fn each_explicit_owner_gets_an_info_line_with_its_token_state() {
    let mut setup = Setup::healthy();
    setup.config = Ok(Config {
        explicit_owners: vec![
            config::ExplicitOwner {
                owner: "example-org".into(),
                github_user: "octo-user".into(),
            },
            config::ExplicitOwner {
                owner: "example-team".into(),
                github_user: "example-user".into(),
            },
        ],
        ..setup.config.unwrap()
    });
    let out = setup.text();
    assert!(
        out.contains(
            "INFO explicit owner example-org: needs an explicit request. Clones as octo-user, gh sign-in off. Token: present\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "INFO explicit owner example-team: needs an explicit request. Clones as example-user, gh sign-in off. Token: missing. Run gh auth login and sign in as example-user\n"
        ),
        "{out}"
    );
    assert!(!out.contains("gho_secretvalue"), "{out}");
    assert!(out.ends_with("exit=0"), "{out}");
}

fn fixture_limits(name: &str) -> Limits {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/boat")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn octo_me() -> Me {
    Me {
        login: Some("octo-user".into()),
        email: Some("octo-user@example.com".into()),
    }
}

#[test]
fn a_fake_without_the_plan_calls_prints_no_plan_lines() {
    let out = Setup::healthy().text();
    assert!(!out.contains("boat plan"), "{out}");
    assert!(!out.contains("boat account"), "{out}");
}

#[test]
fn a_paid_plan_passes_and_names_the_account() {
    let out = Setup {
        limits: Some(Ok(fixture_limits("limits.json"))),
        me: Some(Ok(octo_me())),
        ..Setup::healthy()
    }
    .text();
    assert!(
        out.contains("PASS boat plan: can start sandboxes, plan box_20\n"),
        "{out}"
    );
    assert!(out.contains("INFO boat account: octo-user\n"), "{out}");
    assert!(out.ends_with("exit=0"), "{out}");
}

#[test]
fn a_billing_block_fails_and_names_the_login() {
    let out = Setup {
        limits: Some(Ok(fixture_limits("limits-blocked.json"))),
        me: Some(Ok(octo_me())),
        ..Setup::healthy()
    }
    .text();
    let line = line_of(&out, "boat plan");
    assert_eq!(
        line,
        concat!(
            "FAIL boat plan: boat refuses new sandboxes: subscription_required, access tier trial ",
            "fix: boat billing, or open https://boat.dev/dashboard as boat account octo-user, ",
            "then kifune doctor"
        )
    );
    assert!(out.ends_with("exit=1"), "{out}");
}

#[test]
fn can_start_false_alone_fails() {
    let limits = Limits {
        can_start: Some(false),
        ..fixture_limits("limits.json")
    };
    let out = Setup {
        limits: Some(Ok(limits)),
        me: Some(Err(Error::Http("down".into()))),
        ..Setup::healthy()
    }
    .text();
    let line = line_of(&out, "boat plan");
    assert!(
        line.starts_with("FAIL boat plan: boat refuses new sandboxes: canStart is false"),
        "{line}"
    );
    assert!(line.contains("as the account of this key"), "{line}");
    assert!(
        out.contains("INFO boat account: unknown (http error: down)"),
        "{out}"
    );
    assert!(out.ends_with("exit=1"), "{out}");
}

#[test]
fn a_key_without_account_read_warns_and_never_fails() {
    let refused = Error::Boat {
        status: 403,
        code: "forbidden".into(),
        message: "missing scope".into(),
    };
    let out = Setup {
        limits: Some(Err(refused)),
        ..Setup::healthy()
    }
    .text();
    let line = line_of(&out, "boat plan");
    assert!(
        line.starts_with("WARN boat plan: cannot read the plan"),
        "{line}"
    );
    assert!(
        line.ends_with(&format!("fix: {}", doctor::plan::FIX_ACCOUNT_READ)),
        "{line}"
    );
    assert!(out.ends_with("exit=0"), "{out}");
}

#[test]
fn a_full_start_window_warns_and_never_points_at_billing() {
    let full: Limits = serde_json::from_str(
        r#"{"canStart":false,"blockedReason":null,"startBlockedReason":"start_limit",
"sandboxPlanKey":"box_20","starts":{"day":{"limit":150,"used":150,"remaining":0}}}"#,
    )
    .unwrap();
    let out = Setup {
        limits: Some(Ok(full)),
        me: Some(Ok(octo_me())),
        ..Setup::healthy()
    }
    .text();
    let line = line_of(&out, "boat plan");
    assert_eq!(
        line,
        concat!(
            "WARN boat plan: boat refuses new starts: day start window full (150/150), ",
            "resets within a day ",
            "fix: wait for the window to reset, or turn on extra starts with boat billing"
        )
    );
    assert!(out.ends_with("exit=0"), "{out}");
}

/// A boat account that signs in with email names that email in the fix,
/// in the billing reason and in the account line. The text output keeps
/// it in full. `--json` masks it.
#[test]
fn doctor_json_masks_an_email_shaped_account() {
    let email = "octo.user@example.com";
    let limits = Limits {
        blocked_reason: Some(format!("trial of {email} ended")),
        ..fixture_limits("limits-blocked.json")
    };
    let setup = || Setup {
        limits: Some(Ok(limits.clone())),
        me: Some(Ok(Me {
            login: None,
            email: Some(email.into()),
        })),
        ..Setup::healthy()
    };
    let out = setup().text();
    let line = line_of(&out, "boat plan");
    assert!(line.contains(&format!("trial of {email} ended")), "{line}");
    assert!(
        line.contains(&format!("as boat account {email},")),
        "{line}"
    );
    assert!(
        out.contains(&format!("INFO boat account: {email}\n")),
        "{out}"
    );
    let doc = doctor::to_json(&setup().checks());
    let json = serde_json::to_string(&doc).unwrap();
    assert!(!json.contains("octo.user"), "{json}");
    let find = |name: &str| {
        doc["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap()
            .clone()
    };
    let plan = find("boat plan");
    assert!(
        plan["detail"]
            .as_str()
            .unwrap()
            .contains("trial of o***@example.com ended"),
        "{plan}"
    );
    assert!(
        plan["fix"]
            .as_str()
            .unwrap()
            .contains("as boat account o***@example.com,"),
        "{plan}"
    );
    assert_eq!(find("boat account")["detail"], "o***@example.com");
}
