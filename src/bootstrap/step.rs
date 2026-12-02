//! Runs one remote step and turns any failure into `Error::Step`.
//!
//! Every detail text passes through `Secrets::scrub`, which masks the
//! GitHub token, the pairing credential and anything `redact` knows.

use std::collections::BTreeMap;

use crate::boat::{BoatApi, ExecRequest, ExecResult};
use crate::error::{Error, redact};
use crate::events;

/// How many lines of output a step error keeps.
const TAIL_LINES: usize = 20;

const MASK: &str = "***";

/// The longest detail, in characters, that `wrap_remote` keeps. A boat
/// message can be huge, and the full text reached the terminal and the MCP
/// reply before this bound.
pub const MAX_DETAIL_CHARS: usize = 1000;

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

/// Builds a step error with a scrubbed detail.
pub fn fail(step: &str, detail: &str, secrets: &Secrets) -> Error {
    Error::Step {
        step: step.to_string(),
        detail: secrets.scrub(detail),
    }
}

/// Wraps any error as a step error. A `Step` error from a helper, such as
/// `wait_ready`, keeps its detail and takes the name of this step.
pub fn wrap(step: &str, err: Error, secrets: &Secrets) -> Error {
    let detail = match err {
        Error::Step { detail, .. } => detail,
        other => other.to_string(),
    };
    fail(step, &detail, secrets)
}

/// Wraps an error whose text comes from a remote service, such as the boat
/// create error. `events::prepare` cuts the text and drops each invisible
/// and control character before the scrub. So an invisible character
/// inside a secret cannot split it past the literal scrub, and a bidi mark
/// cannot reorder the text in a terminal. The detail is then cut to
/// `MAX_DETAIL_CHARS`. The cut runs after the scrub, so it never splits a
/// secret before the scrub sees it.
pub fn wrap_remote(step: &str, err: Error, secrets: &Secrets) -> Error {
    let detail = match err {
        Error::Step { detail, .. } => detail,
        other => other.to_string(),
    };
    let masked = secrets.scrub(&events::prepare(&detail));
    Error::Step {
        step: step.to_string(),
        detail: masked.trim().chars().take(MAX_DETAIL_CHARS).collect(),
    }
}

/// Returns the last `n` lines of `text`, trimmed.
pub fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join("\n")
}

/// Describes a failed exec: the exit code or the timeout, then the output tails.
pub fn exec_detail(out: &ExecResult, show: Show) -> String {
    let status = match (out.timed_out, out.exit_code) {
        (true, _) => "timed out".to_string(),
        (false, Some(code)) => format!("exit code {code}"),
        (false, None) => "no exit code".to_string(),
    };
    let mut parts = vec![status];
    if !out.stderr.trim().is_empty() {
        parts.push(format!("stderr: {}", tail(&out.stderr, TAIL_LINES)));
    }
    if show == Show::Both && !out.stdout.trim().is_empty() {
        parts.push(format!("stdout: {}", tail(&out.stdout, TAIL_LINES)));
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
        return Err(fail(e.step, &exec_detail(&out, e.show), secrets));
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
            exec_detail(&out, Show::StderrOnly),
            "exit code 1. stderr: boom"
        );
        let both = exec_detail(&out, Show::Both);
        assert!(both.contains("stdout: secret json"), "{both}");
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
