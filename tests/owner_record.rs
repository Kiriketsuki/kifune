//! The record of confirmed explicit owners (#62). An owner that leaves
//! `explicit_owners` through `--config-set`, a `KIFUNE_*` variable or a
//! file edit stays gated until the user confirms at a terminal with
//! `kifune approve --owners`. Every test uses a temp dir and fake owners.

mod config_support;

use config_support::{TempDir, env_of};
use kifune::Error;
use kifune::commands::approve::{Terminal, confirm_owners_with};
use kifune::config::{self, CONFIG_FILE, Config};
use kifune::grant;
use kifune::guard;
use kifune::owners;
use kifune::state::Store;

/// A file with `example-org` in `explicit_owners`.
const EXPLICIT_FILE: &str = r#"{
  "version": 2,
  "allowed_owners": ["octo-user"],
  "github_user": "octo-user",
  "explicit_owners": [{"owner": "example-org", "github_user": "example-user"}]
}"#;

/// The same file after an edit that moves `example-org` to
/// `allowed_owners`.
const MOVED_FILE: &str = r#"{
  "version": 2,
  "allowed_owners": ["octo-user", "example-org"],
  "github_user": "octo-user"
}"#;

const NOW: u64 = 1_800_000_000;

struct Rig {
    config: TempDir,
    data: TempDir,
}

impl Rig {
    fn new(file: &str) -> Rig {
        let config = TempDir::new("own-cfg");
        config.write(CONFIG_FILE, file);
        Rig {
            config,
            data: TempDir::new("own-data"),
        }
    }

    fn store(&self) -> Store {
        Store::open(self.data.path())
    }

    fn resolve(&self, env: &[(&str, &str)], flags: &[&str]) -> Config {
        let flags: Vec<String> = flags.iter().map(|s| s.to_string()).collect();
        config::resolve_in(self.config.path(), &env_of(env), &flags)
            .unwrap()
            .config
    }

    /// Runs the check for one repo, as `up` and `boat_up` do.
    fn authorize(&self, cfg: &Config, repo: &str) -> kifune::Result<()> {
        let r = guard::parse(repo).unwrap();
        grant::authorize(&r, cfg, Some("please run the tests"), &self.store(), NOW).map(|_| ())
    }

    fn recorded(&self) -> Vec<String> {
        owners::load(&self.store())
            .unwrap()
            .expect("a record")
            .explicit_owners
    }
}

fn assert_owner_refused(res: kifune::Result<()>) {
    let err = res.unwrap_err();
    match &err {
        Error::Guard(m) => assert_eq!(m, &owners::owner_left_refusal("example-org")),
        other => panic!("want a guard error, got {other:?}"),
    }
    assert!(err.to_string().contains("kifune approve --owners"), "{err}");
    assert_eq!(err.exit_code(), 2);
}

#[test]
fn config_set_cannot_move_an_explicit_owner_to_allowed_owners() {
    let rig = Rig::new(EXPLICIT_FILE);
    let moved = rig.resolve(
        &[],
        &["explicit_owners=", "allowed_owners=octo-user,example-org"],
    );
    assert!(moved.explicit_owners.is_empty());
    // No record yet: the seed comes from the file, not from the flags.
    assert_owner_refused(rig.authorize(&moved, "example-org/sample-repo"));
    assert_eq!(rig.recorded(), ["example-org"]);
    // The record now exists, and the same run still refuses.
    assert_owner_refused(rig.authorize(&moved, "example-org/sample-repo"));
    // Other owners are not affected.
    rig.authorize(&moved, "octo-user/sample-repo").unwrap();
}

#[test]
fn an_env_variable_cannot_move_an_explicit_owner() {
    let rig = Rig::new(EXPLICIT_FILE);
    // A blank variable counts as unset, so the variable replaces the list
    // with another owner to drop example-org.
    let moved = rig.resolve(
        &[
            ("KIFUNE_EXPLICIT_OWNERS", "other-org:example-user"),
            ("KIFUNE_ALLOWED_OWNERS", "octo-user,example-org"),
        ],
        &[],
    );
    assert_owner_refused(rig.authorize(&moved, "example-org/sample-repo"));
    assert_eq!(rig.recorded(), ["example-org", "other-org"]);
}

#[test]
fn a_file_edit_cannot_move_a_recorded_explicit_owner() {
    let rig = Rig::new(EXPLICIT_FILE);
    let before = rig.resolve(&[], &[]);
    // The first run records example-org. It has no grant, so it refuses
    // for that reason, not for the owner list.
    let err = rig
        .authorize(&before, "example-org/sample-repo")
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        Error::Guard(grant::no_grant_refusal("example-org/sample-repo")).to_string()
    );
    assert_eq!(rig.recorded(), ["example-org"]);
    rig.config.write(CONFIG_FILE, MOVED_FILE);
    let after = rig.resolve(&[], &[]);
    assert_owner_refused(rig.authorize(&after, "Example-Org/sample-repo"));
}

