//! Tests for the pure parsers in `kifune::t3`. Samples come from T3 v0.1.13.

use std::path::PathBuf;

use kifune::Error;
use kifune::t3::{
    LinkedEnv, parse_env_list, parse_link_output, parse_t3_cmd, parse_version, pick_linked,
    resolve_link, scrub, settings_enabled, urls_match,
};

const T3_CMD: &str = r#"@echo off
rem Written by T3 Code: runs the desktop app's bundled t3 CLI.
setlocal EnableExtensions DisableDelayedExpansion
set "T3CODE_CLI_PATH=C:\Users\example\.t3\bin\t3.cmd"
if not defined T3CODE_HOME set "T3CODE_HOME=C:\Users\example\.t3"
set "ELECTRON_RUN_AS_NODE=1"
set "T3CODE_DESKTOP_CLI_LAUNCHER=1"
if exist "C:\Users\example\AppData\Local\Programs\t3code\T3 Code (Beta).exe" goto run
echo T3 Code has moved or been removed. Open the app once to update this command. 1>&2
exit /b 127
:run
"C:\Users\example\AppData\Local\Programs\t3code\T3 Code (Beta).exe" "C:\Users\example\AppData\Local\Programs\t3code\resources\server.asar\apps\server\dist\bin.mjs" %*
set "t3_exit=%ERRORLEVEL%"
exit /b %t3_exit%
"#;

const LINK_OUT: &str = "Linked box-node-0000000000000001 (00000000-0000-4000-8000-000000000001) with approval-required access, until 2026-12-31T03:18:56.245Z.\n";

const LIST_JSON: &str = r#"[{"environmentId":"00000000-0000-4000-8000-000000000011","label":"sample-host","urls":["https://prod-abc.t3coderelay.com"],"access":"full-access","linkedAt":"2026-11-20T07:11:58.470Z","expiresAt":"2026-12-29T13:51:31.083Z","lastReachedAt":"2026-11-29T13:56:20.910Z","lastError":null,"status":"reachable"}]"#;

fn env(id: &str, url: &str) -> LinkedEnv {
    LinkedEnv {
        environment_id: id.into(),
        label: None,
        urls: vec![url.into()],
        access: None,
        status: None,
    }
}

#[test]
fn parses_real_t3_cmd() {
    let launch = parse_t3_cmd(T3_CMD).unwrap();
    let programs = r"C:\Users\example\AppData\Local\Programs\t3code";
    assert_eq!(
        launch.exe,
        PathBuf::from(format!(r"{programs}\T3 Code (Beta).exe"))
    );
    let script = format!(r"{programs}\resources\server.asar\apps\server\dist\bin.mjs");
    assert_eq!(launch.script, PathBuf::from(script));
    assert_eq!(
        launch.cli_path,
        Some(PathBuf::from(r"C:\Users\example\.t3\bin\t3.cmd"))
    );
    assert_eq!(launch.t3_home, Some(PathBuf::from(r"C:\Users\example\.t3")));
}

#[test]
fn parses_t3_cmd_with_crlf() {
    let crlf = T3_CMD.replace('\n', "\r\n");
    assert_eq!(parse_t3_cmd(&crlf).unwrap(), parse_t3_cmd(T3_CMD).unwrap());
}

#[test]
fn parses_t3_cmd_with_spaces_in_paths() {
    let text = ":run\n\"D:\\My Apps\\T3 Code\\t3 app.exe\" \"D:\\My Apps\\res dir\\bin.mjs\" %*\n";
    let launch = parse_t3_cmd(text).unwrap();
    assert_eq!(launch.exe, PathBuf::from(r"D:\My Apps\T3 Code\t3 app.exe"));
    assert_eq!(launch.script, PathBuf::from(r"D:\My Apps\res dir\bin.mjs"));
    assert_eq!(launch.cli_path, None);
    assert_eq!(launch.t3_home, None);
}

#[test]
fn t3_cmd_without_run_label_is_an_error() {
    let text = T3_CMD.replace(":run\n", "");
    assert!(matches!(parse_t3_cmd(&text), Err(Error::T3(_))));
}

#[test]
fn t3_cmd_with_one_quoted_path_is_an_error() {
    assert!(parse_t3_cmd(":run\n\"C:\\a.exe\" %*\n").is_err());
}

#[test]
fn parses_version() {
    assert_eq!(parse_version("t3 v0.1.13\n").unwrap(), "0.1.13");
    assert_eq!(
        parse_version("\nt3 0.2.0-beta.1\r\n").unwrap(),
        "0.2.0-beta.1"
    );
}

#[test]
fn refuses_hostile_or_missing_version() {
    for out in ["", "hello", "t3 v0.1.13;rm", "t3 v$(id)", "t3 vbeta"] {
        assert!(parse_version(out).is_err(), "{out:?}");
    }
}

