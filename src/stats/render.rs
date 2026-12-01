//! The terminal report. Two layouts share the same pieces: `Dense` fits one
//! screen, and `Sectioned` gives each topic a heading. Every line fits in
//! 80 columns.

use std::collections::BTreeMap;

use super::math::Bucket;
use super::plan::PlanSection;
use super::render_parts::{bar, clip, dur, dur_ms, offset, pct, shade, sparkline, usd};
use super::render_plan;
use super::{Record, Report};
use crate::events::DownReason;

/// The widest line the report prints.
pub const WIDTH: usize = 80;

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// The one line that `kifune stats` prints when the log has no run.
pub const EMPTY: &str =
    "kifune stats: no runs yet. Run kifune up, then kifune down, and look again.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Charset {
    Unicode,
    Ascii,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Dense,
    Sectioned,
}

/// Picks the charset from the environment. `TERM=dumb` and a Unix locale
/// without UTF-8 give ASCII. Windows 10 and later consoles draw the block
/// characters, and Rust writes to them as UTF-16, so Windows gets Unicode.
pub fn charset(env: &dyn Fn(&str) -> Option<String>, windows: bool) -> Charset {
    if env("TERM").as_deref() == Some("dumb") {
        return Charset::Ascii;
    }
    if windows {
        return Charset::Unicode;
    }
    let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|k| env(k).filter(|v| !v.is_empty()))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if locale.contains("utf-8") || locale.contains("utf8") {
        Charset::Unicode
    } else {
        Charset::Ascii
    }
}

/// Renders `r`. An empty report gives the one-line empty state, and then
/// the plan, because the plan counts the use of every machine.
pub fn render(r: &Report, style: Style, cs: Charset) -> String {
    let mut lines = if r.is_empty() {
        vec![EMPTY.to_string()]
    } else {
        match style {
            Style::Dense => dense(r, cs),
            Style::Sectioned => sectioned(r, cs),
        }
    };
    // The plan goes after the scope line, so a billing warning shows first.
    // An empty report has the empty line in that place.
    let at = 1;
    let plan = plan_lines(r, style, cs);
    lines.splice(at..at, plan);
    lines
        .into_iter()
        .map(|l| l.trim_end().to_string() + "\n")
        .collect()
}

/// The plan lines. The sectioned layout gives a live plan its heading. An
/// unavailable plan is one line in both layouts.
fn plan_lines(r: &Report, style: Style, cs: Charset) -> Vec<String> {
    let Some(section) = r.plan.as_ref() else {
        return Vec::new();
    };
    let dense = style == Style::Dense;
    let Some(body) = render_plan::lines(section, dense, cs) else {
        return Vec::new();
    };
    if dense || !matches!(section, PlanSection::Live(_)) {
        return body;
    }
    std::iter::once(heading("Plan (live from boat)", cs))
        .chain(body.into_iter().map(|l| format!("  {l}")))
        .collect()
}

fn scope(r: &Report) -> String {
    let since = match (r.since.as_deref(), r.log_rotated, r.log_since.as_deref()) {
        (Some(d), _, _) => format!("since {d}"),
        (None, true, Some(d)) => format!("since {d}, the oldest event kept"),
        _ => "all time".to_string(),
    };
    let repo = r
        .repo
        .as_deref()
        .map_or(String::new(), |x| format!(", {x}"));
    format!("kifune stats: {since}{repo} ({})", offset(r.tz_offset_min))
}

fn refused(r: &Report) -> String {
    match r.totals.refused {
        0 => String::new(),
        n => format!("  refused {n}"),
    }
}

/// Returns the histogram from the first to the last non-empty bucket.
fn trimmed(r: &Report) -> &[Bucket] {
    let h = &r.link_histogram;
    let first = h.iter().position(|b| b.count > 0);
    let last = h.iter().rposition(|b| b.count > 0);
    match (first, last) {
        (Some(a), Some(b)) => &h[a..=b],
        _ => &[],
    }
}

/// The link sparkline with the bucket range at each end, such as
/// `30s ▄█ 50s`. An empty histogram gives an empty string.
fn link_spark(r: &Report, cs: Charset) -> String {
    let h = trimmed(r);
    let (Some(first), Some(last)) = (h.first(), h.last()) else {
        return String::new();
    };
    let counts: Vec<u64> = h.iter().map(|b| b.count).collect();
    let end = last
        .hi_secs
        .map_or(format!("{}s+", last.lo_secs), |x| format!("{x}s"));
    format!("{}s {} {end}", first.lo_secs, sparkline(&counts, cs))
}

