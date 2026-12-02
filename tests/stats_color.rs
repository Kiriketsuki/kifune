//! Colour in the terminal `kifune stats` report.
//!
//! The painter only adds escape codes, so each golden report, painted and
//! then stripped, must equal the plain golden file. The binary tests run
//! `kifune stats --offline` on the fixture log with `KIFUNE_HOME` at a
//! temp dir. Test stdout is a pipe, so `auto` gives plain text unless an
//! env variable or the flag forces colour.

mod config_support;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use config_support::TempDir;
use kifune::stats::color::Depth;
use kifune::stats::paint::paint;

const ESC: char = '\x1b';

/// The colour env variables that a test must control.
const COLOR_VARS: [&str; 5] = [
    "NO_COLOR",
    "CLICOLOR_FORCE",
    "FORCE_COLOR",
    "COLORTERM",
    "CLICOLOR",
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stats")
}

/// Removes every escape code.
fn strip(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == ESC {
            chars.by_ref().find(|&c| c == 'm');
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn a_painted_golden_strips_back_to_the_plain_golden() {
    let names = [
        "expected-sectioned.txt",
        "expected-dense.txt",
        "plan-sectioned.txt",
        "plan-dense.txt",
        "plan-blocked.txt",
    ];
    for name in names {
        let plain = std::fs::read_to_string(fixtures().join(name))
            .unwrap()
            .replace("\r\n", "\n");
        for depth in [Depth::Truecolor, Depth::Ansi256] {
            let painted = paint(&plain, depth);
            assert!(painted.contains(ESC), "{name} {depth:?} has colour");
            assert_eq!(strip(&painted), plain, "{name} {depth:?} keeps its text");
        }
    }
}

#[test]
fn an_ascii_golden_gets_no_colour_from_the_binary() {
    let home = home("ascii");
    let out = stats(&home, &["--ascii", "--color", "always"], &[]);
    assert!(!out.contains(ESC));
}

/// A temp home that holds the fixture log.
fn home(tag: &str) -> TempDir {
    let home = TempDir::new(&format!("stats-color-{tag}"));
    let log = std::fs::read_to_string(fixtures().join("events.jsonl")).unwrap();
    home.write("events.jsonl", &log);
    home
}

/// Runs `kifune stats --offline` with `args` and `vars`, and returns stdout.
fn stats(home: &TempDir, args: &[&str], vars: &[(&str, &str)]) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for name in COLOR_VARS {
        cmd.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("KIFUNE_")
        {
            cmd.env_remove(&name);
        }
    }
    cmd.env("KIFUNE_HOME", home.path())
        .env("TERM", "xterm-256color")
        .env("LC_ALL", "C.UTF-8")
        .args(["stats", "--offline"])
        .args(args)
        .stdin(Stdio::null());
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("kifune runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn auto_on_a_pipe_is_plain_and_always_paints() {
    let home = home("flag");
    let plain = stats(&home, &[], &[]);
    assert!(!plain.contains(ESC));
    assert!(plain.contains("── Totals"));
    let always = stats(&home, &["--color", "always"], &[]);
    assert!(always.contains(ESC));
    assert_eq!(strip(&always), plain);
    let dense = stats(&home, &["--style", "dense", "--color", "always"], &[]);
    assert!(dense.contains(ESC));
}

#[test]
fn never_wins_over_the_force_variables() {
    let home = home("never");
    let force = [("CLICOLOR_FORCE", "1"), ("FORCE_COLOR", "1")];
    assert!(!stats(&home, &["--color", "never"], &force).contains(ESC));
}

#[test]
fn the_force_variables_paint_a_pipe() {
    let home = home("force");
    assert!(stats(&home, &[], &[("CLICOLOR_FORCE", "1")]).contains(ESC));
    assert!(stats(&home, &[], &[("FORCE_COLOR", "1")]).contains(ESC));
    assert!(!stats(&home, &[], &[("FORCE_COLOR", "0")]).contains(ESC));
}

#[test]
fn no_color_wins_over_the_force_variables() {
    let home = home("no-color");
    let both = [("CLICOLOR_FORCE", "1"), ("NO_COLOR", "1")];
    assert!(!stats(&home, &[], &both).contains(ESC));
    // An empty NO_COLOR does not count.
    let empty = [("CLICOLOR_FORCE", "1"), ("NO_COLOR", "")];
    assert!(stats(&home, &[], &empty).contains(ESC));
}

#[test]
fn json_and_export_never_hold_an_escape() {
    let home = home("json");
    let force = [("CLICOLOR_FORCE", "1"), ("FORCE_COLOR", "1")];
    for args in [
        &["--json", "--color", "always"][..],
        &["--json"][..],
        &["--export", "--color", "always"][..],
    ] {
        let out = stats(&home, args, &force);
        assert!(!out.contains(ESC), "{args:?}");
        assert!(!out.is_empty(), "{args:?}");
    }
}

#[test]
fn a_bad_color_value_is_a_usage_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_kifune"))
        .args(["stats", "--offline", "--color", "sometimes"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--color wants auto, always or never"));
}