#[test]
fn parses_link_output_id() {
    let id = parse_link_output(LINK_OUT);
    assert_eq!(id.as_deref(), Some("00000000-0000-4000-8000-000000000001"));
}

#[test]
fn link_output_skips_a_label_in_parentheses() {
    let out = "Linked my (box) (00000000-0000-4000-8000-000000000001) with full access.";
    assert_eq!(
        parse_link_output(out).as_deref(),
        Some("00000000-0000-4000-8000-000000000001")
    );
}

#[test]
fn link_output_without_id_is_none() {
    assert_eq!(parse_link_output("ERROR\n  boom"), None);
    assert_eq!(parse_link_output("Linked x (not-an-id) with y"), None);
}

#[test]
fn parses_real_env_list() {
    let envs = parse_env_list(LIST_JSON).unwrap();
    assert_eq!(envs.len(), 1);
    assert_eq!(
        envs[0].environment_id,
        "00000000-0000-4000-8000-000000000011"
    );
    assert_eq!(envs[0].label.as_deref(), Some("sample-host"));
    assert_eq!(envs[0].urls, vec!["https://prod-abc.t3coderelay.com"]);
    assert_eq!(envs[0].access.as_deref(), Some("full-access"));
    assert_eq!(envs[0].status.as_deref(), Some("reachable"));
}

#[test]
fn parses_empty_and_sparse_env_list() {
    assert!(parse_env_list("[]\n").unwrap().is_empty());
    let envs = parse_env_list(r#"[{"environmentId":"x","newField":{"a":1}}]"#).unwrap();
    assert_eq!(
        envs[0],
        LinkedEnv {
            urls: vec![],
            ..env("x", "")
        }
    );
}

#[test]
fn bad_env_list_is_an_error() {
    assert!(matches!(parse_env_list(""), Err(Error::T3(_))));
    assert!(parse_env_list(r#"{"environmentId":"x"}"#).is_err());
}

#[test]
fn url_match_ignores_slash_query_and_fragment() {
    assert!(urls_match("https://x.dev/", "https://x.dev"));
    assert!(urls_match("https://x.dev/?_token=a", "https://x.dev"));
    assert!(urls_match("https://x.dev/p?a=1&b=2", "https://x.dev/p/"));
    assert!(urls_match("https://x.dev#frag", "https://x.dev/"));
    assert!(!urls_match("https://x.dev/a", "https://x.dev/b"));
}

#[test]
fn pick_prefers_the_printed_id() {
    let envs = [env("a", "https://u.dev"), env("b", "https://u.dev/")];
    assert_eq!(
        pick_linked(&envs, "https://u.dev", Some("b"))
            .unwrap()
            .environment_id,
        "b"
    );
    assert_eq!(
        pick_linked(&envs, "https://u.dev/?q=1", None)
            .unwrap()
            .environment_id,
        "a"
    );
    assert_eq!(pick_linked(&envs, "https://other.dev", Some("zz")), None);
}

#[test]
fn resolve_keeps_a_printed_id_when_list_fails() {
    let failed = Err(Error::T3("list broke".into()));
    let got = resolve_link(failed, "https://u.dev", Some("id-1".into())).unwrap();
    assert_eq!(got.environment_id, "id-1");
    assert_eq!(got.urls, vec!["https://u.dev"]);
    let stale = resolve_link(Ok(vec![]), "https://u.dev", Some("id-2".into())).unwrap();
    assert_eq!(stale.environment_id, "id-2");
}

#[test]
fn resolve_without_id_or_match_is_an_error() {
    assert!(resolve_link(Ok(vec![]), "https://u.dev", None).is_err());
    let failed = Err(Error::T3("list broke".into()));
    assert!(resolve_link(failed, "https://u.dev", None).is_err());
}

#[test]
fn scrub_masks_the_literal_code_and_the_flag_value() {
    let text = "t3 failed: code QX7-91 refused, --pairing-code QX7-91";
    let out = scrub(text, Some("QX7-91"));
    assert!(!out.contains("QX7-91"), "{out}");
    assert!(!scrub("pairingCode: \"abc\"", None).contains("abc"));
}

#[test]
fn reads_the_settings_flag() {
    assert!(settings_enabled(r#"{"linkedEnvironmentsEnabled":true}"#).unwrap());
    assert!(!settings_enabled(r#"{"linkedEnvironmentsEnabled":false}"#).unwrap());
    assert!(!settings_enabled(r#"{"favorites":[]}"#).unwrap());
    assert!(!settings_enabled(r#"{"linkedEnvironmentsEnabled":"yes"}"#).unwrap());
    assert!(matches!(settings_enabled("{"), Err(Error::Config(_))));
}
