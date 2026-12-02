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
use kifune::boat::{Limits, Me};
use kifune::stats::color::Depth;
use kifune::stats::paint::paint;
use kifune::stats::peers::{Note, NoteCode, PeerState, PeerStatus};
use kifune::stats::plan::{self, Plan, PlanSection};
use kifune::stats::render::{self, Charset, Style};
use kifune::stats::{self, Clock, Filter};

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

/// Removes every escape sequence: each CSI sequence (`ESC [`, parameter
/// and intermediate bytes, one final byte), and each other two-byte
/// escape. A data escape such as a cursor move is gone too, so a test
/// that compares stripped text cannot pass by luck.
fn strip(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != ESC {
            out.push(c);
            continue;
        }
        if chars.next_if_eq(&'[').is_some() {
            while chars.next_if(|c| ('\x20'..='\x3f').contains(c)).is_some() {}
            chars.next_if(|c| ('\x40'..='\x7e').contains(c));
        } else {
            chars.next();
        }
    }
    out
}

/// The escape sequences in `text`, as their parameter text and final
/// byte. A two-byte escape gives an empty parameter text.
fn sequences(text: &str) -> Vec<(String, char)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(ESC) {
        let tail = &rest[at + 1..];
        let Some(body) = tail.strip_prefix('[') else {
            out.push((String::new(), tail.chars().next().unwrap_or(' ')));
            rest = tail;
            continue;
        };
        let end = body
            .find(|c: char| ('\x40'..='\x7e').contains(&c))
            .unwrap_or(body.len());
        let fin = body[end..].chars().next().unwrap_or(' ');
        out.push((body[..end].to_string(), fin));
        rest = &body[end..];
    }
    out
}

/// True when every escape in `text` is an SGR code that the painter
/// writes: reset, bold, dim, or a 24-bit or 256-colour foreground.
fn only_painter_codes(text: &str) -> bool {
    sequences(text).iter().all(|(params, fin)| {
        *fin == 'm'
            && (["0", "1", "2"].contains(&params.as_str())
                || params.starts_with("38;2;")
                || params.starts_with("38;5;"))
    })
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

/// Runs `kifune stats --offline` with `args` and `vars`.
fn run_full(home: &TempDir, args: &[&str], vars: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for name in COLOR_VARS {
        cmd.env_remove(name);
    }
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("KIFUNE_") || upper.starts_with("GH_") {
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
    cmd.output().expect("kifune runs")
}

/// Runs `kifune stats --offline` with `args` and `vars`, and returns stdout.
fn stats(home: &TempDir, args: &[&str], vars: &[(&str, &str)]) -> String {
    let out = run_full(home, args, vars);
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

/// 2026-12-01T12:00:00Z, as in `tests/stats_plan.rs`.
const CLOCK: Clock = Clock {
    now: 1_796_126_400,
    tz_offset_min: 480,
};

/// A cursor move up, a screen clear and the hidden-text code.
const HOSTILE: &str = "\x1b[1A\x1b[2J\x1b[8m";

fn boat_fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/boat")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// A live plan whose boat strings hold escapes. The login is the label
/// word `runs`, so the test also shows that data never takes a label
/// style.
fn hostile_plan() -> Plan {
    let limits: Limits = serde_json::from_str(&boat_fixture("limits-blocked.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&boat_fixture("me.json")).unwrap();
    let me: Me = serde_json::from_value(v["user"].clone()).unwrap();
    let base = plan::build(&limits, Some(&me), &[], CLOCK);
    Plan {
        login: Some("runs".into()),
        warning: Some(format!("boat says {HOSTILE}stop")),
        plan_key: Some(format!("box{HOSTILE}")),
        ..base
    }
}

fn hostile_report(section: PlanSection) -> stats::Report {
    let log = kifune::events::read(&fixtures().join("events.jsonl")).unwrap();
    let peer = PeerStatus {
        name: "kiwork".into(),
        state: PeerState::Stale,
        age_secs: Some(60),
        events: 3,
        notes: vec![Note::new(
            NoteCode::SshFailed,
            format!("ssh said {HOSTILE}failed runs"),
        )],
    };
    stats::Report {
        plan: Some(section),
        peers: vec![peer],
        ..stats::compute(&log, &Filter::default(), CLOCK)
    }
}

#[test]
fn boat_and_peer_escapes_never_reach_the_terminal() {
    let sections = [
        PlanSection::Live(Box::new(hostile_plan())),
        PlanSection::Unavailable {
            reason: format!("boat answered {HOSTILE}503"),
        },
    ];
    for section in sections {
        let r = hostile_report(section);
        for style in [Style::Sectioned, Style::Dense] {
            let plain = render::render(&r, style, Charset::Unicode);
            assert!(!plain.contains(ESC), "plain {style:?}: {plain}");
            assert!(plain.contains("ssh said"), "the peer line shows");
            for depth in [Depth::Truecolor, Depth::Ansi256] {
                let painted = paint(&plain, depth);
                assert!(only_painter_codes(&painted), "{style:?} {depth:?}");
                assert_eq!(strip(&painted), plain);
            }
        }
    }
}

#[test]
fn a_label_word_in_data_stays_plain() {
    let r = hostile_report(PlanSection::Live(Box::new(hostile_plan())));
    let plain = render::render(&r, Style::Sectioned, Charset::Unicode);
    let painted = paint(&plain, Depth::Ansi256);
    let account = painted.lines().find(|l| l.contains("account")).unwrap();
    assert!(account.contains("\x1b[0m runs  "), "{account:?}");
    let peer = painted.lines().find(|l| l.contains("ssh said")).unwrap();
    let note = &peer[peer.find("ssh said").unwrap()..];
    assert!(!note.contains(ESC), "{peer:?}");
}

#[test]
fn the_strip_helper_removes_any_escape() {
    assert_eq!(strip("a\x1b[1Ab\x1b[2Jc\x1b[8md\x1b[?25le\x1b7f"), "abcdef");
    assert!(!only_painter_codes("\x1b[1A"));
    assert!(!only_painter_codes("\x1b[8m"));
    assert!(only_painter_codes("\x1b[1m\x1b[38;5;74mx\x1b[0m"));
}

#[test]
fn card_and_publish_never_print_an_escape() {
    let home = home("card");
    let force = [("CLICOLOR_FORCE", "1"), ("FORCE_COLOR", "1")];
    let card = home.path().join("kifune-stats.svg");
    let path = card.to_string_lossy().to_string();
    let out = run_full(&home, &["--card", &path, "--color", "always"], &force);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.contains(&0x1b) && !out.stderr.contains(&0x1b));
    let svg = std::fs::read_to_string(&card).unwrap();
    let page = std::fs::read_to_string(card.with_extension("html")).unwrap();
    assert!(!svg.contains(ESC) && !page.contains(ESC));
    // No config names a github_user, so the publish stops before gh. Its
    // output still holds no escape.
    let args = ["--card", &path, "--publish", "--yes", "--color", "always"];
    let out = run_full(&home, &args, &force);
    assert!(!out.stdout.contains(&0x1b), "{:?}", out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.stderr.contains(&0x1b), "{err}");
}
