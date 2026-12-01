//! The record holders: the fastest link, the longest job, and the
//! cheapest and the priciest run.

use super::calendar;
use super::runs::{Run, Teardown};
use super::{Record, Records};

/// Picks the best item by `key`. On a tie the earliest item wins, so the
/// record never changes when a later run only matches it.
fn best<T>(items: impl Iterator<Item = (u64, u64, T)>, lowest: bool) -> Option<(u64, u64, T)> {
    items.fold(None, |acc, (value, at, t)| match acc {
        Some((v, _, _)) if (lowest && value > v) || (!lowest && value < v) => acc,
        Some((v, a, _)) if value == v && a <= at => acc,
        _ => Some((value, at, t)),
    })
}

fn record(found: Option<(u64, u64, (&str, i32))>) -> Option<Record> {
    found.map(|(value, at, (repo, tz))| Record {
        value,
        date: calendar::date_text(calendar::local_day(at, tz)),
        repo: repo.to_string(),
    })
}

pub fn records(runs: &[Run], tds: &[Teardown]) -> Records {
    let link = runs
        .iter()
        .filter_map(|r| Some((r.link_ms?, r.started_at, (r.repo.as_str(), r.tz_offset_min))));
    let job = tds
        .iter()
        .filter_map(|t| Some((t.job_secs?, t.at, (t.repo.as_str(), t.tz_offset_min))));
    let cost = || {
        tds.iter()
            .filter_map(|t| Some((t.cost_micros?, t.at, (t.repo.as_str(), t.tz_offset_min))))
    };
    Records {
        fastest_link_ms: record(best(link, true)),
        longest_job_secs: record(best(job, false)),
        cheapest_run_micros: record(best(cost(), true)),
        priciest_run_micros: record(best(cost(), false)),
    }
}
