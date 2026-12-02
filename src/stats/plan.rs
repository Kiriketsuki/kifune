//! The `Plan` section of `kifune stats`: the boat plan quota, the burn rate
//! and a run-out forecast, from `GET /limits` and `GET /me`.
//!
//! `build` is pure. The command reads the two calls and passes the
//! replies, the event log and the clock. Hours and dollars become whole
//! seconds and micro-USD here, so the report holds no float.

use serde::Serialize;

use super::Clock;
use super::calendar;
use super::email;
use super::runs;
use crate::boat::account::{Block, Limits, Me, PlanIncluded, StartWindow, UNKNOWN_WINDOW};
use crate::events::Event;
use crate::reaper::parse_rfc3339;

const DAY: u64 = 86_400;

/// The shortest period time that the average divides by. It stops the
/// first minutes of a period from giving a huge rate.
const MIN_ELAPSED: u64 = 3_600;

/// What `kifune stats` knows about the plan. `--json` prints it under
/// `plan`, tagged by `status`.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PlanSection {
    /// The live plan from boat.
    Live(Box<Plan>),
    /// The call failed or timed out. The text report prints one line.
    Unavailable {
        #[serde(serialize_with = "email::masked")]
        reason: String,
    },
    /// `--offline`, or no config or key. The text report prints nothing.
    Skipped {
        #[serde(serialize_with = "email::masked")]
        reason: String,
    },
}

/// When the included hours run out at one rate.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Forecast {
    /// No hours are left.
    Exhausted,
    /// The hours run out on `date`, a local date, before the period ends.
    RunsOut { date: String },
    /// The hours last past the period end.
    LastsPastPeriodEnd,
    /// boat sent no quota, rate or period end.
    Unknown,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct StartWindows {
    pub unlimited: bool,
    pub day: Option<StartWindow>,
    pub hour: Option<StartWindow>,
    pub minute: Option<StartWindow>,
}

/// The live plan. Times are seconds of a `default` machine, money is
/// micro-USD and dates are local `YYYY-MM-DD`.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The boat login. An account that signs in with email has the email
    /// here, so `--json` masks it. The text report shows it in full.
    #[serde(serialize_with = "email::masked_opt")]
    pub login: Option<String>,
    /// The email, kept only when `/me` has no login. The text report shows
    /// it in place of the login. `--json` never prints it.
    #[serde(skip_serializing)]
    pub email: Option<String>,
    pub plan_key: Option<String>,
    pub access_tier: Option<String>,
    pub unlimited: bool,
    pub quota_secs: Option<u64>,
    pub remaining_secs: Option<u64>,
    pub used_secs: Option<u64>,
    /// boat sends no period start. kifune takes the period end minus one
    /// calendar month, because the plan includes its hours each month.
    pub period_start: Option<String>,
    pub period_end: Option<String>,
    pub last_24h_secs: Option<u64>,
    pub avg_per_day_secs: Option<u64>,
    pub forecast_24h: Forecast,
    pub forecast_avg: Forecast,
    pub starts: StartWindows,
    /// Below zero while the account owes money in the grace period.
    pub wallet_micros: Option<i64>,
    pub extra_starts: Option<bool>,
    pub can_start: Option<bool>,
    #[serde(serialize_with = "email::masked_opt")]
    pub blocked_reason: Option<String>,
    /// Why boat refuses a new sandbox, or `None` when boat allows one.
    pub block: Option<Block>,
    /// The text of the warning line, or `None` when boat allows a start.
    #[serde(serialize_with = "email::masked_opt")]
    pub warning: Option<String>,
    /// The boat time of the sandboxes that this machine deleted in this
    /// period, from `events.jsonl`.
    pub kifune_secs: u64,
    /// `kifune_secs` as a whole percent of `used_secs`.
    pub kifune_share_pct: Option<u64>,
}

