//! `bootstrap::up` for an owner in `explicit_owners`: the guard needs a
//! reason, the token comes from the mapped account, gh sign-in stays off,
//! and each use writes one `explicit` line to the event log before any
//! network call.

mod bootstrap_support;

use bootstrap_support::*;
use kifune::Error;
use kifune::config::{Config, ExplicitOwner};
use kifune::events::{self, Body, Explicit};
use kifune::guard::explicit_refusal;

const REASON: &str = "please run the tests for example-org/sample-repo on boat";

/// `gh_signin` is true on purpose: an explicit owner must turn it off.
fn explicit_config() -> Config {
    Config {
        gh_signin: true,
        explicit_owners: vec![ExplicitOwner {
            owner: "example-org".into(),
            github_user: "example-user".into(),
        }],
        ..signin_off_config()
    }
}

/// A rig whose probe fails, as `git ls-remote` does for a private repo.
fn private_rig() -> Rig {
    let rig = Rig::new(explicit_config());
    rig.boat.on_exec(
        "ls-remote",
        failed(128, "", "fatal: could not read Username"),
    );
    rig
}

/// The `explicit` lines of the event log, with the install id of each.
fn explicit_lines(rig: &Rig) -> Vec<(String, Explicit)> {
    let text = std::fs::read_to_string(events::path(&rig.tmp.store)).unwrap_or_default();
    events::parse(&text)
        .into_iter()
        .filter_map(|e| match e.body {
            Body::Explicit(x) => Some((e.install_id, x)),
            _ => None,
        })
        .collect()
}

fn assert_refused(rig: &Rig, explicit: Option<&str>) {
    let cfg = rig.cfg.clone();
    let err = rig
        .up_explicit(&cfg, "example-org/sample-repo", None, explicit)
        .unwrap_err();
    match &err {
        Error::Guard(m) => assert_eq!(m, &explicit_refusal("example-org")),
        other => panic!("want a guard error, got {other:?}"),
    }
    assert_eq!(err.exit_code(), 2);
    assert!(rig.boat.calls().is_empty(), "{:?}", rig.boat.calls());
    assert!(rig.events().is_empty(), "{:?}", rig.events());
    assert!(rig.gh.asked().is_empty());
    assert!(explicit_lines(rig).is_empty());
}

#[test]
fn explicit_owner_without_a_reason_is_refused_before_any_call() {
    assert_refused(&Rig::new(explicit_config()), None);
}

#[test]
fn explicit_owner_with_a_blank_reason_is_refused() {
    let rig = Rig::new(explicit_config());
    assert_refused(&rig, Some(""));
    assert_refused(&rig, Some("  \n\t "));
}

#[test]
fn explicit_owner_with_a_reason_uses_the_mapped_account_and_no_signin() {
    let rig = private_rig();
    let cfg = rig.cfg.clone();
    rig.up_explicit(&cfg, "example-org/sample-repo", None, Some(REASON))
        .unwrap();
    assert_eq!(rig.gh.asked(), ["example-user"]);
    let steps = rig.steps.borrow();
    assert!(!steps.iter().any(|s| s == "gh-login"), "{steps:?}");
    assert_eq!(steps[..3], ["guard", "t3-version", "create"]);
    assert!(steps.iter().any(|s| s == "probe-repo"), "{steps:?}");
    let cmds = rig.boat.exec_commands();
    assert!(!cmds.iter().any(|c| c.contains("gh auth")), "{cmds:#?}");
    assert!(!cmds.iter().any(|c| c.contains(REASON)), "{cmds:#?}");
}

#[test]
fn explicit_use_writes_one_event_line() {
    let rig = Rig::new(explicit_config());
    let cfg = rig.cfg.clone();
    let quoted = format!("  {REASON}\n\"forged\": 1  ");
    rig.up_explicit(&cfg, "Example-Org/sample-repo", None, Some(&quoted))
        .unwrap();
    let lines = explicit_lines(&rig);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let (install_id, line) = &lines[0];
    assert_eq!(line.repo, "Example-Org/sample-repo");
    assert_eq!(line.github_user, "example-user");
    assert_eq!(install_id, INSTALL_ID);
    // The newline goes, so the reason cannot start a forged log line.
    assert_eq!(line.reason, format!("{REASON}\"forged\": 1"));
    for call in rig.boat.calls() {
        assert!(!format!("{call:?}").contains(REASON), "{call:?}");
    }
}

#[test]
fn log_write_failure_refuses_before_create() {
    let rig = Rig::new(explicit_config());
    let path = events::path(&rig.tmp.store);
    std::fs::create_dir_all(&path).unwrap();
    let cfg = rig.cfg.clone();
    let err = rig
        .up_explicit(&cfg, "example-org/sample-repo", None, Some(REASON))
        .unwrap_err();
    assert!(err.to_string().contains("event log"), "{err}");
    assert!(rig.boat.calls().is_empty(), "{:?}", rig.boat.calls());
}

#[test]
fn allowed_owner_ignores_the_reason() {
    let rig = Rig::new(explicit_config());
    let cfg = rig.cfg.clone();
    rig.up_explicit(&cfg, "octo-user/sample-repo", None, Some(REASON))
        .unwrap();
    assert_eq!(rig.gh.asked(), ["octo-user"]);
    assert!(rig.steps.borrow().iter().any(|s| s == "gh-login"));
    assert!(explicit_lines(&rig).is_empty());
}

#[test]
fn unknown_owner_with_a_reason_is_still_refused() {
    let rig = Rig::new(explicit_config());
    let cfg = rig.cfg.clone();
    let err = rig
        .up_explicit(&cfg, "other-user/sample-repo", None, Some(REASON))
        .unwrap_err();
    match err {
        Error::Guard(m) => assert!(m.contains("is not allowed"), "{m}"),
        other => panic!("want a guard error, got {other:?}"),
    }
    assert!(rig.boat.calls().is_empty());
    assert!(explicit_lines(&rig).is_empty());
}

#[test]
fn a_long_reason_is_cut() {
    let rig = Rig::new(explicit_config());
    let cfg = rig.cfg.clone();
    let long = "x".repeat(events::MAX_REASON_CHARS + 50);
    rig.up_explicit(&cfg, "example-org/sample-repo", None, Some(&long))
        .unwrap();
    let lines = explicit_lines(&rig);
    assert_eq!(lines[0].1.reason.chars().count(), events::MAX_REASON_CHARS);
}

#[test]
fn a_token_and_an_escape_in_the_reason_never_reach_the_log() {
    let rig = Rig::new(explicit_config());
    let cfg = rig.cfg.clone();
    let token = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
    let reason = format!("run the tests \u{1b}[31mwith {token}\u{1b}[0m please");
    rig.up_explicit(&cfg, "example-org/sample-repo", None, Some(&reason))
        .unwrap();
    let text = std::fs::read_to_string(events::path(&rig.tmp.store)).unwrap();
    assert!(!text.contains(&token), "{text}");
    assert!(
        !text.contains('\u{1b}') && !text.contains(r"\u001b"),
        "{text}"
    );
    let lines = explicit_lines(&rig);
    let logged = &lines[0].1.reason;
    assert!(logged.starts_with("run the tests with "), "{logged}");
    assert!(logged.ends_with(" please"), "{logged}");
}