fn failures(r: &Report) -> String {
    if r.totals.failed == 0 {
        return "no failures".to_string();
    }
    let parts: Vec<String> = r
        .totals
        .failures_by_step
        .iter()
        .map(|(s, n)| format!("{s} {n}"))
        .collect();
    format!("{} failed: {}", r.totals.failed, parts.join(", "))
}

fn link_line(r: &Report) -> String {
    r.link_ms.as_ref().map_or("link  -".to_string(), |d| {
        format!(
            "link  p50 {}  p95 {}  max {}",
            dur_ms(d.p50),
            dur_ms(d.p95),
            dur_ms(d.max)
        )
    })
}

fn job_line(r: &Report) -> String {
    r.job_secs
        .as_ref()
        .map_or("job   - (no delegated work seen)".to_string(), |d| {
            format!(
                "job   p50 {}  p95 {}  max {}",
                dur(d.p50),
                dur(d.p95),
                dur(d.max)
            )
        })
}

fn rec(label: &str, rec: Option<&Record>, show: impl Fn(u64) -> String, cs: Charset) -> String {
    rec.map_or(format!("{label:<14} -"), |x| {
        format!(
            "{label:<14} {:<9} {} {}",
            show(x.value),
            x.date,
            clip(&x.repo, 42, cs)
        )
    })
}

fn record_lines(r: &Report, cs: Charset) -> Vec<String> {
    let rs = &r.records;
    vec![
        rec("fastest link", rs.fastest_link_ms.as_ref(), dur_ms, cs),
        rec("longest job", rs.longest_job_secs.as_ref(), dur, cs),
        rec("cheapest run", rs.cheapest_run_micros.as_ref(), usd, cs),
        rec("priciest run", rs.priciest_run_micros.as_ref(), usd, cs),
    ]
}

/// Groups the reasons into the three that the issue names, plus the rest.
fn teardown_line(r: &Report) -> String {
    let n =
        |rs: &[DownReason]| -> u64 { rs.iter().filter_map(|x| r.teardown.by_reason.get(x)).sum() };
    let total = r.totals.sandboxes_deleted;
    let you = n(&[DownReason::User]);
    let idle = n(&[DownReason::Idle, DownReason::NeverUsed]);
    let ttl = n(&[DownReason::Ttl]);
    let other = total - you - idle - ttl;
    format!(
        "ended by  you {}%  idle reaper {}%  ttl {}%  other {}%",
        pct(you, total),
        pct(idle, total),
        pct(ttl, total),
        pct(other, total)
    )
}

fn idle_line(r: &Report) -> String {
    let m = r
        .teardown
        .median_idle_before_reap_secs
        .map_or("-".to_string(), dur);
    format!("median idle before a reap  {m}")
}

fn unit_line(r: &Report) -> String {
    let u = &r.unit;
    let per_box = u.cost_per_sandbox_micros.map_or("-".to_string(), usd);
    let per_min = u.cost_per_job_minute_micros.map_or("-".to_string(), usd);
    format!("unit  {per_box} per sandbox  {per_min} per job-minute (sandboxes with a job only)")
}

fn relief_line(r: &Report) -> String {
    format!(
        "laptop relief  ~{} of job time ran on boat (estimate)",
        dur(r.laptop_relief_secs_estimate)
    )
}

fn streak_line(r: &Report) -> String {
    let h = &r.habits;
    let busiest = h
        .busiest_day
        .as_ref()
        .map_or("-".to_string(), |b| format!("{} ({} runs)", b.date, b.runs));
    format!(
        "streak {}d (longest {}d)  active days {}  busiest {busiest}",
        h.streaks.current, h.streaks.longest, h.active_days
    )
}

/// One glyph per hour. A wider `cell` pads each glyph with spaces, so a
/// reader still counts one column per hour.
fn punch_rows(r: &Report, cs: Charset, cell: usize) -> Vec<String> {
    let max = r
        .habits
        .punch_card
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(0);
    let body = r.habits.punch_card.iter().zip(WEEKDAYS).map(|(row, day)| {
        let cells: String = row
            .iter()
            .map(|&v| format!("{:<cell$}", shade(v, max, cs)))
            .collect();
        format!("{day} {cells}")
    });
    let ticks: String = (0..24)
        .map(|h| {
            if h % 6 == 0 {
                format!("{h:<w$}", w = cell * 6)
            } else {
                String::new()
            }
        })
        .collect();
    std::iter::once(format!("    {ticks}"))
        .chain(body)
        .collect()
}

