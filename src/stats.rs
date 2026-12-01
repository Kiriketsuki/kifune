//! `kifune stats`: numbers about how this install uses kifune and boat.
//!
//! Every function in this module and its children is pure. `compute` takes
//! the parsed log, a filter and the clock, and returns a `Report`. The
//! command in `commands::stats` reads the file and prints the report, so
//! tests run on fixtures with no I/O. `docs/stats.md` defines each stat.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::events::{Body, CostSource, DownReason, Event};

pub mod calendar;
pub mod health;
pub mod math;
pub mod money;
pub mod peers;
pub mod plan;
mod records;
pub mod render;
mod render_parts;
pub mod render_plan;
mod render_sections;
pub mod runs;
pub mod scope;
pub mod worth;

use calendar::Streaks;
use math::{Bucket, Dist};
use runs::{Run, Teardown};
use scope::Context;

/// The version of the `--json` schema. A change that removes or renames a
/// field raises it.
pub const SCHEMA_VERSION: u32 = 1;

/// How many repos the top list shows.
const TOP_REPOS: usize = 5;

/// Which lines count. `since` is a local day number from
/// `calendar::parse_date`. `repo` matches `owner/name` and `machine` a
/// machine name, both without case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub since: Option<i64>,
    pub repo: Option<String>,
    pub machine: Option<String>,
}

/// The clock that `compute` reads instead of the system time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub now: u64,
    pub tz_offset_min: i32,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Totals {
    /// `up` attempts that got past the guard. A refusal is not a run.
    pub runs: u64,
    /// Guard refusals: no sandbox existed.
    pub refused: u64,
    /// `up` attempts for an owner in `explicit_owners` that passed the
    /// guard, from the `explicit` lines. The text report leaves it out.
    pub explicit_runs: u64,
    pub linked: u64,
    pub failed: u64,
    pub failures_by_step: BTreeMap<String, u64>,
    pub sandboxes_deleted: u64,
    pub sandbox_seconds: u64,
    pub cost_micros: u64,
    /// How many deleted sandboxes had a cost. A gap means boat sent none.
    pub sandboxes_with_cost: u64,
    /// Deleted sandboxes by the source of their cost.
    pub cost_sources: BTreeMap<CostSource, u64>,
}

