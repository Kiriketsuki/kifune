//! Local days, weekdays and streaks from unix seconds and a UTC offset.
//! std has no calendar, so this module carries the civil-date formula.

const SECS_PER_DAY: i64 = 86_400;

/// Returns the local day number (days since 1970-01-01) of unix time `at`
/// at UTC offset `offset_min`.
pub fn local_day(at: u64, offset_min: i32) -> i64 {
    let local = i64::try_from(at).unwrap_or(i64::MAX) + i64::from(offset_min) * 60;
    local.div_euclid(SECS_PER_DAY)
}

/// Returns the local hour (0 to 23) of unix time `at`.
pub fn local_hour(at: u64, offset_min: i32) -> usize {
    let local = i64::try_from(at).unwrap_or(i64::MAX) + i64::from(offset_min) * 60;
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
}
