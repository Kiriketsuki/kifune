//! A run that only reports or plans must change no file. These tests point
//! every home and platform dir variable at a temp dir, put a legacy
//! `~/.kifune` or a version 1 config there, and run the real binary. The
//! real home stays untouched.

mod config_support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use config_support::TempDir;
use kifune::paths::{self, Os};

/// A version 1 config: it has no `version` key.
const V1_CONFIG: &str = r#"{"allowed_owners":["octo-user"],"github_user":"octo-user"}"#;
const STATE: &str = r#"{"version":1,"sandboxes":[]}"#;
const KEY: &str = concat!("boat", "_plancliskeyvalue1234");

/// The commands that must change no file.
const READ_ONLY: [&[&str]; 8] = [
    &["doctor"],
    &["doctor", "--json"],
    &["config", "show"],
    &["config", "show", "--json"],
    &["stats"],
    &["stats", "--json"],
    &[
        "init",
        "--print-plan",
        "--non-interactive",
        "--accept-risks",
        "--github-user",
        "octo-user",
        "--no-mcp",
    ],
    &["uninstall", "--print-plan"],
];

/// The home and platform dir variables, all inside `root`.
fn dir_vars(root: &Path) -> Vec<(&'static str, PathBuf)> {
    vec![
        ("HOME", root.to_path_buf()),
        ("USERPROFILE", root.to_path_buf()),
        ("APPDATA", root.join("roaming")),
        ("LOCALAPPDATA", root.join("local")),
        ("XDG_CONFIG_HOME", root.join("xdg-config")),
        ("XDG_DATA_HOME", root.join("xdg-data")),
    ]
}

/// Builds a command whose home, platform dirs and PATH all sit in `root`.
/// The empty `bin` dir must exist before a snapshot, so the caller makes
/// it with `prepare` first.
fn kifune(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") || n.starts_with("XDG_") {
            cmd.env_remove(&name);
        }
    }
    for (name, value) in dir_vars(root) {
        cmd.env(name, value);
    }
    cmd.env("PATH", root.join("bin"))
        .args(args)
        .stdin(Stdio::null());
    cmd
}

fn run(root: &Path, args: &[&str]) -> (Output, String) {
    let out = kifune(root, args).output().expect("kifune runs");
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    (out, stderr)
}

/// Makes a temp home with the empty `bin` dir that `kifune` puts on PATH.
fn prepare(tag: &str) -> TempDir {
    let home = TempDir::new(tag);
    std::fs::create_dir_all(home.path().join("bin")).unwrap();
    home
}

/// A home with a v1 `~/.kifune` that holds a config, state and a key.
fn legacy_home(tag: &str) -> TempDir {
    let home = prepare(tag);
    home.write(".kifune/config.json", V1_CONFIG);
    home.write(".kifune/state.json", STATE);
    home.write(".kifune/api-key", KEY);
    home
}

/// The new config dir that kifune resolves for `root` on this OS.
fn new_config_dir(root: &Path) -> PathBuf {
    let vars: BTreeMap<&str, String> = dir_vars(root)
        .into_iter()
        .map(|(k, v)| (k, v.display().to_string()))
        .collect();
    paths::resolve(Os::current(), &|name| vars.get(name).cloned())
        .unwrap()
        .config
}

/// A home with a v1 `config.json` already in the new config dir.
fn v1_in_new_dir_home(tag: &str) -> TempDir {
    let home = prepare(tag);
    let dir = new_config_dir(home.path());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), V1_CONFIG).unwrap();
    home
}