/// One record holder. `value` is in the unit that the field name gives.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub value: u64,
    pub date: String,
    pub repo: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Records {
    pub fastest_link_ms: Option<Record>,
    pub longest_job_secs: Option<Record>,
    pub cheapest_run_micros: Option<Record>,
    pub priciest_run_micros: Option<Record>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct RepoRow {
    pub repo: String,
    pub runs: u64,
    pub cost_micros: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BusiestDay {
    pub date: String,
    pub runs: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Habits {
    /// Runs by local weekday (Monday first) and local hour.
    pub punch_card: Vec<Vec<u64>>,
    pub active_days: u64,
    pub streaks: Streaks,
    pub busiest_day: Option<BusiestDay>,
    pub top_repos: Vec<RepoRow>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct TeardownStats {
    pub by_reason: BTreeMap<DownReason, u64>,
    /// The median seconds from the last activity to an idle reap.
    pub median_idle_before_reap_secs: Option<u64>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub cost_per_sandbox_micros: Option<u64>,
    /// The cost per job-minute, from the sandboxes with a job only.
    pub cost_per_job_minute_micros: Option<u64>,
}

/// Everything `kifune stats` shows. `--json` prints this struct.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub schema: u32,
    pub generated_at: u64,
    pub tz_offset_min: i32,
    pub since: Option<String>,
    pub repo: Option<String>,
    pub machine: Option<String>,
    /// True when the log has rolled over. The report then covers only the
    /// events from `log_since` on, not all time.
    pub log_rotated: bool,
    /// The local date of the oldest event in the log, or null for an empty
    /// log.
    pub log_since: Option<String>,
    pub totals: Totals,
    pub link_ms: Option<Dist>,
    pub link_histogram: Vec<Bucket>,
    pub job_secs: Option<Dist>,
    pub records: Records,
    pub habits: Habits,
    pub teardown: TeardownStats,
    /// The summed job time that ran on boat, not on this machine. It is an
    /// estimate: a job may not have run locally at the same speed.
    pub laptop_relief_secs_estimate: u64,
    pub unit: Unit,
    pub cost_by_repo: BTreeMap<String, u64>,
    pub worth_it: worth::WorthIt,
    pub money: money::Money,
    pub health: health::Health,
    /// True when the report shows each explicit-owner repo as
    /// `private work`. `--json` always folds.
    pub private_folded: bool,
    /// The peers and how fresh their events are. `compute` leaves it
    /// empty, and the command fills it.
    pub peers: Vec<peers::PeerStatus>,
    /// The live boat plan. `compute` leaves it `None`, and the command
    /// fills it. `--json` omits the field when it is `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<plan::PlanSection>,
}

impl Report {
    /// True when the filtered log holds no run and no teardown.
    pub fn is_empty(&self) -> bool {
        self.totals.runs == 0 && self.totals.refused == 0 && self.totals.sandboxes_deleted == 0
    }
}

/// Computes every stat from `events`, with no machine names and no
/// private repos.
pub fn compute(events: &[Event], filter: &Filter, clock: Clock) -> Report {
    compute_with(events, filter, clock, &Context::default())
}

/// Computes every stat from `events`. `ctx` names the machines and folds
/// the private repos after the filter, so `--repo` still finds one.
pub fn compute_with(events: &[Event], filter: &Filter, clock: Clock, ctx: &Context) -> Report {
    let joined = runs::join(events);
    let (refused, runs): (Vec<Run>, Vec<Run>) = joined
        .runs
        .into_iter()
        .filter(|r| {
            keep(
                filter,
                ctx,
                &r.repo,
                r.started_at,
                r.tz_offset_min,
                &r.install_id,
            )
        })
        .map(|r| Run {
            repo: ctx.repo_name(&r.repo),
            ..r
        })
        .partition(Run::is_refused);
    let tds: Vec<Teardown> = joined
        .teardowns
        .into_iter()
        .filter(|t| keep(filter, ctx, &t.repo, t.at, t.tz_offset_min, &t.install_id))
        .map(|t| Teardown {
            repo: ctx.repo_name(&t.repo),
            ..t
        })
        .collect();
    let today = calendar::local_day(clock.now, clock.tz_offset_min);
    let links: Vec<u64> = runs.iter().filter_map(|r| r.link_ms).collect();
    let jobs: Vec<u64> = tds.iter().filter_map(|t| t.job_secs).collect();
    let cost_by_repo = cost_by_repo(&tds);
    Report {
        schema: SCHEMA_VERSION,
        generated_at: clock.now,
        tz_offset_min: clock.tz_offset_min,
        since: filter.since.map(calendar::date_text),
        log_rotated: false,
        log_since: events
            .iter()
            .min_by_key(|e| e.at)
            .map(|e| calendar::date_text(calendar::local_day(e.at, e.tz_offset_min))),
        repo: filter.repo.as_deref().map(|r| ctx.repo_name(r)),
        machine: filter.machine.clone(),
        totals: totals(
            &runs,
            refused.len() as u64,
            explicit_runs(events, filter, ctx),
            &tds,
        ),
        link_ms: math::dist(&links),
        link_histogram: math::histogram(&links, &math::LINK_EDGES),
        job_secs: math::dist(&jobs),
        records: records::records(&runs, &tds),
        habits: habits(&runs, &tds, clock),
        teardown: teardown_stats(&tds),
        laptop_relief_secs_estimate: jobs.iter().sum(),
        unit: unit(&tds),
        cost_by_repo,
        worth_it: worth::compute(&runs, &tds, ctx),
        money: money::compute(&tds, ctx, today),
        health: health::compute(&runs, &tds, today),
        private_folded: ctx.fold_private,
        peers: Vec::new(),
        plan: None,
    }
}

fn keep(filter: &Filter, ctx: &Context, repo: &str, at: u64, tz: i32, install: &str) -> bool {
    let day_ok = filter
        .since
        .is_none_or(|d| calendar::local_day(at, tz) >= d);
    let repo_ok = filter
        .repo
        .as_ref()
        .is_none_or(|r| r.eq_ignore_ascii_case(repo));
    let machine_ok = filter
        .machine
        .as_ref()
        .is_none_or(|m| m.eq_ignore_ascii_case(ctx.machine(install)));
    day_ok && repo_ok && machine_ok
}

/// Counts the `explicit` lines that the filter keeps.
fn explicit_runs(events: &[Event], filter: &Filter, ctx: &Context) -> u64 {
    events
        .iter()
        .filter(|e| match &e.body {
            Body::Explicit(x) => keep(filter, ctx, &x.repo, e.at, e.tz_offset_min, &e.install_id),
            _ => false,
        })
        .count() as u64
}

fn totals(runs: &[Run], refused: u64, explicit_runs: u64, tds: &[Teardown]) -> Totals {
    let failures_by_step =
        runs.iter()
            .filter_map(|r| r.failed_step.clone())
            .fold(BTreeMap::new(), |mut m, s| {
                *m.entry(s).or_insert(0) += 1;
                m
            });
    let failed = failures_by_step.values().sum();
    Totals {
        runs: runs.len() as u64,
        refused,
        explicit_runs,
        linked: runs.len() as u64 - failed,
        failed,
        failures_by_step,
        sandboxes_deleted: tds.len() as u64,
        sandbox_seconds: tds.iter().filter_map(|t| t.lifetime_secs).sum(),
        cost_micros: tds.iter().filter_map(|t| t.cost_micros).sum(),
        sandboxes_with_cost: tds.iter().filter(|t| t.cost_micros.is_some()).count() as u64,
        cost_sources: tds.iter().fold(BTreeMap::new(), |mut m, t| {
            *m.entry(t.cost_source).or_insert(0) += 1;
            m
        }),
    }
}

fn cost_by_repo(tds: &[Teardown]) -> BTreeMap<String, u64> {
    tds.iter()
        .filter_map(|t| Some((t.repo.clone(), t.cost_micros?)))
        .fold(BTreeMap::new(), |mut m, (repo, c)| {
            *m.entry(repo).or_insert(0) += c;
            m
        })
}

fn habits(runs: &[Run], tds: &[Teardown], clock: Clock) -> Habits {
    let mut punch = vec![vec![0u64; 24]; 7];
    let mut per_day: BTreeMap<i64, u64> = BTreeMap::new();
    for r in runs {
        let day = calendar::local_day(r.started_at, r.tz_offset_min);
        punch[calendar::weekday(day)][calendar::local_hour(r.started_at, r.tz_offset_min)] += 1;
        *per_day.entry(day).or_insert(0) += 1;
    }
    let days: Vec<i64> = per_day.keys().copied().collect();
    let today = calendar::local_day(clock.now, clock.tz_offset_min);
    let busiest_day = per_day
        .iter()
        .fold(None::<(i64, u64)>, |acc, (&d, &n)| match acc {
            Some((_, best)) if best >= n => acc,
            _ => Some((d, n)),
        })
        .map(|(d, n)| BusiestDay {
            date: calendar::date_text(d),
            runs: n,
        });
    Habits {
        punch_card: punch,
        active_days: days.len() as u64,
        streaks: calendar::streaks(&days, today),
        busiest_day,
        top_repos: top_repos(runs, tds),
    }
}

fn top_repos(runs: &[Run], tds: &[Teardown]) -> Vec<RepoRow> {
    let costs = cost_by_repo(tds);
    let names: BTreeSet<&str> = runs.iter().map(|r| r.repo.as_str()).collect();
    let mut rows: Vec<RepoRow> = names
        .into_iter()
        .map(|repo| RepoRow {
            repo: repo.to_string(),
            runs: runs.iter().filter(|r| r.repo == repo).count() as u64,
            cost_micros: costs.get(repo).copied().unwrap_or(0),
        })
        .collect();
    rows.sort_by(|a, b| {
        b.runs
            .cmp(&a.runs)
            .then(b.cost_micros.cmp(&a.cost_micros))
            .then(a.repo.cmp(&b.repo))
    });
    rows.into_iter().take(TOP_REPOS).collect()
}

fn teardown_stats(tds: &[Teardown]) -> TeardownStats {
    let by_reason = tds.iter().fold(BTreeMap::new(), |mut m, t| {
        *m.entry(t.reason).or_insert(0) += 1;
        m
    });
    let mut idle: Vec<u64> = tds
        .iter()
        .filter(|t| matches!(t.reason, DownReason::Idle | DownReason::NeverUsed))
        .filter_map(|t| t.idle_secs)
        .collect();
    idle.sort_unstable();
    TeardownStats {
        by_reason,
        median_idle_before_reap_secs: math::nearest_rank(&idle, 50),
    }
}

fn unit(tds: &[Teardown]) -> Unit {
    let costed: Vec<&Teardown> = tds.iter().filter(|t| t.cost_micros.is_some()).collect();
    let total: u64 = costed.iter().filter_map(|t| t.cost_micros).sum();
    let with_job: Vec<(u64, u64)> = costed
        .iter()
        .filter_map(|t| Some((t.cost_micros?, t.job_secs?)))
        .collect();
    let job_cost: u64 = with_job.iter().map(|p| p.0).sum();
    let job_secs: u64 = with_job.iter().map(|p| p.1).sum();
    Unit {
        cost_per_sandbox_micros: math::div_round(total, costed.len() as u64),
        cost_per_job_minute_micros: math::div_round(job_cost.saturating_mul(60), job_secs),
    }
}
