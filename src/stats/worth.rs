//! Worth it: the job time that left each machine, the machine load when
//! each job left, and the cost per laptop-hour saved.

use std::collections::BTreeMap;

use serde::Serialize;

use super::math;
use super::runs::{Run, Teardown};
use super::scope::Context;

/// How busy the governor was when one job left: `busy` of `slots`.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SlotCount {
    pub busy: u32,
    pub slots: u32,
    /// The linked runs that left at this level.
    pub runs: u64,
}

/// The worth-it numbers of one machine.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct MachineWorth {
    pub machine: String,
    /// The deleted sandboxes with a known job time.
    pub jobs: u64,
    /// The summed job time of those sandboxes.
    pub job_secs: u64,
    /// The linked runs of this machine.
    pub linked_runs: u64,
    /// The p50 of the 1 minute load at the start of each linked run, times
    /// 100. `None` when no run recorded a load.
    pub load_1m_p50_x100: Option<u64>,
    /// The linked runs per governor level, busiest first.
    pub governor: Vec<SlotCount>,
    /// The linked runs that left while every governor slot was busy.
    pub left_full_governor: u64,
    pub cost_per_laptop_hour_micros: Option<u64>,
}

/// The worth-it section.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct WorthIt {
    /// One row per machine, by job time, most first.
    pub machines: Vec<MachineWorth>,
    pub job_secs: u64,
    /// The cost of the sandboxes with a job over their job hours. It is an
    /// estimate: the same work can take a different time on the laptop.
    pub cost_per_laptop_hour_micros: Option<u64>,
}

/// Computes the section from the filtered runs and teardowns.
pub fn compute(runs: &[Run], tds: &[Teardown], ctx: &Context) -> WorthIt {
    let mut names: Vec<&str> = runs
        .iter()
        .map(|r| ctx.machine(&r.install_id))
        .chain(tds.iter().map(|t| ctx.machine(&t.install_id)))
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut machines: Vec<MachineWorth> = names
        .into_iter()
        .map(|name| {
            let rs: Vec<&Run> = runs
                .iter()
                .filter(|r| ctx.machine(&r.install_id) == name)
                .collect();
            let ts: Vec<&Teardown> = tds
                .iter()
                .filter(|t| ctx.machine(&t.install_id) == name)
                .collect();
            machine(name, &rs, &ts)
        })
        .collect();
    machines.sort_by(|a, b| b.job_secs.cmp(&a.job_secs).then(a.machine.cmp(&b.machine)));
    let all: Vec<&Teardown> = tds.iter().collect();
    WorthIt {
        machines,
        job_secs: math::sat_sum(tds.iter().filter_map(|t| t.job_secs)),
        cost_per_laptop_hour_micros: per_laptop_hour(&all),
    }
}

fn machine(name: &str, runs: &[&Run], tds: &[&Teardown]) -> MachineWorth {
    let linked: Vec<&&Run> = runs.iter().filter(|r| r.failed_step.is_none()).collect();
    let mut loads: Vec<u64> = linked
        .iter()
        .filter_map(|r| r.load_1m_x100.map(u64::from))
        .collect();
    loads.sort_unstable();
    let levels = linked
        .iter()
        .filter_map(|r| Some((r.governor_busy?, r.governor_slots?)))
        .filter(|(_, slots)| *slots > 0)
        .fold(BTreeMap::new(), |mut m, k| {
            *m.entry(k).or_insert(0u64) += 1;
            m
        });
    let left_full_governor = levels
        .iter()
        .filter(|((busy, slots), _)| busy >= slots)
        .map(|(_, n)| n)
        .sum();
    let mut governor: Vec<SlotCount> = levels
        .into_iter()
        .map(|((busy, slots), runs)| SlotCount { busy, slots, runs })
        .collect();
    governor.sort_by(|a, b| b.busy.cmp(&a.busy).then(b.slots.cmp(&a.slots)));
    MachineWorth {
        machine: name.to_string(),
        jobs: tds.iter().filter(|t| t.job_secs.is_some()).count() as u64,
        job_secs: math::sat_sum(tds.iter().filter_map(|t| t.job_secs)),
        linked_runs: linked.len() as u64,
        load_1m_p50_x100: math::nearest_rank(&loads, 50),
        governor,
        left_full_governor,
        cost_per_laptop_hour_micros: per_laptop_hour(tds),
    }
}

/// The cost of the sandboxes with both a cost and a job, over their job
/// hours. A sandbox with no job adds neither cost nor time.
fn per_laptop_hour(tds: &[&Teardown]) -> Option<u64> {
    let pairs: Vec<(u64, u64)> = tds
        .iter()
        .filter_map(|t| Some((t.cost_micros?, t.job_secs?)))
        .collect();
    let cost = math::sat_sum(pairs.iter().map(|p| p.0));
    let secs = math::sat_sum(pairs.iter().map(|p| p.1));
    math::div_round(cost.saturating_mul(3600), secs)
}
