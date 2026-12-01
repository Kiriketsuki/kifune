//! Guard tests: the spec rule "Only allowed owners reach boat", the URL
//! forms, and hostile names that must never reach a remote shell.

use kifune::Error;
use kifune::guard::{RepoRef, check, parse};

fn allowed() -> Vec<String> {
    vec!["octo-user".to_string()]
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
        ("other-user/other-repo", "other-user"),
        ("https://github.com/someone-else/x.git", "someone-else"),
        ("git@github.com:other-user/thing.git", "other-user"),
    ];
    for (input, owner) in cases {
        let r = parse(input).unwrap();
        let m = guard_message(check(&r, &allowed()));
        let want = format!("repo owner {owner:?} is not allowed. Allowed owners: octo-user");
        assert_eq!(m, want, "input: {input}");
    }
}

#[test]
fn refusal_exit_code_is_two() {
    let r = parse("other-user/other-repo").unwrap();
    assert_eq!(check(&r, &allowed()).unwrap_err().exit_code(), 2);
}

/// Scenario Outline: Owner match ignores case and URL form.
#[test]
fn owner_match_ignores_case_and_url_form() {
    let cases = [
        "Octo-User/sample-repo",
        "https://github.com/OCTO-USER/sample-repo.git",
        "git@github.com:octo-user/sample-repo.git",
    ];
    for input in cases {
        let r = parse(input).unwrap();
        assert!(r.name == "sample-repo", "input: {input}");
        check(&r, &allowed()).unwrap();
    }
}

#[test]
fn accepted_forms_parse_to_the_same_repo() {
    let cases = [
        "octo-user/sample-repo",
        "  octo-user/sample-repo\n",
        "octo-user/sample-repo.git",
        "octo-user/sample-repo/",
        "https://github.com/octo-user/sample-repo",
        "https://github.com/octo-user/sample-repo/",
        "https://github.com/octo-user/sample-repo.git",
        "HTTPS://GitHub.com/octo-user/sample-repo",
        "git@github.com:octo-user/sample-repo.git",
        "git@github.com:octo-user/sample-repo",
        "ssh://git@github.com/octo-user/sample-repo.git",
    ];
    for input in cases {
        assert_eq!(
            parse(input).unwrap(),
            repo("octo-user", "sample-repo"),
            "input: {input:?}"
        );
    }
}

#[test]
fn check_ignores_case_in_the_allowed_list() {
    let list = vec!["OCTO-USER".to_string(), "other".to_string()];
    check(&repo("Octo-User", "x"), &list).unwrap();
    let m = guard_message(check(&repo("nope", "x"), &list));
    assert!(m.ends_with("Allowed owners: OCTO-USER, other"), "{m}");
}

#[test]
fn foreign_hosts_and_bad_shapes_are_refused() {
    let cases = [
        "gitlab.com/octo-user/x",
        "https://gitlab.com/octo-user/x",
        "http://github.com/octo-user/x",
        "https://github.com.evil.com/octo-user/x",
        "git@gitlab.com:octo-user/x.git",
        "ssh://git@evil.com/octo-user/x.git",
        "https://github.com/octo-user/x/tree/main",
        "octo-user",
        "octo-user/",
        "/sample-repo",
        "octo-user/.git",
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
    let long = format!("octo-user/{}", "a".repeat(101));
    let cases = [
        "octo-user/x;rm -rf ~",
        "octo-user/$(id)",
        "octo-user/`id`",
        "octo-user/a b",
        "octo-user/a\nb",
        "octo-user/..",
        "octo-user/.",
        "octo-user/-x",
        "-x/sample-repo",
        "octo-user/x'y",
        "octo-user/x|y",
        "octo-user/ü",
        long.as_str(),
    ];
    for input in cases {
        let m = guard_message(parse(input));
        assert!(!m.contains('\n'), "the message escapes control chars: {m}");
    }
}
