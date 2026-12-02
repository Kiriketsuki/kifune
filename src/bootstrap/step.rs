//! Runs one remote step and turns any failure into `Error::Step`.
//!
//! Every detail text passes through `clean_detail`. It drops invisible
//! characters, then `Secrets::scrub` masks the GitHub token, the pairing
//! credential and anything `redact` knows, then it cuts the text.

use std::collections::BTreeMap;

use crate::boat::{BoatApi, ExecRequest, ExecResult};
use crate::error::{Error, redact};
use crate::events;

/// How many lines of output a step error keeps.
const TAIL_LINES: usize = 20;

const MASK: &str = "***";

/// The longest detail, in characters, that a step error keeps. A boat
/// message can be huge, and the full text reached the terminal and the MCP
/// reply before this bound.
pub const MAX_DETAIL_CHARS: usize = 1000;

/// The most characters of each output tail that a failed exec shows. Two
/// tails and the status fit in `MAX_DETAIL_CHARS`, so the head cut of the
/// detail never drops the last lines of a tail.
const MAX_TAIL_CHARS: usize = 450;

/// The secret values of one `up` run. The struct has no `Debug`, so the
/// values cannot print through `{:?}`.
#[derive(Default)]
pub struct Secrets(Vec<String>);

impl Secrets {
    pub fn add(&mut self, value: &str) {
        if !value.is_empty() {
            self.0.push(value.to_string());
        }
    }

    pub fn scrub(&self, text: &str) -> String {
        let masked = self
            .0
            .iter()
            .fold(text.to_string(), |acc, s| acc.replace(s.as_str(), MASK));
        redact(&masked)
    }
}

/// Which output streams a failed step may show. The `pair` step prints
/// the credential on stdout, so it shows stderr only.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Both,
    StderrOnly,
}

/// Cleans, scrubs and cuts one error text for a step error.
///
/// The clean step runs before the scrub. So an invisible character inside
/// a secret cannot split it past the literal scrub, and a bidi mark cannot
/// reorder the text in a terminal. With `keep_lines`, each line feed stays,
/// so an exec tail stays readable. The cut to `MAX_DETAIL_CHARS` runs
/// after the scrub, so it never splits a secret before the scrub sees it.
pub fn clean_detail(text: &str, secrets: &Secrets, keep_lines: bool) -> String {
    let clean = if keep_lines {
        events::prepare_lines(text)
    } else {
        events::prepare(text)
    };
    let masked = secrets.scrub(&clean);
    masked.trim().chars().take(MAX_DETAIL_CHARS).collect()
}

/// Builds a step error with a clean detail. The detail keeps its line
/// feeds.
pub fn fail(step: &str, detail: &str, secrets: &Secrets) -> Error {
    Error::Step {
        step: step.to_string(),
        detail: clean_detail(detail, secrets, true),
    }
}

/// Wraps any error as a step error. A `Step` error from a helper, such as
/// `wait_ready`, keeps its lines and takes the name of this step. Any
/// other error is one line of API or tool text, so the clean step turns
/// each line break in it into a space.
pub fn wrap(step: &str, err: Error, secrets: &Secrets) -> Error {
    let (detail, keep_lines) = match err {
        Error::Step { detail, .. } => (detail, true),
        other => (other.to_string(), false),
    };
    Error::Step {
        step: step.to_string(),
        detail: clean_detail(&detail, secrets, keep_lines),
    }
}

/// Cleans and scrubs the last lines of one exec output, then cuts it to
/// `MAX_TAIL_CHARS`. The clean and the scrub see the whole tail, and the
/// cut runs last. So the cut cannot split a secret or part a mask key from
/// its value.
fn clean_tail(text: &str, secrets: &Secrets) -> String {
    // The escape strip runs first, so a colour code inside a token does
    // not turn into a space that splits it.
    let plain = events::strip_escapes(&tail(text, TAIL_LINES));
    let masked = secrets.scrub(&events::prepare_lines_whole(&plain));
    last_chars(masked.trim(), MAX_TAIL_CHARS)
}

/// Keeps the last `max` characters of `text`. The text is already masked,
/// so the cut is safe anywhere. When it shortens the text, it drops the
/// first, partial word if the kept text holds any whitespace.
fn last_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let kept: String = text.chars().skip(count - max).collect();
    match kept.find(char::is_whitespace) {
        Some(at) => kept[at..].trim_start().to_string(),
        None => kept,
    }
}

