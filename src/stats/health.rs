//! Health: the failure rate and the p50 of each `up` step, the link-time
//! trend by week, and the outcomes that `down` recorded.

use serde::Serialize;

use super::calendar;
use super::math;
use super::runs::{Run, Teardown};
use crate::events::Outcome;

/// One `up` step.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct StepHealth {
    pub step: String,
    /// The runs that reached the step.
    pub runs: u64,
    /// The runs that failed in the step.
    pub failed: u64,
    /// The p50 time of the step in the runs that passed it.
    pub p50_ms: Option<u64>,
}

/// The link time of one week. `week` is the local date of its Monday.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct WeekLink {
    pub week: String,
    pub linked: u64,
    pub p50_ms: Option<u64>,
}

/// The outcomes of the deleted sandboxes. `unset` counts the sandboxes
/// with no outcome, such as each reaper delete.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Outcomes {
    pub pass: u64,
    pub fail: u64,
    pub cancel: u64,
    pub unset: u64,
}

/// The health section.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Health {
    /// The steps in the order that `up` runs them.
    pub steps: Vec<StepHealth>,
    /// Up to `calendar::TREND_WEEKS` weeks, oldest first.
    pub link_weekly: Vec<WeekLink>,
    pub outcomes: Outcomes,
}

/// Computes the section from the filtered runs and teardowns.
pub fn compute(runs: &[Run], tds: &[Teardown], today: i64) -> Health {
    Health {
        steps: steps(runs),
        link_weekly: link_weekly(runs, today),
        outcomes: outcomes(tds),
    }
}

/// The step names in the order of first sight. `up` runs its steps in a
/// fixed order, so this is the run order.
fn step_names(runs: &[Run]) -> Vec<String> {
    runs.iter()
        .flat_map(|r| r.steps.iter().map(|s| s.step.clone()))
        .chain(runs.iter().filter_map(|r| r.failed_step.clone()))
        .fold(Vec::new(), |mut acc, name| {
            if !acc.contains(&name) {
                acc.push(name);
            }
            acc
        })
}

fn steps(runs: &[Run]) -> Vec<StepHealth> {
    step_names(runs)
        .into_iter()
        .map(|name| {
            let reached = runs.iter().filter(|r| {
                r.steps.iter().any(|s| s.step == name) || r.failed_step.as_ref() == Some(&name)
            });
            let failed = runs
                .iter()
                .filter(|r| r.failed_step.as_ref() == Some(&name))
                .count() as u64;
            let mut passed: Vec<u64> = runs
                .iter()
                .filter(|r| r.failed_step.as_ref() != Some(&name))
                .flat_map(|r| r.steps.iter().filter(|s| s.step == name).map(|s| s.ms))
                .collect();
            passed.sort_unstable();
            StepHealth {
                runs: reached.count() as u64,
                failed,
                p50_ms: math::nearest_rank(&passed, 50),
                step: name,
            }
        })
        .collect()
}

fn link_weekly(runs: &[Run], today: i64) -> Vec<WeekLink> {
    let linked: Vec<(i64, u64)> = runs
        .iter()
        .filter_map(|r| {
            let day = calendar::local_day(r.started_at, r.tz_offset_min);
            Some((calendar::week_start(day), r.link_ms?))
        })
        .collect();
    let first = linked.iter().map(|p| p.0).min();
    calendar::trend_weeks(first, today)
        .into_iter()
        .map(|w| {
            let mut ms: Vec<u64> = linked.iter().filter(|p| p.0 == w).map(|p| p.1).collect();
            ms.sort_unstable();
            WeekLink {
                week: calendar::date_text(w),
                linked: ms.len() as u64,
                p50_ms: math::nearest_rank(&ms, 50),
            }
        })
        .collect()
}

fn outcomes(tds: &[Teardown]) -> Outcomes {
    tds.iter()
        .fold(Outcomes::default(), |o, t| match t.outcome {
            Some(Outcome::Pass) => Outcomes {
                pass: o.pass + 1,
                ..o
            },
            Some(Outcome::Fail) => Outcomes {
                fail: o.fail + 1,
                ..o
            },
            Some(Outcome::Cancel) => Outcomes {
                cancel: o.cancel + 1,
                ..o
            },
            None => Outcomes {
                unset: o.unset + 1,
                ..o
            },
        })
}
