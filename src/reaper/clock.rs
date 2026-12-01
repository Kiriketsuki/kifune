//! Unix time helpers. boat sends UTC timestamps as RFC 3339 strings, and
//! state stores unix seconds. The crate has no date library, so this file
//! converts the one format that boat sends.

use std::time::UNIX_EPOCH;

/// Returns the current unix time in seconds. A clock before 1970 gives 0.
pub fn now_secs() -> u64 {
    UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs())
}

/// Parses `YYYY-MM-DDTHH:MM:SS[.frac](Z|+HH:MM|-HH:MM)` to unix seconds.
/// It drops the fraction. It returns `None` for any other shape and for a
/// time before 1970.
pub fn parse_rfc3339(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.len() < 20 || !s.is_ascii() {
        return None;
    }
    let (date, rest) = s.split_at(10);
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let (time, zone) = rest.split_at(8);
    let days = civil_days(date)?;
    let secs = time_secs(time)?;
    let offset = zone_offset(skip_fraction(zone))?;
    let total = days.checked_mul(86_400)? + secs - offset;
    u64::try_from(total).ok()
}

/// Parses `YYYY-MM-DD` to days since 1970-01-01.
fn civil_days(date: &str) -> Option<i64> {
    let b = date.as_bytes();
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year = num(&date[0..4])?;
    let month = num(&date[5..7])?;
    let day = num(&date[8..10])?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// Howard Hinnant's `days_from_civil`. It counts days from 1970-01-01 in
/// the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses `HH:MM:SS` to seconds. A leap second of 60 is accepted.
fn time_secs(time: &str) -> Option<i64> {
    let b = time.as_bytes();
    if b[2] != b':' || b[5] != b':' {
        return None;
    }
    let (h, m, s) = (num(&time[0..2])?, num(&time[3..5])?, num(&time[6..8])?);
    if h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some(h * 3600 + m * 60 + s)
}

fn skip_fraction(zone: &str) -> &str {
    match zone.strip_prefix('.') {
        Some(frac) => frac.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => zone,
    }
}

/// Returns the zone offset in seconds east of UTC.
fn zone_offset(zone: &str) -> Option<i64> {
    if zone.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match zone.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hm = &zone[1..];
    if hm.len() != 5 || hm.as_bytes()[2] != b':' {
        return None;
    }
    Some(sign * (num(&hm[0..2])? * 3600 + num(&hm[3..5])? * 60))
}

/// Parses a run of ASCII digits. A sign or any other char gives `None`.
fn num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_and_known_times() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(
            parse_rfc3339("2026-12-01T03:19:29.774Z"),
            Some(1_796_095_169)
        );
    }

    #[test]
    fn offsets_shift_to_utc() {
        let utc = parse_rfc3339("2026-12-01T03:00:00Z");
        assert_eq!(parse_rfc3339("2026-12-01T11:00:00+08:00"), utc);
        assert_eq!(parse_rfc3339("2026-11-30T22:30:00.5-04:30"), utc);
    }

    #[test]
    fn bad_shapes_give_none() {
        for s in [
            "",
            "2026-12-01",
            "2026-13-01T00:00:00Z",
            "2026-12-01T24:00:00Z",
            "2026-12-01T00:00:00",
            "2026-12-01T00:00:00+0800",
            "1969-12-31T23:59:59Z",
            "2026/12/01T00:00:00Z",
            "2026-12-01T00:00:00Zjunk",
            "２026-12-01T00:00:00Z",
        ] {
            assert_eq!(parse_rfc3339(s), None, "{s:?}");
        }
    }
}