/// Returns the last `n` lines of `text`, trimmed.
pub fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join("\n")
}

/// Describes a failed exec: the exit code or the timeout, then the output
/// tails. Each tail is clean and scrubbed with `secrets` before its cut.
pub fn exec_detail(out: &ExecResult, show: Show, secrets: &Secrets) -> String {
    let status = match (out.timed_out, out.exit_code) {
        (true, _) => "timed out".to_string(),
        (false, Some(code)) => format!("exit code {code}"),
        (false, None) => "no exit code".to_string(),
    };
    let mut parts = vec![status];
    if !out.stderr.trim().is_empty() {
        parts.push(format!("stderr: {}", clean_tail(&out.stderr, secrets)));
    }
    if show == Show::Both && !out.stdout.trim().is_empty() {
        parts.push(format!("stdout: {}", clean_tail(&out.stdout, secrets)));
    }
    parts.join(". ")
}

/// One remote exec for a named step.
pub struct Exec<'a> {
    pub step: &'a str,
    pub command: String,
    pub timeout_seconds: u32,
    pub env: BTreeMap<String, String>,
    pub show: Show,
}

impl<'a> Exec<'a> {
    pub fn new(step: &'a str, command: String, timeout_seconds: u32) -> Self {
        Exec {
            step,
            command,
            timeout_seconds,
            env: BTreeMap::new(),
            show: Show::Both,
        }
    }
}