/// The same file with `example-org` in no owner list at all.
const DROPPED_FILE: &str = r#"{
  "version": 2,
  "allowed_owners": ["octo-user"],
  "github_user": "octo-user"
}"#;

#[test]
fn an_owner_grant_lets_every_repo_of_the_owner_start_until_the_owner_leaves() {
    let rig = Rig::new(EXPLICIT_FILE);
    let cfg = rig.resolve(&[], &[]);
    grant::add_owner(&rig.store(), "example-org", NOW - 60, 30 * 86_400).unwrap();
    rig.authorize(&cfg, "example-org/sample-repo").unwrap();
    rig.authorize(&cfg, "Example-Org/other-repo").unwrap();
    // The owner grant does not lift the explicit reason.
    let r = guard::parse("example-org/sample-repo").unwrap();
    assert!(grant::authorize(&r, &cfg, None, &rig.store(), NOW).is_err());

    // The owner leaves explicit_owners and moves to allowed_owners with no
    // confirm: kifune refuses it, grant or not.
    rig.config.write(CONFIG_FILE, MOVED_FILE);
    let moved = rig.resolve(&[], &[]);
    assert_owner_refused(rig.authorize(&moved, "example-org/sample-repo"));

    // The owner leaves every list: kifune still refuses it.
    rig.config.write(CONFIG_FILE, DROPPED_FILE);
    let dropped = rig.resolve(&[], &[]);
    assert_owner_refused(rig.authorize(&dropped, "example-org/sample-repo"));

    // After the user confirms at the terminal, the owner grant still does
    // not count: the guard refuses an owner in no list.
    owners::confirm(&rig.store(), &dropped, &["example-org".to_string()]).unwrap();
    let err = rig
        .authorize(&dropped, "example-org/sample-repo")
        .unwrap_err();
    assert!(matches!(err, Error::Guard(_)), "{err:?}");
    assert!(!err.to_string().contains("--owners"), "{err}");
}

#[test]
fn an_owner_grant_for_one_owner_does_not_open_another() {
    let rig = Rig::new(EXPLICIT_FILE);
    let cfg = rig.resolve(
        &[],
        &["explicit_owners=example-org:example-user,other-org:example-user"],
    );
    grant::add_owner(&rig.store(), "example-org", NOW - 60, 86_400).unwrap();
    rig.authorize(&cfg, "example-org/sample-repo").unwrap();
    let err = rig.authorize(&cfg, "other-org/sample-repo").unwrap_err();
    assert_eq!(
        err.to_string(),
        Error::Guard(grant::no_grant_refusal("other-org/sample-repo")).to_string()
    );
}

#[test]
fn a_new_explicit_owner_joins_the_record_with_no_confirm() {
    let rig = Rig::new(MOVED_FILE);
    let cfg = rig.resolve(&[], &[]);
    rig.authorize(&cfg, "octo-user/sample-repo").unwrap();
    assert!(rig.recorded().is_empty());
    let narrowed = rig.resolve(&[], &["explicit_owners=New-Org:example-user"]);
    rig.authorize(&narrowed, "octo-user/sample-repo").unwrap();
    assert_eq!(rig.recorded(), ["new-org"]);
}

#[test]
fn a_corrupt_record_refuses_every_repo() {
    let rig = Rig::new(MOVED_FILE);
    std::fs::write(owners::path(&rig.store()), "not json").unwrap();
    let cfg = rig.resolve(&[], &[]);
    let err = rig.authorize(&cfg, "octo-user/sample-repo").unwrap_err();
    assert!(err.to_string().contains("owners.json"), "{err}");
}

/// Answers each question with the next line and keeps the prompts.
struct Scripted {
    answers: Vec<String>,
    prompts: Vec<String>,
}

impl Terminal for Scripted {
    fn ask(&mut self, prompt: &str) -> kifune::Result<String> {
        self.prompts.push(prompt.to_string());
        Ok(self.answers.remove(0))
    }
}

fn typed(answers: &[&str]) -> Scripted {
    Scripted {
        answers: answers.iter().map(|s| s.to_string()).collect(),
        prompts: Vec::new(),
    }
}

/// A rig whose record names example-org, and the moved config.
fn moved_rig() -> (Rig, Config) {
    let rig = Rig::new(EXPLICIT_FILE);
    let _ = rig.authorize(&rig.resolve(&[], &[]), "example-org/sample-repo");
    rig.config.write(CONFIG_FILE, MOVED_FILE);
    let cfg = rig.resolve(&[], &[]);
    (rig, cfg)
}