fn repo_rows(r: &Report, cs: Charset) -> Vec<String> {
    let top = &r.habits.top_repos;
    let max = top.first().map_or(0, |x| x.runs);
    top.iter()
        .map(|x| {
            format!(
                "{:<34} {:>4} runs {:>9} {}",
                clip(&x.repo, 34, cs),
                x.runs,
                usd(x.cost_micros),
                bar(x.runs, max, 20, cs)
            )
        })
        .collect()
}

fn dense(r: &Report, cs: Charset) -> Vec<String> {
    let t = &r.totals;
    let mut out = vec![
        scope(r),
        format!(
            "runs {} ({} linked, {}){}",
            t.runs,
            t.linked,
            failures(r),
            refused(r)
        ),
        format!(
            "sandboxes {}  boat time {}  cost {}",
            t.sandboxes_deleted,
            dur(t.sandbox_seconds),
            usd(t.cost_micros)
        ),
        format!("{}  {}", link_line(r), link_spark(r, cs)),
        job_line(r),
    ];
    out.extend(record_lines(r, cs));
    out.extend(punch_rows(r, cs, 1).into_iter().map(|l| format!("  {l}")));
    out.push(streak_line(r));
    out.push(teardown_line(r));
    out.push(idle_line(r));
    out.push(relief_line(r));
    out.push(unit_line(r));
    out.extend(repo_rows(r, cs).into_iter().take(3));
    out
}

fn heading(title: &str, cs: Charset) -> String {
    let rule = match cs {
        Charset::Unicode => "─",
        Charset::Ascii => "-",
    };
    let lead = rule.repeat(2);
    let tail = rule.repeat(WIDTH - title.chars().count() - 4);
    format!("{lead} {title} {tail}")
}

fn histogram_rows(r: &Report, cs: Charset) -> Vec<String> {
    let h = trimmed(r);
    let max = h.iter().map(|b| b.count).max().unwrap_or(0);
    h.iter()
        .map(|b| {
            let range = b.hi_secs.map_or(format!("{}s+", b.lo_secs), |h| {
                format!("{}-{}s", b.lo_secs, h)
            });
            format!("  {range:>8} {:>4} {}", b.count, bar(b.count, max, 40, cs))
        })
        .collect()
}

fn reason_rows(r: &Report, cs: Charset) -> Vec<String> {
    let by: &BTreeMap<DownReason, u64> = &r.teardown.by_reason;
    let max = by.values().copied().max().unwrap_or(0);
    let total = r.totals.sandboxes_deleted;
    by.iter()
        .map(|(reason, &n)| {
            let name = serde_json::to_value(reason)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            format!(
                "  {name:<10} {n:>4} {:>4}% {}",
                pct(n, total),
                bar(n, max, 30, cs)
            )
        })
        .collect()
}

fn sectioned(r: &Report, cs: Charset) -> Vec<String> {
    let t = &r.totals;
    let mut out = vec![scope(r), heading("Totals", cs)];
    out.push(format!(
        "  runs {}  linked {}  {}{}",
        t.runs,
        t.linked,
        failures(r),
        refused(r)
    ));
    out.push(format!(
        "  sandboxes {}  boat time {}  cost {}",
        t.sandboxes_deleted,
        dur(t.sandbox_seconds),
        usd(t.cost_micros)
    ));
    out.push(format!("  {}", unit_line(r)));
    out.push(heading("Speed", cs));
    out.push(format!("  {}", link_line(r)));
    out.extend(histogram_rows(r, cs));
    out.push(format!("  {}", job_line(r)));
    out.push(format!("  {}", relief_line(r)));
    out.push(heading("Records", cs));
    out.extend(record_lines(r, cs).into_iter().map(|l| format!("  {l}")));
    out.push(heading("Habits (local time, one column per hour)", cs));
    out.extend(punch_rows(r, cs, 2).into_iter().map(|l| format!("  {l}")));
    out.push(format!("  {}", streak_line(r)));
    out.extend(repo_rows(r, cs).into_iter().map(|l| format!("  {l}")));
    out.push(heading("Teardown", cs));
    out.extend(reason_rows(r, cs));
    out.push(format!("  {}", idle_line(r)));
    out
}