/// Maps every dir and file under `dir` to its bytes. A dir maps to `None`.
fn snapshot(dir: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(base).unwrap().display().to_string();
            if path.is_dir() {
                out.insert(rel, None);
                walk(base, &path, out);
            } else {
                out.insert(rel, Some(std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// Runs each read-only command on a fresh home and checks that the tree
/// stays byte-identical and that stderr reports no change.
fn assert_read_only(make: fn(&str) -> TempDir, tag: &str) {
    for args in READ_ONLY {
        let home = make(tag);
        let before = snapshot(home.path());
        let (_, stderr) = run(home.path(), args);
        assert_eq!(
            snapshot(home.path()),
            before,
            "{args:?} changed files: {stderr}"
        );
        assert!(!stderr.contains("kifune: moved "), "{args:?}: {stderr}");
        assert!(!stderr.contains("kifune: upgraded "), "{args:?}: {stderr}");
        assert!(!stderr.contains("kifune: removed "), "{args:?}: {stderr}");
    }
}

/// Issues #3 and #10: a read-only run moved the legacy files.
#[test]
fn read_only_runs_leave_a_legacy_home_byte_identical() {
    assert_read_only(legacy_home, "ro-legacy");
}

/// Issue #10: a read-only run upgraded a version 1 config in place.
#[test]
fn read_only_runs_leave_a_v1_config_byte_identical() {
    assert_read_only(v1_in_new_dir_home, "ro-v1");
}

/// An empty `~/.kifune` from kifune 0.1.0 also stays in a read-only run.
#[test]
fn read_only_runs_leave_an_empty_legacy_dir() {
    fn empty_legacy(tag: &str) -> TempDir {
        let home = v1_in_new_dir_home(tag);
        std::fs::create_dir_all(home.path().join(".kifune")).unwrap();
        home
    }
    assert_read_only(empty_legacy, "ro-empty");
}

/// `init --print-plan` reports the move it would make.
#[test]
fn print_plan_reports_the_legacy_move() {
    let home = legacy_home("plan-move");
    let (_, stderr) = run(home.path(), READ_ONLY[6]);
    assert!(
        stderr.contains("kifune: would move config from ~/.kifune to "),
        "{stderr}"
    );
}

/// Issue #10: doctor and config show report the legacy config as a WARN
/// line with `fix: kifune init`, and read it in place.
#[test]
fn doctor_and_config_show_warn_on_a_legacy_config() {
    let home = legacy_home("ro-warn");
    let (out, _) = run(home.path(), &["doctor"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let warn = stdout
        .lines()
        .find(|l| l.starts_with("WARN legacy config: "))
        .unwrap_or_else(|| panic!("no legacy WARN line: {stdout}"));
    assert!(
        warn.contains("the config is still in the legacy dir "),
        "{warn}"
    );
    assert!(warn.contains("is version 1"), "{warn}");
    assert!(warn.ends_with(" fix: kifune init"), "{warn}");
    // Doctor reads the legacy config in place, so it is set up.
    assert!(stdout.contains("PASS config: "), "{stdout}");

    let (out, stderr) = run(home.path(), &["config", "show"]);
    assert!(
        stderr.contains("kifune: WARN legacy config: the config is still in the legacy dir "),
        "{stderr}"
    );
    assert!(stderr.contains(" fix: kifune init"), "{stderr}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let legacy_file = home.path().join(".kifune").join("config.json");
    assert!(
        stdout.contains(&format!("file: {} (set up)", legacy_file.display())),
        "{stdout}"
    );
}

/// A command that writes still moves the legacy files, upgrades the
/// config and removes the empty legacy dir. `list` works offline up to
/// the key read, after the move and the upgrade.
#[test]
fn a_write_run_moves_upgrades_and_removes_the_empty_legacy_dir() {
    let home = prepare("ro-real");
    home.write(".kifune/config.json", V1_CONFIG);
    home.write(".kifune/state.json", STATE);
    let (_, stderr) = run(home.path(), &["list"]);
    assert!(
        stderr.contains("kifune: moved config from ~/.kifune to "),
        "{stderr}"
    );
    assert!(stderr.contains("kifune: upgraded "), "{stderr}");
    assert!(
        stderr.contains("kifune: removed the empty legacy dir ~/.kifune"),
        "{stderr}"
    );
    assert!(!home.path().join(".kifune").exists());
    let text = std::fs::read_to_string(new_config_dir(home.path()).join("config.json")).unwrap();
    assert!(text.contains("\"version\": 2"), "{text}");
}
