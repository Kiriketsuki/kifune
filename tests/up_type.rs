//! Runs the built `kifune up --type` against a fake boat server on
//! loopback (#80).
//!
//! A size above `max_sandbox_type` must fail before kifune reads the key or
//! opens a connection. An allowed size must reach the create request. The
//! fake sandbox enters state `error`, so `up` rolls back after `create`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};

const SANDBOX_ID: &str = "bx_type0001";
const FAKE_KEY: &str = concat!("boat", "_uptypekey0000000000000000000000");

const FAKE_T3_SOURCE: &str = r#"
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("t3 {}", std::env::var("FAKE_T3_VERSION").unwrap_or_else(|_| "0.1.16-nightly.20261210.6030".into()));
    } else if args == ["environment", "list", "--json"] {
        if std::env::var_os("FAKE_LIST_ERROR").is_some() {
            std::process::exit(3);
        }
        println!("[]");
    } else {
        std::process::exit(2);
    }
}
"#;

/// One request that the fake boat saw: the request line and the body.
type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn exe_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

/// Builds the fake `t3` into `dir` and returns its path.
fn build_fake_t3(dir: &Path) -> PathBuf {
    let src = dir.join("fake_t3.rs");
    std::fs::write(&src, FAKE_T3_SOURCE).unwrap();
    let out = dir.join(exe_name("t3"));
    let rustc = Path::new(env!("CARGO")).with_file_name(exe_name("rustc"));
    let rustc = if rustc.is_file() {
        rustc
    } else {
        PathBuf::from("rustc")
    };
    let status = Command::new(rustc)
        .args(["--edition", "2021", "-o"])
        .arg(&out)
        .arg(&src)
        .status()
        .expect("rustc runs");
    assert!(status.success(), "rustc built the fake t3");
    out
}

/// Reads one HTTP request and returns its request line and body.
fn read_request(conn: &TcpStream) -> Option<(String, String)> {
    let mut reader = BufReader::new(conn);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    Some((
        first.trim().to_string(),
        String::from_utf8_lossy(&body).into_owned(),
    ))
}

/// The reply body for one request line. Each read of the sandbox shows
/// state `error`, so `wait-ready` fails at once.
fn reply_for(request: &str) -> String {
    if request.starts_with("POST /sandboxes ")
        || request.starts_with(&format!("GET /sandboxes/{SANDBOX_ID} "))
    {
        return format!(
            r#"{{"sandbox": {{"id": "{SANDBOX_ID}", "state": "error", "error": "fake failure"}}}}"#
        );
    }
    if request.starts_with("GET /sandboxes?") {
        return r#"{"sandboxes": []}"#.to_string();
    }
    "{}".to_string()
}

/// Starts the fake boat and returns its base URL and the requests.
fn fake_boat() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Seen::default();
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let Some(request) = read_request(&conn) else {
                continue;
            };
            let body = reply_for(&request.0);
            log.lock().unwrap().push(request);
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = conn.write_all(reply.as_bytes());
        }
    });
    (format!("http://{addr}"), seen)
}

/// Runs `kifune up --repo octo-user/sample-repo --type <size>` with a
/// fresh home. `key` is false to leave the boat key unset.
fn run_up(name: &str, size: &str, key: bool) -> (Output, Seen) {
    run_up_with(name, size, key, &[], &[])
}

/// Like `run_up`, with `env` set on the process and `pre` arguments
/// before `up`, such as `--config-set` items.
fn run_up_with(
    name: &str,
    size: &str,
    key: bool,
    env: &[(&str, &str)],
    pre: &[&str],
) -> (Output, Seen) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("up-type-{name}-{}", std::process::id()));
    let home = dir.join("home");
    let t3_home = dir.join("t3-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(t3_home.join("userdata")).unwrap();
    std::fs::write(t3_home.join("userdata").join("settings.json"), "{}").unwrap();
    let (base, seen) = fake_boat();
    let config = format!(
        r#"{{"api_base": "{base}", "allowed_owners": ["octo-user"],
            "github_user": "octo-user", "gh_signin": false,
            "install_id": "0123456789abcdef"}}"#
    );
    std::fs::write(home.join("config.json"), config).unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (var, _) in std::env::vars_os() {
        let n = var.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") {
            cmd.env_remove(&var);
        }
    }
    if key {
        cmd.env("BOAT_API_KEY", FAKE_KEY)
            .env("KIFUNE_T3_CLI", build_fake_t3(&dir));
    }
    cmd.envs(env.iter().copied());
    let out = cmd
        .args(pre)
        .args(["up", "--repo", "octo-user/sample-repo", "--type", size])
        .env("KIFUNE_HOME", &home)
        .env("T3CODE_HOME", &t3_home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (out, seen)
}

