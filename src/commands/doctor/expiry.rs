//! The boat key expiry for `doctor`. It reads `boat api-key list --json`
//! through the boat CLI and finds the stored key by its prefix and last four
//! characters, as `kifune init` does. Each failure gives `None`, so doctor
//! skips the check quietly when the CLI is absent or signed out.

use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

use crate::boatcli::{KeyInfo, ProcessBoatCli};
use crate::t3::{hide_window, run_captured};

/// A key list reads one API page. Doctor must not hang on a slow CLI.
const LIST_TIMEOUT: Duration = Duration::from_secs(20);

/// The expiry of one boat key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyExpiry {
    Never,
    /// Unix seconds.
    At(u64),
}

/// Runs the live boat CLI and returns the expiry of `secret`.
pub fn live(secret: &str) -> Option<KeyExpiry> {
    let boat = ProcessBoatCli::discover()?;
    let mut cmd = Command::new(boat.exe());
    cmd.args(["api-key", "list", "--json"])
        .env("BOAT_NO_UPDATE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let out = run_captured(cmd, LIST_TIMEOUT).ok()??;
    if !out.status.success() {
        return None;
    }
    find(&out.stdout, secret)
}

/// Finds `secret` in the `boat api-key list --json` text. The secret never
/// leaves this function.
pub fn find(text: &str, secret: &str) -> Option<KeyExpiry> {
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    let keys = v.get("apiKeys")?.as_array()?;
    let field = |k: &Value, name: &str| {
        k.get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let key = keys.iter().find(|k| {
        KeyInfo {
            prefix: field(k, "keyPrefix"),
            last_four: field(k, "keyLastFour"),
            ..KeyInfo::default()
        }
        .matches_secret(secret)
    })?;
    if key.get("neverExpires").and_then(Value::as_bool) == Some(true) {
        return Some(KeyExpiry::Never);
    }
    parse_rfc3339(key.get("expiresAt")?.as_str()?).map(KeyExpiry::At)
}

/// Parses `YYYY-MM-DDTHH:MM:SS[.fff]Z` into Unix seconds. boat writes UTC
/// with a `Z`. Another offset gives `None`.
pub fn parse_rfc3339(text: &str) -> Option<u64> {
    let text = text.trim().strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let time = time.split_once('.').map_or(time, |(t, _)| t);
    let num = |s: &str| s.parse::<u64>().ok();
    let d: Vec<u64> = date.split('-').map(num).collect::<Option<_>>()?;
    let t: Vec<u64> = time.split(':').map(num).collect::<Option<_>>()?;
    let ([y, m, day], [hh, mm, ss]) = (d.as_slice(), t.as_slice()) else {
        return None;
    };
    if !(1..=12).contains(m) || !(1..=31).contains(day) || *hh > 23 || *mm > 59 || *ss > 60 {
        return None;
    }
    let days = days_from_civil(*y, *m, *day)?;
    Some(days * 86_400 + hh * 3_600 + mm * 60 + ss)
}

/// Formats Unix seconds as `YYYY-MM-DD` (UTC).
pub fn format_date(unix: u64) -> String {
    let (y, m, d) = civil_from_days(unix / 86_400);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01. The algorithm is Howard Hinnant's
/// `days_from_civil`, limited to dates from 1970 on.
fn days_from_civil(y: u64, m: u64, d: u64) -> Option<u64> {
    let y = if m <= 2 { y.checked_sub(1)? } else { y };
    let era = y / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe).checked_sub(719_468)
}

/// The inverse of `days_from_civil`.
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + u64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_round_trips_through_the_date() {
        let t = parse_rfc3339("2026-12-08T06:20:05.283Z").unwrap();
        assert_eq!(t, 1_796_710_805);
        assert_eq!(format_date(t), "2026-12-08");
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(format_date(951_782_400), "2000-02-29");
        assert_eq!(parse_rfc3339("2026-12-08T06:20:05+08:00"), None);
        assert_eq!(parse_rfc3339("2026-13-08T06:20:05Z"), None);
        assert_eq!(parse_rfc3339("garbage"), None);
    }

    fn list(expires: &str, never: bool) -> String {
        format!(
            r#"{{"apiKeys":[{{"id":"k1","keyPrefix":"boat_K000001","keyLastFour":"zzzz","expiresAt":"2026-01-01T00:00:00Z","neverExpires":false}},
{{"id":"k2","keyPrefix":"boat_K000002","keyLastFour":"0002","expiresAt":{expires},"neverExpires":{never}}}]}}"#
        )
    }

    #[test]
    fn find_matches_prefix_and_last_four() {
        let secret = format!("boat_K000002{}0002", "x".repeat(46));
        let text = list("\"2026-12-08T06:20:05.283Z\"", false);
        assert_eq!(find(&text, &secret), Some(KeyExpiry::At(1_796_710_805)));
        assert_eq!(find(&list("null", true), &secret), Some(KeyExpiry::Never));
        assert_eq!(find(&list("null", false), &secret), None);
        let other = format!("boat_K000003{}0003", "x".repeat(46));
        assert_eq!(find(&text, &other), None);
        assert_eq!(find("not json", &secret), None);
    }
}