/// The review case for #95: an owner that the user confirmed out of
/// `explicit_owners` and that an agent then adds back must not reuse a
/// grant from before the confirm.
#[test]
fn a_confirmed_owner_removal_deletes_the_owner_grants() {
    let rig = Rig::new(EXPLICIT_FILE);
    let cfg = rig.resolve(&[], &[]);
    let store = rig.store();
    grant::add_owner(&store, "example-org", NOW - 60, 30 * 86_400).unwrap();
    let r = guard::parse("example-org/sample-repo").unwrap();
    grant::add(&store, &r, NOW - 60, 3600).unwrap();
    let other = guard::parse("example-org2/sample-repo").unwrap();
    let kept = grant::add(&store, &other, NOW - 60, 3600).unwrap();
    rig.authorize(&cfg, "example-org/sample-repo").unwrap();

    rig.config.write(CONFIG_FILE, DROPPED_FILE);
    let dropped = rig.resolve(&[], &[]);
    let mut term = typed(&["example-org"]);
    let (confirmed, revoked) = confirm_owners_with(&mut term, &store, &dropped).unwrap();
    assert_eq!(confirmed, ["example-org"]);
    assert_eq!(revoked, 2);
    // Only the grants of the confirmed owner go, not those of example-org2.
    assert_eq!(grant::load(&store).unwrap().grants, vec![kept]);

    // An agent adds the owner back for one run. No old grant counts.
    let back = rig.resolve(&[], &["explicit_owners=example-org:example-user"]);
    let err = rig.authorize(&back, "example-org/sample-repo").unwrap_err();
    assert_eq!(
        err.to_string(),
        Error::Guard(grant::no_grant_refusal("example-org/sample-repo")).to_string()
    );
}

/// A failed grant delete must keep the owner in the record, so the next
/// `kifune approve --owners` asks again and deletes the grants then.
#[test]
fn a_failed_grant_delete_keeps_the_owner_to_confirm() {
    let (rig, cfg) = moved_rig();
    let store = rig.store();
    std::fs::write(grant::path(&store), "not json").unwrap();
    let mut term = typed(&["example-org"]);
    assert!(confirm_owners_with(&mut term, &store, &cfg).is_err());
    assert_eq!(owners::removed(&store, &cfg).unwrap(), ["example-org"]);
    assert_eq!(rig.recorded(), ["example-org"]);
}

#[test]
fn the_typed_owner_name_confirms_the_change() {
    let (rig, cfg) = moved_rig();
    let mut term = typed(&["Example-Org"]);
    let (confirmed, revoked) = confirm_owners_with(&mut term, &rig.store(), &cfg).unwrap();
    assert_eq!(confirmed, ["example-org"]);
    assert_eq!(revoked, 0);
    assert_eq!(term.prompts.len(), 1);
    assert!(
        term.prompts[0].contains("example-org"),
        "{}",
        term.prompts[0]
    );
    assert!(rig.recorded().is_empty());
    rig.authorize(&cfg, "example-org/sample-repo").unwrap();
}

#[test]
fn a_wrong_answer_keeps_the_record() {
    for answer in ["", "y", "yes", "other-org"] {
        let (rig, cfg) = moved_rig();
        let mut term = typed(&[answer]);
        let err = confirm_owners_with(&mut term, &rig.store(), &cfg).unwrap_err();
        assert!(matches!(err, Error::Guard(_)), "{err:?}");
        assert_eq!(rig.recorded(), ["example-org"]);
        assert_owner_refused(rig.authorize(&cfg, "example-org/sample-repo"));
    }
}

#[test]
fn each_removed_owner_needs_its_own_answer() {
    let rig = Rig::new(
        r#"{
  "version": 2,
  "allowed_owners": ["octo-user"],
  "github_user": "octo-user",
  "explicit_owners": [
    {"owner": "example-org", "github_user": "example-user"},
    {"owner": "sample-org", "github_user": "example-user"}
  ]
}"#,
    );
    let _ = rig.authorize(&rig.resolve(&[], &[]), "octo-user/sample-repo");
    assert_eq!(rig.recorded(), ["example-org", "sample-org"]);
    rig.config.write(CONFIG_FILE, MOVED_FILE);
    let cfg = rig.resolve(&[], &[]);
    let mut term = typed(&["example-org", "example-org"]);
    assert!(confirm_owners_with(&mut term, &rig.store(), &cfg).is_err());
    assert_eq!(rig.recorded(), ["example-org", "sample-org"]);
    let mut term = typed(&["example-org", "sample-org"]);
    confirm_owners_with(&mut term, &rig.store(), &cfg).unwrap();
    assert!(rig.recorded().is_empty());
}