/// Builds the plan from the two replies. `me` is `None` when `/me` failed.
pub fn build(limits: &Limits, me: Option<&Me>, events: &[Event], clock: Clock) -> Plan {
    let inc = limits.plan_included.clone().unwrap_or_default();
    let (quota, remaining) = quota_and_remaining(limits, &inc);
    let used = quota.zip(remaining).map(|(q, r)| q.saturating_sub(r));
    let end = inc.period_end.as_deref().and_then(parse_rfc3339);
    let start = end.and_then(month_before);
    let avg = used.zip(start).and_then(|(u, s)| average(u, s, clock.now));
    let last_24h = limits.last_24h_usage_seconds.and_then(non_negative);
    let kifune = start.map_or(0, |s| kifune_secs(events, s));
    let date = |t: u64| calendar::date_text(calendar::local_day(t, clock.tz_offset_min));
    let block = limits.block();
    Plan {
        login: me.and_then(|m| filled(m.login.as_deref())),
        email: me
            .filter(|m| filled(m.login.as_deref()).is_none())
            .and_then(|m| filled(m.email.as_deref())),
        plan_key: limits.sandbox_plan_key.clone(),
        access_tier: limits.access_tier.clone(),
        unlimited: limits.unlimited.unwrap_or(false),
        quota_secs: quota,
        remaining_secs: remaining,
        used_secs: used,
        period_start: start.map(date),
        period_end: end.map(date),
        last_24h_secs: last_24h,
        avg_per_day_secs: avg,
        forecast_24h: forecast(remaining, last_24h, end, clock),
        forecast_avg: forecast(remaining, avg, end, clock),
        starts: windows(limits),
        wallet_micros: limits
            .wallet
            .as_ref()
            .and_then(|w| w.balance_dollars)
            .and_then(dollars_to_micros),
        extra_starts: extra_starts(limits),
        can_start: limits.can_start,
        blocked_reason: limits.blocked_reason.clone(),
        warning: block
            .as_ref()
            .map(|b| warning(b, &|t: &str| short_time(t, clock.tz_offset_min))),
        block,
        kifune_secs: kifune,
        kifune_share_pct: used.and_then(|u| super::math::div_round(kifune * 100, u)),
    }
}

