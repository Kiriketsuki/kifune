//! Money: the cost by repo, machine and job kind, a weekly trend, and the
//! idle cost.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{calendar, math};
use super::runs::Teardown;
use super::scope::Context;

/// The group name for a sandbox whose `up` line has no job kind.
pub const NO_JOB_KIND: &str = "unset";

/// The cost of one group.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CostRow {
    pub name: String,
    pub cost_micros: u64,
    /// The deleted sandboxes in the group, with or without a cost.
    pub sandboxes: u64,
}

/// The cost of one week. `week` is the local date of its Monday.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct WeekCost {
    pub week: String,
    pub cost_micros: u64,
    pub sandboxes: u64,
}

/// The money section.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Money {
    /// Each list is by cost, most first, then by name.
    pub by_repo: Vec<CostRow>,
    pub by_machine: Vec<CostRow>,
    pub by_job_kind: Vec<CostRow>,
    /// Up to `calendar::TREND_WEEKS` weeks, oldest first.
    pub weekly: Vec<WeekCost>,
    /// The share of the cost that fell after the last thread activity.
    /// Each sandbox adds `cost * idle / lifetime`. It is an estimate,
    /// because boat bills by the second at one rate.
    pub idle_cost_micros: u64,
    /// The summed time after the last thread activity.
    pub idle_secs: u64,
}

/// Computes the section from the filtered, folded teardowns.
pub fn compute(tds: &[Teardown], ctx: &Context, today: i64) -> Money {
    let kind = |t: &Teardown| {
        t.job_kind
            .and_then(|k| serde_json::to_value(k).ok())
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| NO_JOB_KIND.to_string())
    };
    Money {
        by_repo: rows(tds, |t| t.repo.clone()),
        by_machine: rows(tds, |t| ctx.machine(&t.install_id).to_string()),
        by_job_kind: rows(tds, kind),
        weekly: weekly(tds, today),
        idle_cost_micros: math::sat_sum(tds.iter().filter_map(idle_cost)),
        idle_secs: math::sat_sum(tds.iter().filter_map(idle_secs)),
    }
}

fn rows(tds: &[Teardown], key: impl Fn(&Teardown) -> String) -> Vec<CostRow> {
    let groups = tds.iter().fold(BTreeMap::new(), |mut m, t| {
        let e = m.entry(key(t)).or_insert((0u64, 0u64));
        e.0 = e.0.saturating_add(t.cost_micros.unwrap_or(0));
        e.1 += 1;
        m
    });
    let mut rows: Vec<CostRow> = groups
        .into_iter()
        .map(|(name, (cost_micros, sandboxes))| CostRow {
            name,
            cost_micros,
            sandboxes,
        })
        .collect();
    rows.sort_by(|a, b| b.cost_micros.cmp(&a.cost_micros).then(a.name.cmp(&b.name)));
    rows
}

fn weekly(tds: &[Teardown], today: i64) -> Vec<WeekCost> {
    let week = |t: &Teardown| calendar::week_start(calendar::local_day(t.at, t.tz_offset_min));
    let first = tds.iter().map(week).min();
    calendar::trend_weeks(first, today)
        .into_iter()
        .map(|w| {
            let mine: Vec<&Teardown> = tds.iter().filter(|t| week(t) == w).collect();
            WeekCost {
                week: calendar::date_text(w),
                cost_micros: math::sat_sum(mine.iter().filter_map(|t| t.cost_micros)),
                sandboxes: mine.len() as u64,
            }
        })
        .collect()
}

/// The idle time, capped at the lifetime.
fn idle_secs(t: &Teardown) -> Option<u64> {
    Some(t.idle_secs?.min(t.lifetime_secs?))
}

/// The cost of the idle time, rounded half up.
fn idle_cost(t: &Teardown) -> Option<u64> {
    let cost = t.cost_micros?;
    let life = t.lifetime_secs?;
    math::div_round(cost.saturating_mul(idle_secs(t)?), life)
}