#[test]
fn nothing_removed_asks_nothing() {
    let rig = Rig::new(EXPLICIT_FILE);
    let cfg = rig.resolve(&[], &[]);
    let mut term = typed(&[]);
    assert!(
        confirm_owners_with(&mut term, &rig.store(), &cfg)
            .unwrap()
            .0
            .is_empty()
    );
    assert!(term.prompts.is_empty());
    assert_eq!(rig.recorded(), ["example-org"]);
}

/// Runs the real binary with a temp home and no terminal.
fn spawn_owners(home: &TempDir) -> std::process::Output {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") || n.starts_with("XDG_") {
            cmd.env_remove(&name);
        }
    }
    cmd.env("KIFUNE_HOME", home.path())
        .args(["approve", "--owners"])
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// The threat case: an agent runs the confirm with no terminal.
#[test]
fn the_binary_refuses_a_confirm_without_a_terminal() {
    let home = TempDir::new("own-bin");
    home.write(CONFIG_FILE, EXPLICIT_FILE);
    // Nothing removed: no terminal needed, and the record is written.
    let out = spawn_owners(&home);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    home.write(CONFIG_FILE, MOVED_FILE);
    let out = spawn_owners(&home);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("terminal"), "{err}");
    let store = Store::open(home.path());
    assert_eq!(
        owners::load(&store).unwrap().unwrap().explicit_owners,
        ["example-org"]
    );
}

/// Runs the real binary with a temp home, no terminal and `args`.
fn spawn_kifune(home: &TempDir, args: &[&str]) -> std::process::Output {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") || n.starts_with("XDG_") {
            cmd.env_remove(&name);
        }
    }
    cmd.env("KIFUNE_HOME", home.path())
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// The command from the issue, through the real binary: it moves the
/// owner for one run and must still refuse, before any key read or
/// network call.
#[test]
fn the_binary_refuses_the_one_run_owner_move() {
    let home = TempDir::new("own-up");
    home.write(CONFIG_FILE, EXPLICIT_FILE);
    let out = spawn_kifune(
        &home,
        &[
            "--config-set",
            "explicit_owners=",
            "--config-set",
            "allowed_owners=octo-user,example-org",
            "up",
            "--repo",
            "example-org/sample-repo",
        ],
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("kifune approve --owners"), "{err}");
    let store = Store::open(home.path());
    assert_eq!(
        owners::load(&store).unwrap().unwrap().explicit_owners,
        ["example-org"]
    );
}

/// Any command that loads the config writes the record. So a file edit
/// after that first command, but before the first `up`, still refuses.
#[test]
fn the_first_config_load_writes_the_record_before_any_up() {
    let home = TempDir::new("own-load");
    home.write(CONFIG_FILE, EXPLICIT_FILE);
    // `approve` loads the config, then refuses for want of a terminal.
    let out = spawn_kifune(&home, &["approve", "example-org/sample-repo"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let store = Store::open(home.path());
    assert_eq!(
        owners::load(&store).unwrap().unwrap().explicit_owners,
        ["example-org"]
    );
    home.write(CONFIG_FILE, MOVED_FILE);
    let out = spawn_kifune(&home, &["up", "--repo", "example-org/sample-repo"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("kifune approve --owners"), "{err}");
}

#[test]
fn a_record_of_an_unknown_version_refuses_every_repo() {
    let rig = Rig::new(MOVED_FILE);
    std::fs::write(
        owners::path(&rig.store()),
        r#"{"version": 2, "explicit_owners": []}"#,
    )
    .unwrap();
    let cfg = rig.resolve(&[], &[]);
    let err = rig.authorize(&cfg, "octo-user/sample-repo").unwrap_err();
    assert!(err.to_string().contains("version 2"), "{err}");
}

#[test]
fn a_record_entry_in_upper_case_still_matches() {
    let rig = Rig::new(MOVED_FILE);
    std::fs::write(
        owners::path(&rig.store()),
        r#"{"version": 1, "explicit_owners": ["Example-Org"]}"#,
    )
    .unwrap();
    let cfg = rig.resolve(&[], &[]);
    assert_owner_refused(rig.authorize(&cfg, "example-org/sample-repo"));
    assert_eq!(rig.recorded(), ["example-org"]);
}

/// A read error, not a parse error: the record path is a directory.
#[test]
fn an_unreadable_record_refuses_every_repo() {
    let rig = Rig::new(MOVED_FILE);
    std::fs::create_dir_all(owners::path(&rig.store())).unwrap();
    let cfg = rig.resolve(&[], &[]);
    assert!(rig.authorize(&cfg, "octo-user/sample-repo").is_err());
    assert!(owners::load(&rig.store()).is_err());
}

#[cfg(unix)]
#[test]
fn the_record_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new(EXPLICIT_FILE);
    let _ = rig.authorize(&rig.resolve(&[], &[]), "octo-user/sample-repo");
    let mode = std::fs::metadata(owners::path(&rig.store()))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}
