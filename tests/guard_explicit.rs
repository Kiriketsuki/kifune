//! Guard tests for `explicit_owners`: the reason rule, the mapped account,
//! and gh sign-in forced off.

use kifune::Error;
use kifune::config::{Config, ExplicitOwner};
use kifune::guard::{Access, authorize, explicit_refusal, parse};

fn cfg() -> Config {
    Config {
        allowed_owners: vec!["octo-user".into()],
        github_user: "octo-user".into(),
        gh_signin: true,
        explicit_owners: vec![ExplicitOwner {
            owner: "example-org".into(),
            github_user: "example-user".into(),
        }],
        ..Config::default()
    }
}

#[test]
fn explicit_owner_needs_a_reason_that_is_not_blank() {
    let r = parse("example-org/sample-repo").unwrap();
    for reason in [None, Some(""), Some("   "), Some("\n\t")] {
        match authorize(&r, &cfg(), reason) {
            Err(Error::Guard(m)) => assert_eq!(m, explicit_refusal("example-org")),
            other => panic!("{reason:?}: want a guard error, got {other:?}"),
        }
    }
}

#[test]
fn refusal_names_the_owner_and_the_explicit_request() {
    let m = explicit_refusal("example-org");
    assert!(m.contains("\"example-org\""), "{m}");
    assert!(m.contains("needs an explicit request"), "{m}");
    assert!(
        m.contains("--explicit") && m.contains("explicit_reason"),
        "{m}"
    );
}

#[test]
fn explicit_owner_with_a_reason_maps_the_account_and_turns_signin_off() {
    let r = parse("https://github.com/Example-Org/sample-repo").unwrap();
    let access = authorize(&r, &cfg(), Some(" run it on boat ")).unwrap();
    assert_eq!(
        access,
        Access::Explicit {
            github_user: "example-user".into(),
            reason: "run it on boat".into(),
        }
    );
    let eff = access.effective(&cfg());
    assert_eq!(eff.github_user, "example-user");
    assert!(!eff.gh_signin);
    assert_eq!(eff.allowed_owners, cfg().allowed_owners);
}

#[test]
fn allowed_owner_ignores_the_reason() {
    let r = parse("octo-user/sample-repo").unwrap();
    for reason in [None, Some("run it")] {
        let access = authorize(&r, &cfg(), reason).unwrap();
        assert_eq!(access, Access::Allowed);
        assert_eq!(access.effective(&cfg()), cfg());
        assert_eq!(access.reason(), None);
    }
}

#[test]
fn other_owner_is_refused_with_or_without_a_reason() {
    let r = parse("other-user/sample-repo").unwrap();
    for reason in [None, Some("run it")] {
        match authorize(&r, &cfg(), reason) {
            Err(Error::Guard(m)) => assert!(m.contains("is not allowed"), "{m}"),
            other => panic!("want a guard error, got {other:?}"),
        }
    }
}
