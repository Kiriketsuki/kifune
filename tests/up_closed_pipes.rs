//! Runs the built `kifune up` with stdout and stderr closed, as after
//! `kifune up 2>&1 | head -0` (#66).
//!
//! A fake boat server answers on loopback, and a fake `t3` built with
//! rustc prints a supported version. The sandbox enters state `error`, so
//! the `wait-ready` step fails and `up` must roll back. Before #66 the
//! first progress line panicked on the closed stderr, and the rollback
//! never ran.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SANDBOX_ID: &str = "bx_test0001";
const FAKE_KEY: &str = concat!("boat", "_closedpipekey00000000000000000000");

const FAKE_T3_SOURCE: &str = r#"
fn main() {
    if std::env::args().skip(1).eq(["environment", "list", "--json"]) {
        println!("[]");
    } else {
        println!("t3 0.1.13");
    }
}
"#;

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

/// Reads one HTTP request and returns its request line. It reads the body
/// too, so the client never sees a reset before the reply.
fn read_request(conn: &TcpStream) -> Option<String> {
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
    Some(first.trim().to_string())
}

/// The reply body for one request line. Each read of the sandbox shows
/// state `error`, so `wait-ready` fails at once.
fn reply_for(request: &str) -> String {
    let sandbox = format!(
        r#"{{"sandbox": {{"id": "{SANDBOX_ID}", "state": "error", "error": "fake failure"}}}}"#
    );
    if request.starts_with("POST /sandboxes ")
        || request.starts_with(&format!("GET /sandboxes/{SANDBOX_ID} "))
    {
        return sandbox;
    }
    if request.starts_with("GET /sandboxes?") {
        return r#"{"sandboxes": []}"#.to_string();
    }
    "{}".to_string()
}

/// Starts the fake boat and returns its base URL and the request lines.
fn fake_boat() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let Some(request) = read_request(&conn) else {
                continue;
            };
            let body = reply_for(&request);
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

#[test]
fn closed_stdout_and_stderr_still_roll_back_a_failed_up() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("up-closed-pipes-{}", std::process::id()));
    let home = dir.join("home");
    let t3_home = dir.join("t3-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(t3_home.join("userdata")).unwrap();
    std::fs::write(
        t3_home.join("userdata").join("settings.json"),
        r#"{"linkedEnvironmentsEnabled": true}"#,
    )
    .unwrap();
    let fake_t3 = build_fake_t3(&dir);
    let (base, seen) = fake_boat();
    let config = format!(
        r#"{{"api_base": "{base}", "allowed_owners": ["octo-user"],
            "github_user": "octo-user", "gh_signin": false,
            "install_id": "0123456789abcdef"}}"#
    );
    std::fs::write(home.join("config.json"), config).unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") {
            cmd.env_remove(&name);
        }
    }
    let mut child = cmd
        .args(["up", "--repo", "octo-user/sample-repo"])
        .env("KIFUNE_HOME", &home)
        .env("BOAT_API_KEY", FAKE_KEY)
        .env("KIFUNE_T3_CLI", &fake_t3)
        .env("T3CODE_HOME", &t3_home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Each read end closes before kifune writes its first line.
    drop(child.stdout.take());
    drop(child.stderr.take());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait()));
    let status = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("kifune up ends within 60 s")
        .unwrap();

    assert_eq!(status.code(), Some(1), "{status:?}");
    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.iter().any(|r| r.starts_with("POST /sandboxes ")),
        "no create: {seen:?}"
    );
    let delete = format!("DELETE /sandboxes/{SANDBOX_ID} ");
    assert!(
        seen.iter().any(|r| r.starts_with(&delete)),
        "no rollback delete: {seen:?}"
    );
}
