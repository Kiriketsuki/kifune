//! Tests for the version skew policy in `kifune::t3::version`, and for its
//! enforcement in the `up` step `t3-version`.

mod bootstrap_support;

use std::cell::RefCell;

use bootstrap_support::*;
use kifune::bootstrap::{self, Deps};
use kifune::config::Config;
use kifune::guard;
use kifune::t3::version::{self, Core, SUPPORTED, Version, VersionRange};
use kifune::t3::{LinkedEnv, T3Cli};
use kifune::{Error, Result};

const RANGE_TEXT: &str = ">=0.1.13, <0.2.0";

fn core(major: u64, minor: u64, patch: u64) -> Core {
    Core {
        major,
        minor,
        patch,
    }
}

/// One parse case: the input text and the core and prerelease it gives.
type ParseCase = (&'static str, Option<(Core, Option<&'static str>)>);

#[test]
fn supported_range_renders_as_documented() {
    assert_eq!(SUPPORTED.to_string(), RANGE_TEXT);
    assert_eq!(SUPPORTED.min, core(0, 1, 13));
    assert_eq!(SUPPORTED.max, core(0, 2, 0));
    let nightly = version::parse("0.1.14-nightly.1").unwrap();
    assert!(SUPPORTED.contains(&nightly), "the policy accepts nightlies");
}

#[test]
fn parse_table() {
    let cases: [ParseCase; 12] = [
        ("0.1.13", Some((core(0, 1, 13), None))),
        ("v0.1.13", Some((core(0, 1, 13), None))),
        (
            "0.1.14-nightly.20261201.5530",
            Some((core(0, 1, 14), Some("nightly.20261201.5530"))),
        ),
        ("1.2.3+build.7", Some((core(1, 2, 3), None))),
        ("1.2.3-rc.1+build", Some((core(1, 2, 3), Some("rc.1")))),
        (" 10.20.30 ", Some((core(10, 20, 30), None))),
        ("0.1", None),
        ("0.1.x", None),
        ("0.1.13.4", None),
        ("0.1.13-", None),
        ("0.1.13-bad!", None),
        ("", None),
    ];
    for (text, want) in cases {
        let want = want.map(|(core, pre)| Version {
            core,
            pre: pre.map(str::to_string),
        });
        assert_eq!(version::parse(text), want, "{text:?}");
    }
}

#[test]
fn supported_range_table() {
    let cases = [
        ("0.0.9", false),
        ("0.1.12", false),
        ("0.1.13-nightly.20261101.5000", false),
        ("0.1.13", true),
        ("0.1.13+build.1", true),
        ("0.1.14-nightly.20261201.5530", true),
        ("0.1.14", true),
        ("0.1.99", true),
        ("0.2.0-nightly.20270101.1", false),
        ("0.2.0", false),
        ("1.0.0", false),
    ];
    for (text, want) in cases {
        let v = version::parse(text).unwrap();
        assert_eq!(SUPPORTED.contains(&v), want, "{text}");
        assert_eq!(version::check(text).is_ok(), want, "{text}");
    }
}

#[test]
fn prerelease_flag_off_refuses_nightlies() {
    let stable_only = VersionRange {
        prereleases: false,
        ..SUPPORTED
    };
    assert!(version::check_in(&stable_only, "0.1.14").is_ok());
    assert!(version::check_in(&stable_only, "0.1.14-nightly.20261201.5530").is_err());
}

#[test]
fn check_message_names_the_version_and_the_range() {
    let Err(Error::T3(msg)) = version::check("0.0.9") else {
        panic!("0.0.9 must fail with a t3 error");
    };
    assert_eq!(
        msg,
        "T3 Code 0.0.9 is not supported. kifune supports T3 Code >=0.1.13, <0.2.0. Update T3 Code or kifune."
    );
}

#[test]
fn check_message_for_unreadable_version_names_the_range() {
    let Err(Error::T3(msg)) = version::check("0.1") else {
        panic!("0.1 must fail with a t3 error");
    };
    assert!(msg.contains("\"0.1\""), "{msg}");
    assert!(msg.contains(RANGE_TEXT), "{msg}");
}