#[test]
fn a_type_above_the_cap_is_refused_before_the_key_or_any_request() {
    let (out, seen) = run_up("over-cap", "xlarge", false);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains(r#"refused: sandbox_type "xlarge" is above max_sandbox_type "large""#),
        "{stderr}"
    );
    assert!(!stderr.contains("API key"), "{stderr}");
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn an_unknown_type_is_a_usage_error_before_any_request() {
    let (out, seen) = run_up("unknown", "huge", false);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("sandbox_type must be one of small, default, large, xlarge"),
        "{stderr}"
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn an_allowed_type_reaches_the_create_request() {
    let (out, seen) = run_up("allowed", "small", true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(1),
        "the fake sandbox fails: {stderr}"
    );
    let seen = seen.lock().unwrap().clone();
    let create = seen
        .iter()
        .find(|(line, _)| line.starts_with("POST /sandboxes "))
        .unwrap_or_else(|| panic!("no create: {seen:?}"));
    let body: serde_json::Value = serde_json::from_str(&create.1).unwrap();
    assert_eq!(body["type"], "small", "{body}");
}

/// An agent cannot raise the cap with an env variable or a flag. kifune
/// ignores the value, says so, and refuses the size.
#[test]
fn env_or_flag_cannot_raise_the_cap() {
    let env = [("KIFUNE_MAX_SANDBOX_TYPE", "xlarge")];
    let flag = ["--config-set", "max_sandbox_type=xlarge"];
    let runs = [
        run_up_with("env-raise", "xlarge", false, &env, &[]),
        run_up_with("flag-raise", "xlarge", false, &[], &flag),
    ];
    for (out, seen) in runs {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{stderr}");
        assert!(
            stderr.contains(r#"ignored max_sandbox_type "xlarge""#),
            "{stderr}"
        );
        assert!(
            stderr.contains(r#"refused: sandbox_type "xlarge" is above max_sandbox_type "large". Only the user can raise max_sandbox_type in the config file"#),
            "{stderr}"
        );
        assert!(seen.lock().unwrap().is_empty());
    }
}

/// An env variable or a flag can lower the cap for one run.
#[test]
fn env_or_flag_can_lower_the_cap() {
    let env = [("KIFUNE_MAX_SANDBOX_TYPE", "default")];
    let flag = ["--config-set", "max_sandbox_type=default"];
    let runs = [
        run_up_with("env-lower", "large", false, &env, &[]),
        run_up_with("flag-lower", "large", false, &[], &flag),
    ];
    for (out, seen) in runs {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{stderr}");
        assert!(!stderr.contains("ignored"), "{stderr}");
        assert!(
            stderr.contains(r#"refused: sandbox_type "large" is above max_sandbox_type "default""#),
            "{stderr}"
        );
        assert!(seen.lock().unwrap().is_empty());
    }
}

#[test]
fn failed_environment_probe_stops_up_before_create() {
    let (out, seen) = run_up_with(
        "list-error",
        "small",
        true,
        &[("FAKE_LIST_ERROR", "1")],
        &[],
    );
    let detail = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(detail.contains("environment list"));
    assert!(!detail.contains("Settings > Labs"));
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|(line, _)| line.starts_with("POST /sandboxes"))
    );
}

#[test]
fn prior_nightly_with_missing_setting_uses_legacy_guidance() {
    let (out, _) = run_up_with(
        "legacy-off",
        "small",
        true,
        &[("FAKE_T3_VERSION", "0.1.16-nightly.20261210.6029")],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Settings > Labs"));
}
