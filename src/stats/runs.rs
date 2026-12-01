//! Joins log lines into runs and teardowns. A run is one `up` attempt. A
//! teardown is one deleted sandbox. A retried `down` writes a second line
//! for the same sandbox, so the join keeps the first line per sandbox.

use std::collections::{BTreeMap, BTreeSet};

use crate::events::{
    Body, CostSource, Delegate, Down, DownReason, Event, JobKind, Outcome, StepTime, Up,
};

/// The repo name for a sandbox that no line names.
pub const UNKNOWN_REPO: &str = "(unknown)";

/// One `up` attempt with what later lines say about its sandbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub sandbox_id: Option<String>,
    /// The install that wrote the `up` line. The report maps it to a
    /// machine name.
    pub install_id: String,
    pub repo: String,
    /// Unix seconds when the run started.
    pub started_at: u64,
    pub tz_offset_min: i32,
    /// The time to a linked sandbox, for a run that linked.
    pub link_ms: Option<u64>,
    pub failed_step: Option<String>,
    /// From the first to the last thread activity that the reaper saw.
    pub job_secs: Option<u64>,
    /// The time of each `up` step. The failed step is the last one.
    pub steps: Vec<StepTime>,
    pub job_kind: Option<JobKind>,
    pub load_1m_x100: Option<u32>,
    pub governor_busy: Option<u32>,
    pub governor_slots: Option<u32>,
}

/// One deleted sandbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Teardown {
    pub sandbox_id: String,
    /// The install that wrote the `down` line.
    pub install_id: String,
    pub repo: String,
    pub at: u64,
    pub tz_offset_min: i32,
    pub reason: DownReason,
    pub cost_micros: Option<u64>,
    pub cost_source: CostSource,
    pub lifetime_secs: Option<u64>,
    pub idle_secs: Option<u64>,
    pub job_secs: Option<u64>,
    /// How the work ended, when the caller of `down` said so.
    pub outcome: Option<Outcome>,
    /// The job kind of the `up` line that made the sandbox.
    pub job_kind: Option<JobKind>,
}

/// The step name of a guard refusal. No sandbox existed, so a refusal is
/// not a run.
pub const REFUSED_STEP: &str = "guard";

impl Run {
    /// True for a guard refusal.
    pub fn is_refused(&self) -> bool {
        self.sandbox_id.is_none() && self.failed_step.as_deref() == Some(REFUSED_STEP)
    }
}

/// The joined log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Joined {
    pub runs: Vec<Run>,
    pub teardowns: Vec<Teardown>,
}

/// Joins `events` by sandbox id. Lines may come in any order.
pub fn join(events: &[Event]) -> Joined {
    let delegates = first_by_id(events, |b| match b {
        Body::Delegate(d) => Some((d.sandbox_id.clone(), d.clone())),
        _ => None,
    });
    let jobs: BTreeMap<String, u64> = delegates
        .iter()
        .filter_map(|(id, (_, d))| job_secs(d).map(|s| (id.clone(), s)))
        .collect();
    let downs = best_by_id(events, down_rank, |b| match b {
        Body::Down(d) => Some((d.sandbox_id.clone(), d.clone())),
        _ => None,
    });
    let ups: BTreeMap<String, &Up> = events
        .iter()
        .filter_map(|e| match &e.body {
            Body::Up(u) => Some((u.sandbox_id.clone()?, u)),
            _ => None,
        })
        .collect();
    let runs = events
        .iter()
        .filter_map(|e| match &e.body {
            Body::Up(u) => Some(Run {
                sandbox_id: u.sandbox_id.clone(),
                install_id: e.install_id.clone(),
                repo: u.repo.clone(),
                started_at: e.at.saturating_sub(u.total_ms / 1000),
                tz_offset_min: e.tz_offset_min,
                link_ms: u.failed_step.is_none().then_some(u.total_ms),
                failed_step: u.failed_step.clone(),
                job_secs: u.sandbox_id.as_ref().and_then(|id| jobs.get(id)).copied(),
                steps: u.steps.clone(),
                job_kind: u.job_kind,
                load_1m_x100: u.load_1m_x100,
                governor_busy: u.governor_busy,
                governor_slots: u.governor_slots,
            }),
            _ => None,
        })
        .collect();
    let teardowns = downs
        .into_values()
        .map(|(e, d)| teardown(e, d, &ups, &jobs))
        .collect();
    Joined { runs, teardowns }
}