/// A local t3 that reports a fixed version and logs into the shared events.
struct VersionT3 {
    events: Events,
    version: &'static str,
}

impl T3Cli for VersionT3 {
    fn version(&self) -> Result<String> {
        self.events.lock().unwrap().push("t3.version".into());
        Ok(self.version.into())
    }
    fn linked_environments_enabled(&self) -> Result<bool> {
        Ok(true)
    }
    fn link(&self, _: &str, _: &str, _: &str) -> Result<LinkedEnv> {
        self.events.lock().unwrap().push("t3.link".into());
        Err(Error::T3("not used".into()))
    }
    fn list(&self) -> Result<Vec<LinkedEnv>> {
        Ok(Vec::new())
    }
    fn unlink(&self, _: &str) -> Result<()> {
        self.events.lock().unwrap().push("t3.unlink".into());
        Ok(())
    }
}

/// Spec scenario "unsupported T3 version": the local t3 reports 0.0.9, so
/// `up` exits 1, names the range, and makes no boat call.
#[test]
fn up_refuses_an_unsupported_t3_version_before_any_boat_call() {
    let events = events();
    let boat = FakeBoat::new(&events);
    let t3 = VersionT3 {
        events: events.clone(),
        version: "0.0.9",
    };
    let gh = FakeGitHub::default();
    let tmp = TempStore::new();
    let deps = Deps {
        boat: &boat,
        t3: &t3,
        gh: &gh,
        store: &tmp.store,
    };
    let cfg = Config {
        allowed_owners: vec!["octo-user".into()],
        github_user: "octo-user".into(),
        install_id: INSTALL_ID.into(),
        ..Config::default()
    };
    let repo = guard::parse("octo-user/sample-repo").unwrap();
    let steps = RefCell::new(Vec::new());
    let progress = |s: &str| steps.borrow_mut().push(s.to_string());

    let err =
        bootstrap::up_with_progress(&deps, &cfg, &repo, None, None, None, &progress).unwrap_err();

    assert_eq!(err.exit_code(), 1);
    let text = err.to_string();
    assert!(text.contains("T3 Code 0.0.9 is not supported"), "{text}");
    assert!(text.contains(RANGE_TEXT), "{text}");
    assert!(text.starts_with("step t3-version failed:"), "{text}");
    assert_eq!(*steps.borrow(), ["guard", "t3-version"]);
    assert!(boat.calls().is_empty(), "{:?}", boat.calls());
    let log = events.lock().unwrap().clone();
    assert!(!log.iter().any(|e| e.starts_with("boat.")), "{log:?}");
    assert!(gh.asked().is_empty());
}

/// A supported nightly passes the step and `up` reaches the end.
#[test]
fn up_accepts_a_supported_nightly() {
    let events = events();
    let boat = FakeBoat::new(&events);
    let nightly = "0.1.14-nightly.20261201.5530";
    boat.on_exec("t3.codes/install.sh", ok(&format!("t3 v{nightly}\n")));
    let t3 = VersionT3 {
        events: events.clone(),
        version: nightly,
    };
    let gh = FakeGitHub::default();
    let tmp = TempStore::new();
    let deps = Deps {
        boat: &boat,
        t3: &t3,
        gh: &gh,
        store: &tmp.store,
    };
    let cfg = Config {
        allowed_owners: vec!["octo-user".into()],
        github_user: "octo-user".into(),
        install_id: INSTALL_ID.into(),
        ..Config::default()
    };
    let repo = guard::parse("octo-user/sample-repo").unwrap();
    let err =
        bootstrap::up_with_progress(&deps, &cfg, &repo, None, None, None, &|_| {}).unwrap_err();
    // The fake link fails on purpose. Every step before it ran, so the
    // version check passed and the install pinned the nightly.
    assert!(err.to_string().starts_with("step link failed:"), "{err}");
    let install = &boat.exec_commands()[0];
    assert!(
        install.contains(&format!("T3CODE_VERSION='{nightly}' sh")),
        "{install}"
    );
}