/// Runs `e` on sandbox `id`. A transport error, a timeout and a non-zero
/// exit all fail the step. boat returns `Ok` for a non-zero exit, so the
/// check here is the only one.
pub fn run(
    boat: &dyn BoatApi,
    id: &str,
    e: Exec<'_>,
    secrets: &Secrets,
) -> crate::Result<ExecResult> {
    let req = ExecRequest {
        command: e.command,
        cwd: None,
        env: e.env,
        timeout_seconds: e.timeout_seconds,
        detached: false,
    };
    let out = boat
        .exec(id, &req)
        .map_err(|err| wrap(e.step, err, secrets))?;
    if out.timed_out || out.exit_code != Some(0) {
        return Err(fail(e.step, &exec_detail(&out, e.show, secrets), secrets));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_last_lines() {
        let text: String = (1..=30).map(|i| format!("l{i}\n")).collect();
        let t = tail(&text, 20);
        assert!(t.starts_with("l11\n"), "{t}");
        assert!(t.ends_with("l30"), "{t}");
    }

    #[test]
    fn scrub_masks_every_secret() {
        let mut s = Secrets::default();
        s.add("tok-1");
        s.add("cred-2");
        s.add("");
        assert_eq!(s.scrub("a tok-1 b cred-2"), "a *** b ***");
    }

    #[test]
    fn detail_hides_stdout_for_stderr_only() {
        let out = ExecResult {
            exit_code: Some(1),
            stdout: "secret json".into(),
            stderr: "boom".into(),
            ..ExecResult::default()
        };
        assert_eq!(
            exec_detail(&out, Show::StderrOnly, &Secrets::default()),
            "exit code 1. stderr: boom"
        );
        let both = exec_detail(&out, Show::Both, &Secrets::default());
        assert!(both.contains("stdout: secret json"), "{both}");
    }

    #[test]
    fn fail_drops_a_split_secret_and_keeps_lines() {
        let mut s = Secrets::default();
        s.add("plain-fake-signin-value-77");
        let detail = "line1\r\nbad plain-fake\u{200B}-signin-value-77 \u{202E}end";
        match fail("settings", detail, &s) {
            Error::Step { detail, .. } => assert_eq!(detail, "line1 \nbad *** end"),
            other => panic!("{other}"),
        }
    }

    #[test]
    fn wrap_flattens_an_api_error() {
        let err = Error::Boat {
            status: 500,
            code: "internal".into(),
            message: "a\nb\u{FEFF}c".into(),
        };
        match wrap("host", err, &Secrets::default()) {
            Error::Step { step, detail } => {
                assert_eq!(step, "host");
                assert_eq!(detail, "boat API error 500 internal: a bc");
            }
            other => panic!("{other}"),
        }
    }

    #[test]
    fn a_huge_step_detail_is_cut() {
        let detail = "word ".repeat(10_000);
        match fail("install-t3", &detail, &Secrets::default()) {
            Error::Step { detail, .. } => {
                assert_eq!(detail.chars().count(), MAX_DETAIL_CHARS);
            }
            other => panic!("{other}"),
        }
    }

    /// Long lines must not push the last lines of a tail out of the cut.
    #[test]
    fn exec_detail_keeps_the_end_of_each_long_tail() {
        let long = |last: &str| format!("{}\n{last}", "x ".repeat(2000));
        let out = ExecResult {
            exit_code: Some(1),
            stdout: long("stdout end"),
            stderr: long("stderr end"),
            ..ExecResult::default()
        };
        match fail(
            "install-t3",
            &exec_detail(&out, Show::Both, &Secrets::default()),
            &Secrets::default(),
        ) {
            Error::Step { detail, .. } => {
                assert!(detail.starts_with("exit code 1. stderr: "), "{detail}");
                assert!(detail.contains("stderr end. stdout: "), "{detail}");
                assert!(detail.ends_with("stdout end"), "{detail}");
            }
            other => panic!("{other}"),
        }
    }

    /// The cut falls between a mask key and its value. The scrub must run
    /// first, or the value passes with no key in front of it.
    #[test]
    fn a_tail_cut_cannot_part_a_pairing_code_from_its_key() {
        let value = "PAIRVALUE7731";
        for pad in 0..40 {
            let stderr = format!("pairing_code: {value} {}", "z ".repeat(215 + pad));
            let out = ExecResult {
                exit_code: Some(1),
                stderr,
                ..ExecResult::default()
            };
            let detail = exec_detail(&out, Show::Both, &Secrets::default());
            assert!(!detail.contains("VALUE7731"), "pad {pad}: {detail}");
        }
    }

    /// One long line with no line feed must still show its end.
    #[test]
    fn a_long_single_line_tail_still_shows_its_end() {
        let out = ExecResult {
            exit_code: Some(1),
            stderr: format!("{}final error", "x ".repeat(5000)),
            ..ExecResult::default()
        };
        let detail = exec_detail(&out, Show::Both, &Secrets::default());
        assert!(detail.ends_with("x final error"), "{detail}");
    }

    /// A line with no whitespace must still show its end.
    #[test]
    fn a_long_line_with_no_whitespace_still_shows_its_end() {
        let out = ExecResult {
            exit_code: Some(1),
            stderr: format!("{}END", "x".repeat(6000)),
            ..ExecResult::default()
        };
        let detail = exec_detail(&out, Show::Both, &Secrets::default());
        assert!(detail.ends_with("xEND"), "{detail}");
        assert!(detail.len() > 400, "{detail}");
    }

    /// A pairing code at each position near the old 4096 window edge must
    /// stay masked.
    #[test]
    fn a_pairing_code_at_the_window_edge_stays_masked() {
        // The 450 cut sweeps over the key and the value, so some cuts keep
        // the value without its key. Only a mask before the cut hides it.
        for m in 420..450 {
            let stderr = format!(
                "{}pairing_code: AB12CD34 {}",
                "y ".repeat(300),
                "z".repeat(m)
            );
            let out = ExecResult {
                exit_code: Some(1),
                stderr,
                ..ExecResult::default()
            };
            let detail = exec_detail(&out, Show::Both, &Secrets::default());
            assert!(!detail.contains("AB12CD34"), "m {m}: {detail}");
        }
    }

    /// A colour code inside a token must not split it.
    #[test]
    fn a_colour_code_inside_a_token_in_a_tail_is_masked() {
        let token = format!("ghp_{}", "a".repeat(36));
        let out = ExecResult {
            exit_code: Some(1),
            stderr: format!("bad {}\u{1b}[0m{} end", &token[..14], &token[14..]),
            ..ExecResult::default()
        };
        let detail = exec_detail(&out, Show::Both, &Secrets::default());
        assert!(detail.ends_with("bad *** end"), "{detail}");
    }

    #[test]
    fn last_chars_drops_the_split_first_word() {
        assert_eq!(last_chars("short", 10), "short");
        assert_eq!(last_chars("secretvalue tail end", 12), "tail end");
        assert_eq!(last_chars("nospaceatall", 4), "tall");
    }

    #[test]
    fn wrap_keeps_inner_step_detail() {
        let inner = Error::Step {
            step: "wait_ready".into(),
            detail: "not ready".into(),
        };
        match wrap("wait-ready", inner, &Secrets::default()) {
            Error::Step { step, detail } => {
                assert_eq!(
                    (step.as_str(), detail.as_str()),
                    ("wait-ready", "not ready")
                );
            }
            other => panic!("{other}"),
        }
    }
}
