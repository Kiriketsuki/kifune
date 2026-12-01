//! Joins log lines into runs and teardowns. A run is one `up` attempt. A
//! teardown is one deleted sandbox. A retried `down` writes a second line
//! for the same sandbox, so the join keeps the first line per sandbox.

use std::collections::{BTreeMap, BTreeSet};

use crate::events::{Body, CostSource, Delegate, Down, DownReason, Event};

/// The repo name for a sandbox that no line names.
pub const UNKNOWN_REPO: &str = "(unknown)";

/// One `up` attempt with what later lines say about its sandbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub sandbox_id: Option<String>,
    pub repo: String,
    /// Unix seconds when the run started.
    pub started_at: u64,
    pub tz_offset_min: i32,
    /// The time to a linked sandbox, for a run that linked.
    pub link_ms: Option<u64>,
    pub failed_step: Option<String>,
    /// From the first to the last thread activity that the reaper saw.
    pub job_secs: Option<u64>,
}

/// One deleted sandbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Teardown {
    pub sandbox_id: String,
    pub repo: String,
    pub at: u64,
    pub tz_offset_min: i32,
    pub reason: DownReason,
    pub cost_micros: Option<u64>,
    pub cost_source: CostSource,
    pub lifetime_secs: Option<u64>,
    pub idle_secs: Option<u64>,
    pub job_secs: Option<u64>,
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
    let downs = first_by_id(events, |b| match b {
        Body::Down(d) => Some((d.sandbox_id.clone(), d.clone())),
        _ => None,
    });
    let ups: BTreeMap<String, String> = events
        .iter()
        .filter_map(|e| match &e.body {
            Body::Up(u) => Some((u.sandbox_id.clone()?, u.repo.clone())),
            _ => None,
        })
        .collect();
    let runs = events
        .iter()
        .filter_map(|e| match &e.body {
            Body::Up(u) => Some(Run {
                sandbox_id: u.sandbox_id.clone(),
                repo: u.repo.clone(),
                started_at: e.at.saturating_sub(u.total_ms / 1000),
                tz_offset_min: e.tz_offset_min,
                link_ms: u.failed_step.is_none().then_some(u.total_ms),
                failed_step: u.failed_step.clone(),
                job_secs: u.sandbox_id.as_ref().and_then(|id| jobs.get(id)).copied(),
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
    ups: &BTreeMap<String, String>,
    jobs: &BTreeMap<String, u64>,
) -> Teardown {
    let repo = d
        .repo
        .or_else(|| ups.get(&d.sandbox_id).cloned())
        .unwrap_or_else(|| UNKNOWN_REPO.to_string());
    Teardown {
        job_secs: jobs.get(&d.sandbox_id).copied(),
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
    let mut seen = BTreeSet::new();
    let mut ordered: Vec<(usize, &Event)> = events.iter().enumerate().collect();
    ordered.sort_by_key(|(i, e)| (e.at, *i));
    ordered
        .into_iter()
        .filter_map(|(_, e)| pick(&e.body).map(|(id, t)| (id, (e, t))))
        .filter(|(id, _)| seen.insert(id.clone()))
        .collect()
}

/// A delegate with no first time had one reaper sighting, so its length
/// is unknown, not zero.
fn job_secs(d: &Delegate) -> Option<u64> {
    d.first_activity
        .map(|first| d.last_activity.saturating_sub(first))
}
