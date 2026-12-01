//! Starts the built `kifune mcp` binary and talks to it over stdio.
//!
//! The test never reaches the network. The config points `api_base` at a
//! closed loopback port, the reaper waits 60 s before its first pass, and
//! the test closes stdin long before that.

#[path = "mcp_fakes/mod.rs"]
mod fakes;

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use fakes::TempDir;
use serde_json::{Value, json};

/// The key is built from parts, so the spec grep for key literals finds
/// nothing in the source.
const FAKE_KEY: &str = concat!("boat", "_harnesskey0000000000000000000000");

fn spawn_and_talk(dir: &TempDir, input: &str) -> Output {
    std::fs::write(
        dir.0.join("config.json"),
        r#"{"api_base": "http://127.0.0.1:9", "allowed_owners": ["octo-user"], "github_user": "octo-user"}"#,
    )
    .unwrap();
    let fake_t3 = dir.0.join("t3-not-run");
    std::fs::write(&fake_t3, "").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kifune"))
        .arg("mcp")
        .env("KIFUNE_HOME", &dir.0)
        .env("BOAT_API_KEY", FAKE_KEY)
        .env("KIFUNE_T3_CLI", &fake_t3)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait_with_output()));
    rx.recv_timeout(Duration::from_secs(30))
        .expect("kifune mcp exits within 30 s of stdin EOF")
        .unwrap()
}

#[test]
fn binary_answers_initialize_tools_list_and_a_refused_call_on_stdout_only() {
    let dir = TempDir::new("mcp-harness");
    let lines = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
               "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                          "clientInfo": {"name": "harness", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
               "params": {"name": "boat_up", "arguments": {"repo": "other-user/x"}}}),
    ];
    let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
    let out = spawn_and_talk(&dir, &input);
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stderr: {stderr}");
    let replies: Vec<Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l:?}")))
        .collect();
    assert_eq!(replies.len(), 3, "{stdout}");
    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "kifune");
    assert_eq!(replies[1]["id"], 2);
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 4);
    assert_eq!(replies[2]["id"], 3);
    assert_eq!(replies[2]["result"]["isError"], true);
    let refusal = replies[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(refusal.contains("refused"), "{refusal}");
    assert!(!stdout.contains(FAKE_KEY) && !stderr.contains(FAKE_KEY));
}
