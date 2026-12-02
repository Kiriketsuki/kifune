//! The text lines of the `Plan` section. The sectioned layout gives each
//! topic a line. The dense layout fits the plan in two lines. Every line
//! fits in 80 columns.

use super::plan::{Forecast, Plan, PlanSection};
use super::render::Charset;
use super::render_parts::{bar, clean, clip, dur, usd};
use crate::boat::account::Block;
use crate::boat::account::StartWindow;

/// The fix that the warning line names. The boat CLI prints the plan, the
/// limits and the wallet.
pub const FIX_BILLING: &str = "boat billing";

/// The fix for a full start window. The window frees a start on its own.
pub const FIX_WAIT: &str = "wait";

/// The cells of the quota bar.
const BAR_WIDTH: usize = 20;

/// Returns the lines of `section` without a heading, or `None` when the
/// plan was skipped. An unavailable plan gives one line.
pub fn lines(section: &PlanSection, dense: bool, cs: Charset) -> Option<Vec<String>> {
    match section {
        PlanSection::Skipped { .. } => None,
        PlanSection::Unavailable { reason } => Some(vec![format!(
            "plan: unavailable ({})",
            clip(&clean(reason), 56, cs)
        )]),
        PlanSection::Live(p) if dense => Some(dense_lines(p, cs)),
        PlanSection::Live(p) => Some(sectioned_lines(p, cs)),
    }
}

/// Formats seconds as hours with one decimal, such as `547.5h`.
pub fn hours(secs: u64) -> String {
    let tenths = (u128::from(secs) * 10 + 1_800) / 3_600;
    format!("{}.{}h", tenths / 10, tenths % 10)
}

/// Formats signed micro-USD. A debt shows a leading minus.
fn signed_usd(micros: i64) -> String {
    let text = usd(micros.unsigned_abs());
    if micros < 0 { format!("-{text}") } else { text }
}

fn opt(v: Option<u64>, f: impl Fn(u64) -> String) -> String {
    v.map_or_else(|| "-".to_string(), f)
}

fn account(p: &Plan, cs: Charset) -> String {
    let text = p
        .login
        .as_deref()
        .or(p.email.as_deref())
        .unwrap_or("unknown account");
    clip(&clean(text), 44, cs)
}

fn plan_name(p: &Plan) -> String {
    let key = clean(p.plan_key.as_deref().unwrap_or("-"));
    match p.access_tier.as_deref().map(clean) {
        Some(t) if t != key => format!("{key} ({t})"),
        _ => key,
    }
}

fn forecast(f: &Forecast) -> String {
    match f {
        Forecast::Exhausted => "no hours left".to_string(),
        Forecast::RunsOut { date } => format!("runs out {date}"),
        Forecast::LastsPastPeriodEnd => "lasts past the period end".to_string(),
        Forecast::Unknown => "-".to_string(),
    }
}

fn quota_line(p: &Plan, cs: Charset) -> String {
    if p.unlimited {
        return "vm time unlimited".to_string();
    }
    let (Some(left), Some(quota)) = (p.remaining_secs, p.quota_secs) else {
        return "vm time - (boat sent no plan hours)".to_string();
    };
    let gauge = format!("{:<BAR_WIDTH$}", bar(left, quota, BAR_WIDTH, cs));
    let end = p.period_end.as_deref().unwrap_or("-");
    format!(
        "vm time {} left of {}  {gauge}  ends {end}",
        hours(left),
        hours(quota)
    )
}

fn burn_line(p: &Plan) -> String {
    let since = p.period_start.as_deref().unwrap_or("-");
    format!(
        "burn {} in the last 24h  {}/day average since {since}",
        opt(p.last_24h_secs, hours),
        opt(p.avg_per_day_secs, hours)
    )
}

fn window(name: &str, w: Option<&StartWindow>) -> String {
    let n = |v: Option<i64>| v.map_or("-".to_string(), |x| x.to_string());
    match w {
        Some(w) => format!("{name} {}/{}", n(w.used), n(w.limit)),
        None => format!("{name} -"),
    }
}

fn starts_line(p: &Plan) -> String {
    let s = &p.starts;
    if s.unlimited {
        return "starts unlimited".to_string();
    }
    format!(
        "starts used {}  {}  {}",
        window("day", s.day.as_ref()),
        window("hour", s.hour.as_ref()),
        window("minute", s.minute.as_ref())
    )
}

fn wallet_line(p: &Plan) -> String {
    let wallet = p.wallet_micros.map_or("-".to_string(), signed_usd);
    let extra = match p.extra_starts {
        Some(true) => "on",
        Some(false) => "off",
        None => "-",
    };
    format!("wallet {wallet}  extra starts {extra}")
}

fn share_line(p: &Plan) -> String {
    let kifune = dur(p.kifune_secs);
    match (p.kifune_share_pct, p.used_secs) {
        (Some(x), Some(used)) => format!(
            "kifune {kifune} from this machine, {x}% of {} used this period",
            hours(used)
        ),
        _ => format!("kifune {kifune} from this machine this period"),
    }
}

fn warning_line(p: &Plan, cs: Charset) -> Option<String> {
    let fix = match p.block {
        Some(Block::StartWindow { .. }) => FIX_WAIT,
        _ => FIX_BILLING,
    };
    // 80 columns less the indent, "WARNING " and " fix: " leave 64.
    let room = 64 - fix.chars().count();
    p.warning
        .as_ref()
        .map(|w| format!("WARNING {} fix: {fix}", clip(&clean(w), room, cs)))
}

fn sectioned_lines(p: &Plan, cs: Charset) -> Vec<String> {
    let mut out = Vec::new();
    out.extend(warning_line(p, cs));
    out.extend([
        format!("account {}  plan {}", account(p, cs), plan_name(p)),
        quota_line(p, cs),
        burn_line(p),
        format!("at the 24h rate  {}", forecast(&p.forecast_24h)),
        format!("at the average   {}", forecast(&p.forecast_avg)),
        starts_line(p),
        wallet_line(p),
        share_line(p),
    ]);
    out
}

/// The short forecast of the dense layout.
fn short_forecast(f: &Forecast) -> String {
    match f {
        Forecast::Exhausted => "none left".to_string(),
        Forecast::RunsOut { date } => format!("out {date}"),
        Forecast::LastsPastPeriodEnd => "past end".to_string(),
        Forecast::Unknown => "-".to_string(),
    }
}

fn dense_lines(p: &Plan, cs: Charset) -> Vec<String> {
    let mut out = Vec::new();
    out.extend(warning_line(p, cs));
    out.push(format!(
        "plan {}  {} left of {}, ends {}  24h {}  avg {}/day",
        clean(p.plan_key.as_deref().unwrap_or("-")),
        opt(p.remaining_secs, hours),
        opt(p.quota_secs, hours),
        p.period_end.as_deref().unwrap_or("-"),
        opt(p.last_24h_secs, hours),
        opt(p.avg_per_day_secs, hours)
    ));
    out.push(format!(
        "  at 24h rate {}  at avg {}  {}",
        short_forecast(&p.forecast_24h),
        short_forecast(&p.forecast_avg),
        wallet_line(p)
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_and_money() {
        assert_eq!(hours(1_971_121), "547.5h");
        assert_eq!(hours(2_000_000), "555.6h");
        assert_eq!(hours(0), "0.0h");
        assert_eq!(signed_usd(12_500_000), "$12.50");
        assert_eq!(signed_usd(-250_000), "-$0.25");
    }
}
