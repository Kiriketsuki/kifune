//! MCP client registration: the output parsers, the entry compare, the
//! PATH search and `register` on a fake client.

mod init_support;

use init_support::{FakeClient, TempDir};
use kifune::clients::{
    Entry, Outcome, find_in, parse_claude_get, parse_codex_get, register, same_entry,
};

/// `claude mcp get kifune` from Claude Code 2.1.332 on Windows.
const CLAUDE_GET: &str = "kifune:
  Scope: User config (available in all your projects)
  Status: \u{2714} Connected
  Type: stdio
  Command: C:/Users/octo-user/.cargo/bin/kifune.exe
  Args: mcp
  Environment:

To remove this server, run: claude mcp remove kifune -s user
";

/// One entry in the shape of `codex mcp list --json` from codex-cli 0.172.0.
const CODEX_GET: &str = r#"{
  "name": "kifune",
  "enabled": true,
  "disabled_reason": null,
  "transport": {
    "type": "stdio",
    "command": "C:\\Users\\octo-user\\.cargo\\bin\\kifune.exe",
    "args": ["mcp"],
    "env": null,
    "env_vars": [],
    "cwd": null
  },
  "startup_timeout_sec": null,
  "tool_timeout_sec": null
}"#;

#[test]
fn parses_claude_get() {
    let e = parse_claude_get(CLAUDE_GET).unwrap();
    assert_eq!(e.command, "C:/Users/octo-user/.cargo/bin/kifune.exe");
    assert_eq!(e.args, vec!["mcp"]);
}

#[test]
fn claude_entry_at_local_scope_does_not_count() {
    let local = CLAUDE_GET.replace("User config", "Local config");
    assert_eq!(parse_claude_get(&local), None);
}

#[test]
fn parses_codex_get() {
    let e = parse_codex_get(CODEX_GET).unwrap().unwrap();
    assert_eq!(e.command, r"C:\Users\octo-user\.cargo\bin\kifune.exe");
    assert_eq!(e.args, vec!["mcp"]);
    let flat = r#"{"command": "/usr/bin/kifune", "args": ["mcp"]}"#;
    assert_eq!(
        parse_codex_get(flat).unwrap().unwrap().command,
        "/usr/bin/kifune"
    );
    assert!(parse_codex_get("not json").is_err());
}

#[test]
fn entries_compare_across_slash_styles() {
    let claude = parse_claude_get(CLAUDE_GET).unwrap();
    let codex = parse_codex_get(CODEX_GET).unwrap().unwrap();
    assert!(same_entry(&claude, &codex));
    let other_args = Entry {
        args: vec!["serve".into()],
        ..claude.clone()
    };
    assert!(!same_entry(&claude, &other_args));
}

#[test]
fn register_adds_skips_and_replaces() {
    let want = Entry::kifune(std::path::Path::new("/opt/kifune"));
    let c = FakeClient::new("claude");
    assert_eq!(register(&c, &want, false).unwrap(), Outcome::Added);
    assert_eq!(register(&c, &want, false).unwrap(), Outcome::Unchanged);
    *c.entry.borrow_mut() = Some(Entry {
        command: "/old".into(),
        args: vec!["mcp".into()],
    });
    assert_eq!(register(&c, &want, true).unwrap(), Outcome::Replaced);
    assert_eq!(c.removes.get(), 0, "dry run removed");
    assert_eq!(register(&c, &want, false).unwrap(), Outcome::Replaced);
    assert_eq!((c.adds.get(), c.removes.get()), (2, 1));
    let gone = FakeClient {
        present: false,
        ..FakeClient::new("codex")
    };
    assert_eq!(register(&gone, &want, false).unwrap(), Outcome::NotFound);
}

#[test]
fn windows_path_search_skips_the_bare_shim() {
    let dir = TempDir::new("path");
    std::fs::write(dir.path().join("codex"), "#!/bin/sh").unwrap();
    std::fs::write(dir.path().join("codex.cmd"), "@echo off").unwrap();
    let path = Some(dir.path().as_os_str().to_owned());
    let found = find_in("codex", path.clone(), Some(".EXE;.CMD".into()), true).unwrap();
    assert_eq!(found, dir.path().join("codex.cmd"));
    let unix = find_in("codex", path.clone(), None, false).unwrap();
    assert_eq!(unix, dir.path().join("codex"));
    assert_eq!(find_in("claude", path, Some(".EXE".into()), true), None);
}
