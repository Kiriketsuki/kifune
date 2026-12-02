//! `kifune approve` through a scripted terminal. The real terminal is
//! never opened here: a test child can inherit the console and hang.

use kifune::Error;
use kifune::commands::approve::{Terminal, approve_with};
use kifune::config::{Config, ExplicitOwner};
use kifune::grant;
use kifune::guard;
use kifune::state::Store;

/// Answers every question with one fixed line and keeps the prompts.
struct Scripted {
    answer: String,
    prompts: Vec<String>,
}

impl Terminal for Scripted {
    fn ask(&mut self, prompt: &str) -> kifune::Result<String> {
        self.prompts.push(prompt.to_string());
        Ok(self.answer.clone())
    }
}

fn typed(answer: &str) -> Scripted {
    Scripted {
        answer: answer.into(),
        prompts: Vec::new(),
    }
}

fn cfg() -> Config {
    Config {
        allowed_owners: vec!["octo-user".into()],
        explicit_owners: vec![ExplicitOwner {
            owner: "example-org".into(),
            github_user: "example-user".into(),
        }],
        ..Config::default()
    }
}

struct Dir(std::path::PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!(
            "kifune-approve-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }

    fn store(&self) -> Store {
        Store::open(&self.0)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NOW: u64 = 1_800_000_000;

#[test]
fn typed_name_saves_a_grant() {
    let dir = Dir::new("ok");
    let mut term = typed("Example-Org/sample-repo");
    let g = approve_with(
        &mut term,
        &dir.store(),
        &cfg(),
        "example-org/sample-repo",
        1800,
        NOW,
    )
    .unwrap();
    assert_eq!(g.repo, "example-org/sample-repo");
    assert_eq!(g.expires_at, NOW + 1800);
    assert_eq!(term.prompts.len(), 1);
    assert!(
        term.prompts[0].contains("for 30 min"),
        "{}",
        term.prompts[0]
    );
    let saved = grant::load(&dir.store()).unwrap();
    let repo = guard::parse("example-org/sample-repo").unwrap();
    assert_eq!(grant::live(&saved, &repo, NOW + 10), Some(&g));
}

#[test]
fn a_wrong_answer_saves_nothing() {
    for answer in ["", "y", "yes", "example-org/other-repo"] {
        let dir = Dir::new("no");
        let mut term = typed(answer);
        let err = approve_with(
            &mut term,
            &dir.store(),
            &cfg(),
            "example-org/sample-repo",
            1800,
            NOW,
        )
        .unwrap_err();
        assert!(matches!(err, Error::Guard(_)), "{err:?}");
        assert!(grant::load(&dir.store()).unwrap().grants.is_empty());
    }
}

#[test]
fn only_an_explicit_owner_takes_a_grant_and_nothing_is_asked_otherwise() {
    for repo in [
        "octo-user/sample-repo",
        "other-user/sample-repo",
        "not a repo",
    ] {
        let dir = Dir::new("owner");
        let mut term = typed(repo);
        assert!(approve_with(&mut term, &dir.store(), &cfg(), repo, 1800, NOW).is_err());
        assert!(term.prompts.is_empty(), "{repo}");
        assert!(grant::load(&dir.store()).unwrap().grants.is_empty());
    }
}

#[test]
fn the_prompt_shows_the_exact_ttl() {
    use kifune::commands::approve::duration;
    assert_eq!(duration(119), "1 min 59 s");
    assert_eq!(duration(1800), "30 min");
    assert_eq!(duration(7290), "2 h 1 min 30 s");
    let dir = Dir::new("ttl");
    let mut term = typed("nope");
    let _ = approve_with(
        &mut term,
        &dir.store(),
        &cfg(),
        "example-org/sample-repo",
        119,
        NOW,
    );
    assert!(
        term.prompts[0].contains("for 1 min 59 s,"),
        "{}",
        term.prompts[0]
    );
}

/// Runs the real binary with a temp home and the given stdin. It removes
/// every inherited kifune, boat and XDG variable.
fn spawn_approve(
    dir: &Dir,
    stdin: std::process::Stdio,
    input: Option<&str>,
) -> std::process::Output {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let config = r#"{"allowed_owners":["octo-user"],"github_user":"octo-user","explicit_owners":[{"owner":"example-org","github_user":"example-user"}]}"#;
    std::fs::write(dir.0.join("config.json"), config).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") || n.starts_with("XDG_") {
            cmd.env_remove(&name);
        }
    }
    let mut child = cmd
        .env("KIFUNE_HOME", &dir.0)
        .args(["approve", "example-org/sample-repo"])
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(text) = input {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}

/// The threat case: an agent runs `kifune approve` with no terminal, or
/// pipes the answer in. Both refuse at once and save no grant.
#[test]
fn the_binary_refuses_without_a_terminal_and_saves_no_grant() {
    use std::process::Stdio;
    for (stdin, input) in [
        (Stdio::null(), None),
        (Stdio::piped(), Some("example-org/sample-repo\n")),
    ] {
        let dir = Dir::new("spawn");
        let out = spawn_approve(&dir, stdin, input);
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{err}");
        assert!(err.contains("needs an interactive terminal"), "{err}");
        assert!(!grant::path(&dir.store()).exists());
    }
}

/// Saves three grants: two live ones and one that expired.
fn three_grants(dir: &Dir) -> (grant::Grant, grant::Grant) {
    let store = dir.store();
    let a = guard::parse("example-org/sample-repo").unwrap();
    let b = guard::parse("example-org/other-repo").unwrap();
    let live_a = grant::add(&store, &a, NOW, 1800).unwrap();
    let live_b = grant::add(&store, &b, NOW, 3600).unwrap();
    // `add` drops grants that expired at its own `now`, so the expired
    // grant goes in last, with an older `now`.
    grant::add(&store, &a, NOW - 3600, 600).unwrap();
    assert_eq!(grant::load(&store).unwrap().grants.len(), 3);
    (live_a, live_b)
}

#[test]
fn list_shows_only_live_grants_with_the_time_left() {
    use kifune::commands::approve::list_lines;
    let dir = Dir::new("list");
    assert_eq!(
        list_lines(&grant::load(&dir.store()).unwrap(), NOW),
        ["no live approval grants"]
    );
    let (a, b) = three_grants(&dir);
    let all = grant::load(&dir.store()).unwrap();
    let lines = list_lines(&all, NOW + 30);
    assert_eq!(
        lines,
        [
            format!("example-org/other-repo  grant {}  59 min 30 s left", b.id),
            format!("example-org/sample-repo  grant {}  29 min 30 s left", a.id),
        ]
    );
    assert_eq!(list_lines(&all, NOW + 3600), ["no live approval grants"]);
}

#[test]
fn revoke_by_repo_removes_every_grant_for_that_repo() {
    let dir = Dir::new("rev-repo");
    let (_, b) = three_grants(&dir);
    let target = grant::parse_revoke("Example-Org/Sample-Repo").unwrap();
    let removed = grant::revoke(&dir.store(), &target, NOW).unwrap();
    assert_eq!(removed.len(), 2, "{removed:?}");
    assert_eq!(grant::load(&dir.store()).unwrap().grants, vec![b]);
    let repo = guard::parse("example-org/sample-repo").unwrap();
    assert!(grant::live(&grant::load(&dir.store()).unwrap(), &repo, NOW).is_none());
}

#[test]
fn revoke_by_id_removes_one_grant() {
    let dir = Dir::new("rev-id");
    let (a, b) = three_grants(&dir);
    let target = grant::parse_revoke(&a.id.to_ascii_uppercase()).unwrap();
    let removed = grant::revoke(&dir.store(), &target, NOW).unwrap();
    assert_eq!(removed, vec![a]);
    // The same write also drops the expired grant.
    assert_eq!(grant::load(&dir.store()).unwrap().grants, vec![b]);
}

#[test]
fn revoke_all_empties_the_file_and_a_miss_removes_nothing() {
    let dir = Dir::new("rev-all");
    three_grants(&dir);
    let miss = grant::parse_revoke("example-org/no-such-repo").unwrap();
    assert!(grant::revoke(&dir.store(), &miss, NOW).unwrap().is_empty());
    assert_eq!(grant::load(&dir.store()).unwrap().grants.len(), 2);
    let all = grant::parse_revoke("all").unwrap();
    assert_eq!(grant::revoke(&dir.store(), &all, NOW).unwrap().len(), 2);
    assert!(grant::load(&dir.store()).unwrap().grants.is_empty());
}

#[test]
fn revoke_target_must_be_a_repo_an_id_or_all() {
    for bad in [
        "",
        "ALLL",
        "sample-repo",
        "0011",
        "zz112233aabbccdd",
        "a/b/c",
    ] {
        let err = grant::parse_revoke(bad).unwrap_err();
        assert!(matches!(err, Error::Usage(_)), "{bad:?}: {err:?}");
    }
    assert_eq!(grant::parse_revoke("ALL").unwrap(), grant::Revoke::All);
}

#[test]
fn a_corrupt_grants_file_fails_a_revoke_and_keeps_the_file() {
    let dir = Dir::new("rev-bad");
    std::fs::write(grant::path(&dir.store()), "not json").unwrap();
    assert!(grant::revoke(&dir.store(), &grant::Revoke::All, NOW).is_err());
    assert_eq!(
        std::fs::read_to_string(grant::path(&dir.store())).unwrap(),
        "not json"
    );
}

/// Runs the real binary with no terminal: list and revoke need none.
fn spawn_kifune(dir: &Dir, args: &[&str]) -> std::process::Output {
    use std::process::{Command, Stdio};
    let config = r#"{"allowed_owners":["octo-user"],"github_user":"octo-user","explicit_owners":[{"owner":"example-org","github_user":"example-user"}]}"#;
    std::fs::write(dir.0.join("config.json"), config).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") || n.starts_with("XDG_") {
            cmd.env_remove(&name);
        }
    }
    cmd.env("KIFUNE_HOME", &dir.0)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn the_binary_lists_and_revokes_with_no_terminal() {
    let dir = Dir::new("bin-list");
    let store = dir.store();
    let repo = guard::parse("example-org/sample-repo").unwrap();
    let g = grant::add(&store, &repo, grant::now().unwrap(), 1800).unwrap();

    let out = spawn_kifune(&dir, &["approve", "--list"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(text.contains("example-org/sample-repo"), "{text}");
    assert!(text.contains(&g.id), "{text}");

    let out = spawn_kifune(&dir, &["approve", "--revoke", "example-org/sample-repo"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(text.contains("revoked 1 grant"), "{text}");
    assert!(grant::load(&store).unwrap().grants.is_empty());

    let out = spawn_kifune(&dir, &["approve", "--list"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("no live approval grants"), "{text}");
}

#[test]
fn the_owners_line_agrees_with_the_count() {
    use kifune::commands::approve::confirmed_line;
    let one = ["example-org".to_string()];
    assert_eq!(
        confirmed_line(&one),
        "confirmed: example-org no longer needs an approval"
    );
    let two = ["example-org".to_string(), "other-org".to_string()];
    assert_eq!(
        confirmed_line(&two),
        "confirmed: example-org, other-org no longer need an approval"
    );
}
