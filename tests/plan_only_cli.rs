//! A plan-only run must change no file. These tests point every home and
//! platform dir variable at a temp dir, put a legacy `~/.kifune` there, and
//! run the real binary with `--print-plan`. The real home stays untouched.

mod config_support;

use std::path::Path;
use std::process::{Command, Stdio};

use config_support::TempDir;

const CONFIG: &str = r#"{"version":1}"#;
const STATE: &str = r#"{"sandboxes":[]}"#;

/// Builds a command whose home, platform dirs and PATH all sit in `root`.
fn kifune(root: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") || n.starts_with("XDG_") {
            cmd.env_remove(&name);
        }
    }
    let empty_bin = root.join("bin");
    std::fs::create_dir_all(&empty_bin).unwrap();
    cmd.env("HOME", root)
        .env("USERPROFILE", root)
        .env("APPDATA", root.join("roaming"))
        .env("LOCALAPPDATA", root.join("local"))
        .env("XDG_CONFIG_HOME", root.join("xdg-config"))
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .env("PATH", &empty_bin)
        .args(args)
        .stdin(Stdio::null());
    cmd
}

fn legacy_home(tag: &str) -> TempDir {
    let home = TempDir::new(tag);
    let legacy = home.path().join(".kifune");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("config.json"), CONFIG).unwrap();
    std::fs::write(legacy.join("state.json"), STATE).unwrap();
    home
}

/// Lists every file under `dir`, relative to it, sorted.
fn files(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                out.push(path.strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Issue #3: `init --print-plan` moved the legacy state and config.
#[test]
fn print_plan_reports_the_legacy_move_and_moves_nothing() {
    let args: [&[&str]; 2] = [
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
    for args in args {
        let home = legacy_home("plan-only");
        let before = files(home.path());
        let out = kifune(home.path(), args).output().expect("kifune runs");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            files(home.path()),
            before,
            "{args:?} changed files: {stderr}"
        );
        assert!(!stderr.contains("kifune: moved "), "{args:?}: {stderr}");
        // uninstall reads the dirs without the migration, so only init
        // reports the move it would make.
        if args[0] == "init" {
            assert!(
                stderr.contains("kifune: would move config from ~/.kifune to "),
                "{args:?}: {stderr}"
            );
        }
    }
}

/// A run that is not plan-only still moves the legacy files.
#[test]
fn a_real_run_still_moves_the_legacy_files() {
    let home = legacy_home("plan-real");
    let out = kifune(home.path(), &["config", "show"])
        .output()
        .expect("kifune runs");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("kifune: moved config from ~/.kifune to "),
        "{stderr}"
    );
    assert!(!home.path().join(".kifune").join("config.json").exists());
}
