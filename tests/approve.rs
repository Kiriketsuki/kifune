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
