//! Guard tests for `explicit_owners`: the reason rule, the mapped account,
//! and gh sign-in forced off.

use kifune::Error;
use kifune::config::{Config, ExplicitOwner};
use kifune::guard::{
    Access, authorize, clean_reason, explicit_refusal, parse, weak_reason_refusal,
};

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
    let invisible = [
        "\u{200B}".repeat(10),
        "\u{FEFF}".repeat(10),
        "\u{2800}".repeat(10),
        "\u{3164}".repeat(10),
        "\u{200B}\u{2060}\u{00AD}\u{202E}\u{E0041}\u{115F}\u{FFA0}\u{034F}".repeat(3),
        "\u{1b}[31m\u{1b}[0m\u{7}\u{0}".to_string(),
    ];
    let mut cases: Vec<Option<&str>> = vec![None, Some(""), Some("   "), Some("\n\t")];
    cases.extend(invisible.iter().map(|s| Some(s.as_str())));
    for reason in cases {
        match authorize(&r, &cfg(), reason) {
            Err(Error::Guard(m)) => assert_eq!(m, explicit_refusal("example-org")),
            other => panic!("{reason:?}: want a guard error, got {other:?}"),
        }
    }
}

#[test]
fn explicit_owner_needs_eight_visible_characters_and_a_letter_or_digit() {
    let r = parse("example-org/sample-repo").unwrap();
    let padded = format!("run{}", "\u{200B}".repeat(20));
    for reason in [".", "........", "!!!!!!!!!!", "run it", padded.as_str()] {
        match authorize(&r, &cfg(), Some(reason)) {
            Err(Error::Guard(m)) => assert_eq!(m, weak_reason_refusal("example-org")),
            other => panic!("{reason:?}: want a guard error, got {other:?}"),
        }
    }
    let ok = authorize(&r, &cfg(), Some("run \u{200B}the\u{1b}[31m tests")).unwrap();
    assert_eq!(ok.reason(), Some("run the tests"));
}

#[test]
fn clean_reason_strips_escapes_and_format_characters() {
    assert_eq!(
        clean_reason("  \u{1b}]0;title\u{7}run\u{1b}[1;31m it\u{200D} now\r\n"),
        "run it now"
    );
}

#[test]
fn clean_reason_drops_separators_and_variation_selectors() {
    assert_eq!(
        clean_reason("run\u{2028} it\u{2029} no\u{FE0F}w\u{E0100}\u{034F}"),
        "run it now"
    );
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