fn filled(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Takes the quota and the remaining time from one source: the
/// subscription seconds when boat sends both, else the plan hours when
/// boat sends both. A mix of sources gives a wrong used time.
fn quota_and_remaining(l: &Limits, inc: &PlanIncluded) -> (Option<u64>, Option<u64>) {
    // A negative time left means the hours are spent. A value that does
    // not convert stays unknown, so it never gives a false `Exhausted`.
    if let (Some(q), Some(r)) = (
        l.subscription_quota_seconds,
        l.subscription_remaining_seconds,
    ) {
        return (non_negative(q), non_negative(r.max(0)));
    }
    if let (Some(q), Some(r)) = (inc.vm_hours, inc.vm_hours_remaining) {
        return (hours_to_secs(q), hours_to_secs(r.max(0.0)));
    }
    (None, None)
}

/// Formats an RFC 3339 time as a local `MM-DD HH:MM`, so the warning line
/// fits in 80 columns. A time that does not parse stays as boat sent it.
fn short_time(t: &str, tz_offset_min: i32) -> String {
    let Some(at) = parse_rfc3339(t) else {
        return t.to_string();
    };
    let date = calendar::date_text(calendar::local_day(at, tz_offset_min));
    let local = i64::try_from(at).unwrap_or(0) + i64::from(tz_offset_min) * 60;
    let mins = local.rem_euclid(86_400) / 60;
    format!("{} {:02}:{:02}", &date[5..], mins / 60, mins % 60)
}

/// The text of the warning line. `when` formats the reset time of a full
/// start window.
pub fn warning(b: &Block, when: &dyn Fn(&str) -> String) -> String {
    match b {
        Block::Billing { reason } | Block::Other { reason } => {
            format!("boat refuses new sandboxes: {reason}")
        }
        Block::StartWindow {
            window,
            used,
            limit,
            resets_at,
        } => {
            let count = match (used, limit) {
                (Some(u), Some(l)) => format!(" ({u}/{l})"),
                _ => String::new(),
            };
            let reset = match resets_at.as_deref() {
                Some(t) => when(t),
                None if window == UNKNOWN_WINDOW => "later".to_string(),
                None => format!("within a {window}"),
            };
            format!("{window} start window full{count}, resets {reset}")
        }
    }
}

fn non_negative(v: i64) -> Option<u64> {
    u64::try_from(v).ok()
}

/// Rounds hours to whole seconds. A negative or non-finite value gives
/// `None`.
fn hours_to_secs(h: f64) -> Option<u64> {
    let s = (h * 3600.0).round();
    (s.is_finite() && (0.0..1e15).contains(&s)).then_some(s as u64)
}

fn dollars_to_micros(d: f64) -> Option<i64> {
    let m = (d * 1e6).round();
    (m.is_finite() && m.abs() < 1e15).then_some(m as i64)
}

/// Returns the same UTC time one calendar month before `end`. A day past
/// the end of the shorter month moves back to its last day.
fn month_before(end: u64) -> Option<u64> {
    let day = calendar::local_day(end, 0);
    let text = calendar::date_text(day);
    let y: i64 = text.get(0..4)?.parse().ok()?;
    let m: i64 = text.get(5..7)?.parse().ok()?;
    let d: i64 = text.get(8..10)?.parse().ok()?;
    let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    let start_day = (0..4)
        .find_map(|back| calendar::parse_date(&format!("{py:04}-{pm:02}-{:02}", d - back)))?;
    let secs = u64::try_from(start_day).ok()? * DAY + end % DAY;
    Some(secs)
}

/// The used seconds per day since `start`.
fn average(used: u64, start: u64, now: u64) -> Option<u64> {
    let elapsed = now.checked_sub(start)?.max(MIN_ELAPSED);
    super::math::div_round(used.saturating_mul(DAY), elapsed)
}

fn forecast(
    remaining: Option<u64>,
    per_day: Option<u64>,
    end: Option<u64>,
    clock: Clock,
) -> Forecast {
    let (Some(left), Some(rate), Some(end)) = (remaining, per_day, end) else {
        return Forecast::Unknown;
    };
    if left == 0 {
        return Forecast::Exhausted;
    }
    if rate == 0 {
        return Forecast::LastsPastPeriodEnd;
    }
    let at = clock.now.saturating_add(
        u64::try_from(u128::from(left) * u128::from(DAY) / u128::from(rate)).unwrap_or(u64::MAX),
    );
    if at >= end {
        return Forecast::LastsPastPeriodEnd;
    }
    Forecast::RunsOut {
        date: calendar::date_text(calendar::local_day(at, clock.tz_offset_min)),
    }
}

fn windows(limits: &Limits) -> StartWindows {
    let Some(s) = &limits.starts else {
        return StartWindows::default();
    };
    StartWindows {
        unlimited: s.unlimited.unwrap_or(false),
        day: s.day.clone(),
        hour: s.hour.clone(),
        minute: s.minute.clone(),
    }
}

/// Reads `keepGoing.enabled`. Without it, a set `startLimitsWithWallet`
/// means that extra starts are on.
fn extra_starts(limits: &Limits) -> Option<bool> {
    let keep = limits.keep_going.as_ref().and_then(|k| k.enabled);
    keep.or_else(|| {
        limits
            .start_limits_with_wallet
            .as_ref()
            .map(|v| !v.is_null())
    })
}

/// Sums the lifetime of each sandbox that this machine deleted at or after
/// `start`.
fn kifune_secs(events: &[Event], start: u64) -> u64 {
    runs::join(events)
        .teardowns
        .iter()
        .filter(|t| t.at >= start)
        .filter_map(|t| t.lifetime_secs)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_before_clamps_the_day() {
        let end = parse_rfc3339("2026-12-28T00:00:00Z").unwrap();
        assert_eq!(month_before(end), parse_rfc3339("2026-11-28T00:00:00Z"));
        let end = parse_rfc3339("2026-03-31T06:00:00Z").unwrap();
        assert_eq!(month_before(end), parse_rfc3339("2026-02-28T06:00:00Z"));
        let end = parse_rfc3339("2027-01-15T00:00:00Z").unwrap();
        assert_eq!(month_before(end), parse_rfc3339("2026-12-15T00:00:00Z"));
    }

    #[test]
    fn units_round_and_refuse_bad_values() {
        assert_eq!(hours_to_secs(555.56), Some(2_000_016));
        assert_eq!(hours_to_secs(-1.0), None);
        assert_eq!(hours_to_secs(f64::NAN), None);
        assert_eq!(dollars_to_micros(12.5), Some(12_500_000));
        assert_eq!(dollars_to_micros(-0.25), Some(-250_000));
    }

    #[test]
    fn forecast_cases() {
        let clock = Clock {
            now: 1_000 * DAY,
            tz_offset_min: 0,
        };
        let end = Some(1_010 * DAY);
        assert_eq!(forecast(Some(0), Some(5), end, clock), Forecast::Exhausted);
        assert_eq!(
            forecast(Some(100), Some(0), end, clock),
            Forecast::LastsPastPeriodEnd
        );
        assert_eq!(
            forecast(Some(DAY * 20), Some(DAY), end, clock),
            Forecast::LastsPastPeriodEnd
        );
        assert_eq!(
            forecast(Some(DAY * 4), Some(DAY), end, clock),
            Forecast::RunsOut {
                date: calendar::date_text(1_004)
            }
        );
        assert_eq!(forecast(None, Some(1), end, clock), Forecast::Unknown);
    }
}
