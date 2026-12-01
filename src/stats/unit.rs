//! The teardown stats and the unit costs.

use std::collections::BTreeMap;

use super::math;
use super::runs::Teardown;
use super::{TeardownStats, Unit};
use crate::events::DownReason;

pub fn teardown_stats(tds: &[Teardown]) -> TeardownStats {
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

pub fn unit(tds: &[Teardown]) -> Unit {
    let costed: Vec<&Teardown> = tds.iter().filter(|t| t.cost_micros.is_some()).collect();
    let total = math::sat_sum(costed.iter().filter_map(|t| t.cost_micros));
    let with_job: Vec<(u64, u64)> = costed
        .iter()
        .filter_map(|t| Some((t.cost_micros?, t.job_secs?)))
        .collect();
    let job_cost = math::sat_sum(with_job.iter().map(|p| p.0));
    let job_secs = math::sat_sum(with_job.iter().map(|p| p.1));
    Unit {
        cost_per_sandbox_micros: math::div_round(total, costed.len() as u64),
        cost_per_job_minute_micros: math::div_round(job_cost.saturating_mul(60), job_secs),
    }
}
