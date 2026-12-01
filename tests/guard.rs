//! Guard tests: the spec rule "Only allowed owners reach boat", the URL
//! forms, and hostile names that must never reach a remote shell.

use kifune::Error;
use kifune::guard::{RepoRef, check, parse};

fn allowed() -> Vec<String> {
    vec!["Kiriketsuki".to_string()]
}

fn repo(owner: &str, name: &str) -> RepoRef {
    RepoRef {
        owner: owner.into(),
        name: name.into(),
    }
}

fn guard_message(result: kifune::Result<impl std::fmt::Debug>) -> String {
    match result {
        Err(Error::Guard(m)) => m,
        other => panic!("want a guard error, got {other:?}"),
    }
}

/// Scenario Outline: Refused repo makes no boat call. The guard is the step
/// that refuses, and its message names the owner and the allowed owners.
#[test]
fn refused_repos_name_the_owner_and_the_allowed_owners() {
    let cases = [
        ("other-org/private-repo", "other-org"),
        ("https://github.com/someone-else/x.git", "someone-else"),
        (
            "git@github.com:other-org/thing.git",
            "other-org",
        ),
    ];
    for (input, owner) in cases {
        let r = parse(input).unwrap();
        let m = guard_message(check(&r, &allowed()));
        let want = format!("repo owner {owner:?} is not allowed. Allowed owners: Kiriketsuki");
        assert_eq!(m, want, "input: {input}");
    }
}

#[test]
fn refusal_exit_code_is_two() {
    let r = parse("other-org/private-repo").unwrap();
    assert_eq!(check(&r, &allowed()).unwrap_err().exit_code(), 2);
}

/// Scenario Outline: Owner match ignores case and URL form.
#[test]
fn owner_match_ignores_case_and_url_form() {
    let cases = [
        "kiriketsuki/kifune",
        "https://github.com/Kiriketsuki/kifune.git",
        "git@github.com:Kiriketsuki/kifune.git",
    ];
    for input in cases {
        let r = parse(input).unwrap();
        assert!(r.name == "kifune", "input: {input}");
        check(&r, &allowed()).unwrap();
    }
}

#[test]
fn accepted_forms_parse_to_the_same_repo() {
    let cases = [
        "Kiriketsuki/kifune",
        "  Kiriketsuki/kifune\n",
        "Kiriketsuki/kifune.git",
        "Kiriketsuki/kifune/",
        "https://github.com/Kiriketsuki/kifune",
        "https://github.com/Kiriketsuki/kifune/",
        "https://github.com/Kiriketsuki/kifune.git",
        "HTTPS://GitHub.com/Kiriketsuki/kifune",
        "git@github.com:Kiriketsuki/kifune.git",
        "git@github.com:Kiriketsuki/kifune",
        "ssh://git@github.com/Kiriketsuki/kifune.git",
    ];
    for input in cases {
        assert_eq!(
            parse(input).unwrap(),
            repo("Kiriketsuki", "kifune"),
            "input: {input:?}"
        );
    }
}

#[test]
fn check_ignores_case_in_the_allowed_list() {
    let list = vec!["KIRIKETSUKI".to_string(), "other".to_string()];
    check(&repo("kiriketsuki", "x"), &list).unwrap();
    let m = guard_message(check(&repo("nope", "x"), &list));
    assert!(m.ends_with("Allowed owners: KIRIKETSUKI, other"), "{m}");
}

#[test]
fn foreign_hosts_and_bad_shapes_are_refused() {
    let cases = [
        "gitlab.com/Kiriketsuki/x",
        "https://gitlab.com/Kiriketsuki/x",
        "http://github.com/Kiriketsuki/x",
        "https://github.com.evil.com/Kiriketsuki/x",
        "git@gitlab.com:Kiriketsuki/x.git",
        "ssh://git@evil.com/Kiriketsuki/x.git",
        "https://github.com/Kiriketsuki/x/tree/main",
        "Kiriketsuki",
        "Kiriketsuki/",
        "/kifune",
        "Kiriketsuki/.git",
        "",
        "   ",
    ];
    for input in cases {
        let r = parse(input);
        assert!(
            matches!(r, Err(Error::Guard(_))),
            "input {input:?} gave {r:?}"
        );
    }
}

/// Hostile names must fail in `parse`, before any value can reach the
/// remote shell string that clones the repo.
#[test]
fn hostile_names_are_refused() {
    let long = format!("Kiriketsuki/{}", "a".repeat(101));
    let cases = [
        "Kiriketsuki/x;rm -rf ~",
        "Kiriketsuki/$(id)",
        "Kiriketsuki/`id`",
        "Kiriketsuki/a b",
        "Kiriketsuki/a\nb",
        "Kiriketsuki/..",
        "Kiriketsuki/.",
        "Kiriketsuki/-x",
        "-x/kifune",
        "Kiriketsuki/x'y",
        "Kiriketsuki/x|y",
        "Kiriketsuki/ü",
        long.as_str(),
    ];
    for input in cases {
        let m = guard_message(parse(input));
        assert!(!m.contains('\n'), "the message escapes control chars: {m}");
    }
}