fn teardown(
    e: &Event,
    d: Down,
    ups: &BTreeMap<String, &Up>,
    jobs: &BTreeMap<String, u64>,
) -> Teardown {
    let up = ups.get(&d.sandbox_id);
    let repo = d
        .repo
        .or_else(|| up.map(|u| u.repo.clone()))
        .unwrap_or_else(|| UNKNOWN_REPO.to_string());
    Teardown {
        job_secs: jobs.get(&d.sandbox_id).copied(),
        install_id: e.install_id.clone(),
        outcome: d.outcome,
        job_kind: up.and_then(|u| u.job_kind),
        sandbox_id: d.sandbox_id,
        repo,
        at: e.at,
        tz_offset_min: e.tz_offset_min,
        reason: d.reason,
        cost_micros: d.cost_micros,
        cost_source: d.cost_source,
        lifetime_secs: d.lifetime_secs,
        idle_secs: d.idle_secs,
    }
}

/// Keeps the earliest line per sandbox id. A tie keeps the line that comes
/// first in the log.
fn first_by_id<T>(
    events: &[Event],
    pick: impl Fn(&Body) -> Option<(String, T)>,
) -> BTreeMap<String, (&Event, T)> {
    best_by_id(events, |_| (false, false), pick)
}

/// Ranks two `down` lines for one sandbox. A line with a cost beats one
/// without, and any reason beats `gone`. A reaper pass can log `gone` for
/// a sandbox that a CLI `down` deleted a moment before, and the CLI line
/// holds the real cost and reason.
fn down_rank(d: &Down) -> (bool, bool) {
    (d.cost_micros.is_none(), d.reason == DownReason::Gone)
}

/// Keeps one line per sandbox id: the lowest `rank`, then the earliest
/// `at`, then the first in the log.
fn best_by_id<T, R: Ord>(
    events: &[Event],
    rank: impl Fn(&T) -> R,
    pick: impl Fn(&Body) -> Option<(String, T)>,
) -> BTreeMap<String, (&Event, T)> {
    let mut seen = BTreeSet::new();
    let mut picked: Vec<(usize, &Event, String, T)> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| pick(&e.body).map(|(id, t)| (i, e, id, t)))
        .collect();
    picked.sort_by_key(|p| (rank(&p.3), p.1.at, p.0));
    picked
        .into_iter()
        .filter(|(_, _, id, _)| seen.insert(id.clone()))
        .map(|(_, e, id, t)| (id, (e, t)))
        .collect()
}

/// A delegate with no first time had one reaper sighting, so its length
/// is unknown, not zero.
fn job_secs(d: &Delegate) -> Option<u64> {
    d.first_activity
        .map(|first| d.last_activity.saturating_sub(first))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::CostSource;

    fn down_line(at: u64, reason: DownReason, cost: Option<u64>) -> Event {
        Event {
            v: 1,
            install_id: "0123456789abcdef".into(),
            at,
            tz_offset_min: 0,
            body: Body::Down(Down {
                sandbox_id: "bx_example1".into(),
                repo: Some("octo-user/sample-repo".into()),
                reason,
                cost_micros: cost,
                cost_source: if cost.is_some() {
                    CostSource::Usage
                } else {
                    CostSource::None
                },
                lifetime_secs: Some(60),
                idle_secs: Some(5),
                outcome: None,
            }),
        }
    }

    #[test]
    fn a_costed_down_beats_an_earlier_gone_line() {
        let events = [
            down_line(100, DownReason::Gone, None),
            down_line(101, DownReason::User, Some(530)),
        ];
        let t = &join(&events).teardowns;
        assert_eq!(t.len(), 1);
        assert_eq!(
            (t[0].reason, t[0].cost_micros),
            (DownReason::User, Some(530))
        );
    }

    #[test]
    fn equal_lines_keep_the_earliest() {
        let events = [
            down_line(200, DownReason::User, Some(9)),
            down_line(100, DownReason::Idle, Some(7)),
        ];
        assert_eq!(join(&events).teardowns[0].cost_micros, Some(7));
    }
}
