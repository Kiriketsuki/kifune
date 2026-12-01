//! Local days, weekdays and streaks from unix seconds and a UTC offset.
//! std has no calendar, so this module carries the civil-date formula.

const SECS_PER_DAY: i64 = 86_400;

/// Returns the local day number (days since 1970-01-01) of unix time `at`
/// at UTC offset `offset_min`.
pub fn local_day(at: u64, offset_min: i32) -> i64 {
    let local = i64::try_from(at)
        .unwrap_or(i64::MAX)
        .saturating_add(i64::from(offset_min) * 60);
    local.div_euclid(SECS_PER_DAY)
}

/// Returns the local hour (0 to 23) of unix time `at`.
pub fn local_hour(at: u64, offset_min: i32) -> usize {
    let local = i64::try_from(at)
        .unwrap_or(i64::MAX)
        .saturating_add(i64::from(offset_min) * 60);
    usize::try_from(local.rem_euclid(SECS_PER_DAY) / 3600).unwrap_or(0)
}

/// Returns the weekday of day number `day`, with Monday as 0. Day 0,
/// 1970-01-01, was a Thursday.
pub fn weekday(day: i64) -> usize {
    usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0)
}

/// Returns `YYYY-MM-DD` for day number `day`. The formula is the
/// days-to-civil algorithm by Howard Hinnant.
pub fn date_text(day: i64) -> String {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Parses `YYYY-MM-DD` to a day number. The inverse of `date_text`.
pub fn parse_date(text: &str) -> Option<i64> {
    let mut parts = text.trim().splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(1970..=9999).contains(&y) {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let day = era * 146_097 + doe - 719_468;
    // A day past the end of the month rolls into the next month. The round
    // trip catches it.
    (date_text(day) == text.trim()).then_some(day)
}

/// How many weeks a weekly trend shows, the current week included.
pub const TREND_WEEKS: i64 = 8;

/// The longest `--since <n>d` window, in days.
pub const MAX_SINCE_DAYS: i64 = 3650;

/// Returns the day number of the Monday of the week that holds `day`.
pub fn week_start(day: i64) -> i64 {
    day - weekday(day) as i64
}

/// Returns the Mondays of a weekly trend, oldest first. The trend starts at
/// the week of `first`, but at most `TREND_WEEKS` weeks before the week of
/// `today`, and ends at the week of `today`. No data gives no weeks.
pub fn trend_weeks(first: Option<i64>, today: i64) -> Vec<i64> {
    let Some(first) = first else {
        return Vec::new();
    };
    let end = week_start(today).max(week_start(first));
    let start = week_start(first).max(end - 7 * (TREND_WEEKS - 1));
    (0..)
        .map(|i| start + 7 * i)
        .take_while(|w| *w <= end)
        .collect()
}

/// Parses a `--since` value: `all`, `<n>d` or `YYYY-MM-DD`. `all` gives
/// `Some(None)`. `<n>d` keeps the last `n` local days, today included.
/// A bad value gives `None`.
pub fn parse_since(text: &str, today: i64) -> Option<Option<i64>> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("all") {
        return Some(None);
    }
    if let Some(n) = t.strip_suffix('d').and_then(|n| n.parse::<i64>().ok()) {
        return (1..=MAX_SINCE_DAYS)
            .contains(&n)
            .then_some(Some(today - (n - 1)));
    }
    parse_date(t).map(Some)
}

/// The current and the longest run of back-to-back active days.
#[derive(serde::Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Streaks {
    /// The run that ends today, or yesterday when today has no run yet.
    pub current: u64,
    pub longest: u64,
}

/// Computes the streaks of the sorted, distinct day numbers `days`.
pub fn streaks(days: &[i64], today: i64) -> Streaks {
    let runs = days
        .iter()
        .fold(Vec::<(i64, u64)>::new(), |acc, &d| match acc.split_last() {
            Some((&(last, len), rest)) if d == last + 1 => {
                rest.iter().copied().chain([(d, len + 1)]).collect()
            }
            _ => acc.into_iter().chain([(d, 1)]).collect(),
        });
    let longest = runs.iter().map(|r| r.1).max().unwrap_or(0);
    let current = runs
        .last()
        .filter(|(end, _)| *end == today || *end == today - 1)
        .map_or(0, |r| r.1);
    Streaks { current, longest }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates() {
        assert_eq!(date_text(0), "1970-01-01");
        assert_eq!(date_text(20_423), "2025-12-01");
        assert_eq!(parse_date("2025-12-01"), Some(20_423));
        assert_eq!(
            parse_date("2024-02-29").map(date_text).as_deref(),
            Some("2024-02-29")
        );
        assert_eq!(parse_date("2025-02-29"), None);
        assert_eq!(parse_date("2025-13-01"), None);
        assert_eq!(parse_date("nope"), None);
        assert_eq!(weekday(0), 3, "a Thursday");
        assert_eq!(weekday(20_423), 0, "2025-12-01 is a Monday");
    }

    #[test]
    fn local_time_shifts_the_day_and_hour() {
        let at = 1_764_547_200; // 2025-12-01T00:00:00Z
        assert_eq!(local_day(at, 0), 20_423);
        assert_eq!(local_day(at - 1, 480), 20_423, "07:59 local in UTC+8");
        assert_eq!(local_hour(at, 480), 8);
        assert_eq!(local_day(at, -60), 20_422);
        assert_eq!(local_hour(at, -60), 23);
    }

    #[test]
    fn streaks_by_hand() {
        let s = streaks(&[1, 2, 3, 7, 8, 10], 11);
        assert_eq!(
            s,
            Streaks {
                current: 1,
                longest: 3
            }
        );
        assert_eq!(streaks(&[1, 2], 5).current, 0);
        assert_eq!(streaks(&[], 5), Streaks::default());
    }

    #[test]
    fn weeks_and_since_windows() {
        // 2025-12-01 is a Monday, day 20_423.
        assert_eq!(week_start(20_429), 20_423);
        assert_eq!(week_start(20_423), 20_423);
        assert_eq!(trend_weeks(None, 20_429), Vec::<i64>::new());
        assert_eq!(trend_weeks(Some(20_420), 20_429), vec![20_416, 20_423]);
        let long = trend_weeks(Some(0), 20_429);
        assert_eq!(long.len(), TREND_WEEKS as usize);
        assert_eq!(long.last(), Some(&20_423));
        assert_eq!(parse_since("all", 100), Some(None));
        assert_eq!(parse_since("7d", 100), Some(Some(94)));
        assert_eq!(parse_since("30d", 100), Some(Some(71)));
        assert_eq!(parse_since("0d", 100), None);
        assert_eq!(parse_since("2025-12-01", 100), Some(Some(20_423)));
        assert_eq!(parse_since("week", 100), None);
    }
}
