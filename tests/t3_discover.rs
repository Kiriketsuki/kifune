//! Tests for CLI discovery. They pass a `DiscoverEnv` by hand and never
//! change the process environment. No test here starts a process.

use std::path::{Path, PathBuf};

use kifune::Error;
use kifune::t3::{DiscoverEnv, ProcessT3, cli_candidates};

/// Makes a fresh, empty directory under the system temp directory.
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kifune-t3-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes a t3.cmd whose `:run` line points at `exe` and a script path.
fn write_cmd(dir: &Path, exe: &Path, home: Option<&Path>) -> PathBuf {
    let cmd = dir.join("t3.cmd");
    let home_line = home.map_or(String::new(), |h| {
        format!(
            "if not defined T3CODE_HOME set \"T3CODE_HOME={}\"\n",
            h.display()
        )
    });
    let text = format!(
        "@echo off\nset \"T3CODE_CLI_PATH={}\"\n{home_line}:run\n\"{}\" \"{}\" %*\n",
        cmd.display(),
        exe.display(),
        dir.join("bin.mjs").display()
    );
    std::fs::write(&cmd, text).unwrap();
    cmd
}

#[test]
fn override_wins_over_everything() {
    let env = DiscoverEnv {
        override_cli: Some(PathBuf::from("/x/t3")),
        home: Some(PathBuf::from("/home/u")),
        path: Some("/usr/bin".into()),
        ..DiscoverEnv::default()
    };
    assert_eq!(cli_candidates(&env), vec![PathBuf::from("/x/t3")]);
}

#[test]
fn windows_looks_only_for_t3_cmd() {
    let env = DiscoverEnv {
        home: Some(PathBuf::from(r"C:\Users\u")),
        windows: true,
        ..DiscoverEnv::default()
    };
    let want = PathBuf::from(r"C:\Users\u")
        .join(".t3")
        .join("bin")
        .join("t3.cmd");
    assert_eq!(cli_candidates(&env), vec![want]);
}

#[test]
fn unix_order_is_path_then_t3_bin_then_local_bin() {
    let path = std::env::join_paths(["/usr/bin", "/opt/bin"]).unwrap();
    let env = DiscoverEnv {
        home: Some(PathBuf::from("/home/u")),
        path: Some(path),
        ..DiscoverEnv::default()
    };
    let got = cli_candidates(&env);
    assert_eq!(got.len(), 4);
    assert_eq!(got[0], PathBuf::from("/usr/bin").join("t3"));
    assert_eq!(got[1], PathBuf::from("/opt/bin").join("t3"));
    assert_eq!(
        got[2],
        PathBuf::from("/home/u").join(".t3").join("bin").join("t3")
    );
    assert_eq!(
        got[3],
        PathBuf::from("/home/u")
            .join(".local")
            .join("bin")
            .join("t3")
    );
}

#[test]
fn missing_override_is_a_config_error() {
    let env = DiscoverEnv {
        override_cli: Some(PathBuf::from("/no/such/t3")),
        ..DiscoverEnv::default()
    };
    let err = ProcessT3::discover_in(&env).unwrap_err();
    assert!(
        matches!(&err, Error::Config(m) if m.contains("KIFUNE_T3_CLI")),
        "{err}"
    );
}

#[test]
fn nothing_found_is_a_config_error() {
    let env = DiscoverEnv {
        home: Some(temp_dir("none")),
        ..DiscoverEnv::default()
    };
    assert!(matches!(
        ProcessT3::discover_in(&env),
        Err(Error::Config(_))
    ));
}

#[test]
fn cmd_override_uses_the_parsed_home() {
    let dir = temp_dir("cmd-home");
    let exe = dir.join("T3 Code (Beta).exe");
    std::fs::write(&exe, b"").unwrap();
    let home = dir.join("t3home");
    let cmd = write_cmd(&dir, &exe, Some(&home));
    let env = DiscoverEnv {
        override_cli: Some(cmd),
        ..DiscoverEnv::default()
    };
    let t3 = ProcessT3::discover_in(&env).unwrap();
    assert_eq!(t3.base_dir(), home);
}

#[test]
fn env_t3_home_beats_the_parsed_home() {
    let dir = temp_dir("env-home");
    let exe = dir.join("t3.exe");
    std::fs::write(&exe, b"").unwrap();
    let cmd = write_cmd(&dir, &exe, Some(&dir.join("parsed")));
    let env = DiscoverEnv {
        override_cli: Some(cmd),
        t3_home: Some(dir.join("from-env")),
        ..DiscoverEnv::default()
    };
    assert_eq!(
        ProcessT3::discover_in(&env).unwrap().base_dir(),
        dir.join("from-env")
    );
}

#[test]
fn cmd_with_missing_exe_says_the_app_moved() {
    let dir = temp_dir("moved");
    let cmd = write_cmd(&dir, &dir.join("gone.exe"), None);
    let env = DiscoverEnv {
        override_cli: Some(cmd),
        ..DiscoverEnv::default()
    };
    let err = ProcessT3::discover_in(&env).unwrap_err();
    assert!(err.to_string().contains("moved or been removed"), "{err}");
}

#[test]
fn direct_binary_uses_home_dot_t3() {
    let dir = temp_dir("direct");
    let cli = dir.join("t3");
    std::fs::write(&cli, b"").unwrap();
    let env = DiscoverEnv {
        override_cli: Some(cli),
        home: Some(dir.clone()),
        ..DiscoverEnv::default()
    };
    assert_eq!(
        ProcessT3::discover_in(&env).unwrap().base_dir(),
        dir.join(".t3")
    );
}
