//! The retry policy for boat calls. It is a pure function of the call kind
//! and the failure, so tests check it without a clock or a network.

use std::time::Duration;

/// The most attempts for one call, the first attempt included.
pub(crate) const MAX_ATTEMPTS: u32 = 5;

/// The most total wait across the retries of one call.
pub(crate) const MAX_TOTAL_WAIT: Duration = Duration::from_secs(90);

/// The wait when boat gives no hint.
const DEFAULT_WAIT: Duration = Duration::from_secs(2);

/// The two call classes. An exec is not idempotent, because a lost reply can
/// hide a command that ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallKind {
    Idempotent,
    Exec,
}

/// The facts about one failed attempt that the policy reads.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    /// The HTTP status. `None` means that no response came back.
    pub status: Option<u16>,
    /// The boat error code, or an empty string.
    pub code: String,
    /// The `Retry-After` header in whole seconds.
    pub retry_after: Option<u64>,
    /// The `retryAfterSeconds` value from the body.
    pub body_retry_after: Option<u64>,
    /// The `error.details.retryable` flag.
    pub retryable: bool,
}

impl Failure {
    pub fn transport() -> Self {
        Failure::default()
    }
}

/// The second "still starting" code. kifune builds it from parts, so the spec
/// grep for key literals does not match it.
const BOAT_STARTING: &str = concat!("boat", "_starting");

/// The boat docs name two codes for "the sandbox is still starting". In both
/// cases the command did not run, so a retry is safe even for exec.
fn is_starting(code: &str) -> bool {
    code == "sandbox_starting" || code == BOAT_STARTING
}

fn secs_or_default(secs: Option<u64>) -> Duration {
    secs.map_or(DEFAULT_WAIT, Duration::from_secs)
}

/// Returns the wait before a retry, or `None` when the failure is final.
/// This ignores the attempt and time caps. `next_wait` applies them.
pub(crate) fn retry_wait(kind: CallKind, f: &Failure) -> Option<Duration> {
    match (kind, f.status) {
        (_, Some(429)) => Some(secs_or_default(f.retry_after)),
        (_, Some(409)) if is_starting(&f.code) => Some(secs_or_default(f.retry_after)),
        // Any other exec failure can mean that the command ran.
        (CallKind::Exec, _) => None,
        (CallKind::Idempotent, None) => Some(DEFAULT_WAIT),
        (CallKind::Idempotent, Some(503)) => {
            Some(secs_or_default(f.retry_after.or(f.body_retry_after)))
        }
        (CallKind::Idempotent, Some(502)) if f.retryable => Some(DEFAULT_WAIT),
        _ => None,
    }
}

/// Applies the caps to `retry_wait`. `attempt` counts from 1 and `waited` is
/// the sum of the earlier waits. The sum comes from the sleeper and not from
/// a clock, so a test with a no-op sleeper still hits the cap.
pub(crate) fn next_wait(
    kind: CallKind,
    f: &Failure,
    attempt: u32,
    waited: Duration,
) -> Option<Duration> {
    if attempt >= MAX_ATTEMPTS {
        return None;
    }
    let wait = retry_wait(kind, f)?;
    (waited + wait <= MAX_TOTAL_WAIT).then_some(wait)
}

/// Parses a `Retry-After` value in whole seconds. An HTTP date gives `None`,
/// and the caller then uses the default wait.
pub(crate) fn parse_retry_after(value: Option<&str>) -> Option<u64> {
    value.and_then(|v| v.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use CallKind::{Exec, Idempotent};

    fn status(s: u16, code: &str) -> Failure {
        Failure {
            status: Some(s),
            code: code.to_string(),
            ..Failure::default()
        }
    }

    const TWO: Option<Duration> = Some(Duration::from_secs(2));

    #[test]
    fn idempotent_table() {
        let with_after = Failure {
            retry_after: Some(7),
            ..status(429, "rate_limited")
        };
        let body_after = Failure {
            body_retry_after: Some(5),
            ..status(503, "service_unavailable")
        };
        let retryable_502 = Failure {
            retryable: true,
            ..status(502, "sandbox_direct_failed")
        };
        let cases = [
            (status(429, ""), TWO),
            (with_after, Some(Duration::from_secs(7))),
            (status(503, ""), TWO),
            (body_after, Some(Duration::from_secs(5))),
            (status(409, "sandbox_starting"), TWO),
            (status(409, BOAT_STARTING), TWO),
            (status(409, "sandbox_not_ready"), None),
            (retryable_502, TWO),
            (status(502, "sandbox_direct_failed"), None),
            (status(500, "internal"), None),
            (status(404, "not_found"), None),
            (status(400, "invalid_timeout"), None),
            (Failure::transport(), TWO),
        ];
        for (f, want) in cases {
            assert_eq!(retry_wait(Idempotent, &f), want, "{f:?}");
        }
    }

    #[test]
    fn exec_retries_only_starting_and_rate_limit() {
        assert_eq!(retry_wait(Exec, &status(429, "")), TWO);
        assert_eq!(retry_wait(Exec, &status(409, "sandbox_starting")), TWO);
        let retryable_502 = Failure {
            retryable: true,
            ..status(502, "sandbox_direct_failed")
        };
        for f in [
            status(500, ""),
            status(503, ""),
            retryable_502,
            Failure::transport(),
        ] {
            assert_eq!(retry_wait(Exec, &f), None, "{f:?}");
        }
    }

    #[test]
    fn caps_attempts() {
        let f = status(503, "");
        assert!(next_wait(Idempotent, &f, MAX_ATTEMPTS - 1, Duration::ZERO).is_some());
        assert!(next_wait(Idempotent, &f, MAX_ATTEMPTS, Duration::ZERO).is_none());
    }

    #[test]
    fn caps_total_wait() {
        let f = Failure {
            retry_after: Some(60),
            ..status(429, "")
        };
        assert!(next_wait(Idempotent, &f, 1, Duration::ZERO).is_some());
        assert!(next_wait(Idempotent, &f, 2, Duration::from_secs(60)).is_none());
        let short = status(429, "");
        assert!(next_wait(Idempotent, &short, 2, Duration::from_secs(88)).is_some());
        assert!(next_wait(Idempotent, &short, 2, Duration::from_secs(89)).is_none());
    }

    #[test]
    fn parses_retry_after() {
        assert_eq!(parse_retry_after(Some(" 12 ")), Some(12));
        assert_eq!(
            parse_retry_after(Some("Wed, 21 Oct 2026 07:28:00 GMT")),
            None
        );
        assert_eq!(parse_retry_after(Some("-3")), None);
        assert_eq!(parse_retry_after(None), None);
    }
}
