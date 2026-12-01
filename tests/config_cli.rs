//! Runs the real binary with `KIFUNE_HOME` at a temp dir. No test reads
//! or moves the real `~/.kifune`, because `KIFUNE_HOME` turns the legacy
//! migration off and every other kifune variable is removed.

mod config_support;

use std::net::TcpListener;
use std::process::{Command, Output, Stdio};

use config_support::{INIT_FILE, TempDir};
use serde_json::Value;

/// Builds a command with no inherited kifune, boat or XDG variables.
fn kifune(home: &TempDir, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") || n.starts_with("XDG_") {
            cmd.env_remove(&name);
        }
    }
    cmd.env("KIFUNE_HOME", home.path())
        .args(args)
        .stdin(Stdio::null());
    cmd
}

fn run(cmd: &mut Command) -> Output {
    cmd.output().expect("the kifune binary runs")
}

/// The spec scenario "up without init", for each command that needs init:
/// exit 2, the message names `kifune init`, and no boat request is made.
#[test]
fn commands_refuse_without_init_and_make_no_boat_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let api_base = format!("http://{}/api/v1", listener.local_addr().unwrap());
    let key = concat!("boat", "_clitestkeyvalue12345");
    let commands: [&[&str]; 6] = [
        &["up", "--repo", "octo-user/sample-repo"],
        &["down", "all"],
        &["exec", "bx_abcd1234", "--", "ls"],
        &["list"],
        &["reap"],
        &["mcp"],
    ];
    for args in commands {
        let home = TempDir::new("cli-noinit");
        let out = run(kifune(&home, args)
            .env("KIFUNE_API_BASE", &api_base)
            .env("KIFUNE_BOAT_API_KEY", key));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(
            stderr.contains("kifune is not set up. Run: kifune init"),
            "{args:?}: {stderr}"
        );
        assert!(out.stdout.is_empty(), "{args:?}: stdout must stay empty");
        assert!(
            listener.accept().is_err(),
            "{args:?}: kifune made a boat request"
        );
    }
}

/// The spec outline "precedence" through `kifune config show --json`.
#[test]
fn config_show_reports_value_and_layer() {
    let home = TempDir::new("cli-show");
    home.write("config.json", INIT_FILE);
    let cases: [(Option<&str>, Option<&str>, u64, &str); 3] = [
        (None, None, 10, "file"),
        (Some("20"), None, 20, "env"),
        (Some("20"), Some("idle_minutes=30"), 30, "flag"),
    ];
    for (env, flag, value, layer) in cases {
        let mut cmd = kifune(&home, &[]);
        if let Some(e) = env {
            cmd.env("KIFUNE_IDLE_MINUTES", e);
        }
        if let Some(f) = flag {
            cmd.args(["--config-set", f]);
        }
        let out = run(cmd.args(["config", "show", "--json"]));
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let shown: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(shown["initialised"], true);
        let row = shown["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["key"] == "idle_minutes")
            .unwrap();
        assert_eq!(row["value"], value, "{shown}");
        assert_eq!(row["layer"], layer, "{shown}");
    }
}

#[test]
fn config_show_reports_the_install_id_and_never_adds_one() {
    let shown_id = |home: &TempDir| -> (Value, Value) {
        let out = run(&mut kifune(home, &["config", "show", "--json"]));
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let shown: Value = serde_json::from_slice(&out.stdout).unwrap();
        let row = shown["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["key"] == "install_id")
            .unwrap()
            .clone();
        (row["value"].clone(), row["layer"].clone())
    };
    let with_id = TempDir::new("cli-show-id");
    with_id.write(
        "config.json",
        r#"{"version": 2, "allowed_owners": ["octo-user"], "github_user": "octo-user", "install_id": "0123456789abcdef"}"#,
    );
    assert_eq!(
        shown_id(&with_id),
        (Value::from("0123456789abcdef"), Value::from("file"))
    );
    let without = TempDir::new("cli-show-noid");
    let path = without.write("config.json", INIT_FILE);
    assert_eq!(
        shown_id(&without),
        (Value::from(""), Value::from("default"))
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), INIT_FILE);
}

#[test]
fn config_show_runs_before_init() {
    let home = TempDir::new("cli-show-new");
    let out = run(&mut kifune(&home, &["config", "show"]));
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("kifune init"), "{stdout}");
    assert!(stdout.contains("idle_minutes"), "{stdout}");
}

#[test]
fn bad_config_set_is_a_usage_error() {
    let home = TempDir::new("cli-badflag");
    let out = run(&mut kifune(
        &home,
        &["--config-set", "colour=blue", "config", "show"],
    ));
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("colour"));
}
