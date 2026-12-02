//! The reaper decision function. It is pure: the caller gathers the inputs,
//! and `commands::reap` acts on the result.
//!
//! The reaper is a reconcile loop. It compares `state.json` with the boat
//! list of `kifune=1` sandboxes and picks the sandboxes to tear down. The
//! thread probe, the thread list parser and the timestamp parser live in
//! submodules, so each stays small and testable without boat.

use std::collections::BTreeMap;

use crate::state::Entry;

mod busy;
mod clock;
mod threads;

pub use busy::{probe_command, probe_threads, project_path};
pub use clock::{now_secs, parse_rfc3339};
pub use threads::{BUSY_STATUSES, Probe, parse_busy, parse_probe};

/// A never-used sandbox lives this many idle windows after `boat_up`
/// returns. An agent sends its first thread or exec within a minute or two,
/// so one window is enough. Each never-used sandbox used to cost three
/// windows of pure idle time. See issue #47.
const NEVER_USED_FACTOR: u64 = 1;

/// A sandbox whose `up` never finished lives this many idle windows from
/// creation. It covers a slow `up` and an `up` that crashed.
const UNREADY_FACTOR: u64 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Keep,
    /// The sandbox has a busy thread. The caller sets `last_busy_at` to
    /// now and `ever_busy` to true.
    MarkBusy,
    /// The sandbox has threads, none busy, with activity at `at` that state
    /// does not hold yet. A short run between two reaper ticks leaves only
    /// this trace. The caller sets `last_busy_at` to the later of its value
    /// and `at`, and `ever_busy` to true.
    MarkActive {
        at: u64,
    },
    /// Tear down a tracked sandbox. `reason` is one of `gone`, `ttl`,
    /// `idle` and `never-used`.
    Reap {
        reason: String,
    },
    /// boat lists a `kifune=1` sandbox that state does not track.
    ReapOrphan,
}

/// Returns one `(sandbox_id, Action)` pair per tracked entry, then one pair
/// per untracked boat id.
///
/// `probes` maps a sandbox id to the probe result. A missing id means the
/// probe failed. A failed probe never reaps, except past the TTL.
///
/// The TTL check comes first, even before a busy result. The TTL is the
/// hard cost cap, and boat stops the sandbox at its own TTL anyway.
pub fn decide(
    now: u64,
    entries: &[Entry],
    boat_ids: &[String],
    probes: &BTreeMap<String, Probe>,
    idle_minutes: u64,
    ttl_minutes: u64,
) -> Vec<(String, Action)> {
    let limits = Limits {
        idle: idle_minutes.saturating_mul(60),
        ttl: ttl_minutes.saturating_mul(60),
    };
    let tracked = entries.iter().map(|e| {
        let present = boat_ids.contains(&e.sandbox_id);
        let action = decide_entry(now, e, present, probes.get(&e.sandbox_id), &limits);
        (e.sandbox_id.clone(), action)
    });
    let orphans = boat_ids
        .iter()
        .filter(|id| !entries.iter().any(|e| e.sandbox_id == **id))
        .map(|id| (id.clone(), Action::ReapOrphan));
    tracked.chain(orphans).collect()
}

/// The two time limits in seconds.
struct Limits {
    idle: u64,
    ttl: u64,
}

fn decide_entry(
    now: u64,
    entry: &Entry,
    present: bool,
    probe: Option<&Probe>,
    limits: &Limits,
) -> Action {
    let reap = |reason: &str| Action::Reap {
        reason: reason.to_string(),
    };
    if !present {
        return reap("gone");
    }
    let age = now.saturating_sub(entry.created_at);
    if age > limits.ttl {
        return reap("ttl");
    }
    if is_exec_running(now, entry) {
        return Action::Keep;
    }
    let Some(probe) = probe else {
        return Action::Keep;
    };
    if probe.busy {
        return Action::MarkBusy;
    }
    if probe.threads > 0 && probe.latest_activity.is_none() {
        // The parser refuses this shape. Keep the sandbox when a caller
        // builds it anyway, because the idle start is unknown.
        return Action::Keep;
    }
    let seen = seen_activity(now, entry, probe);
    let fallback = entry.last_busy_at.unwrap_or(entry.created_at);
    // A `boat_exec` call writes `last_busy_at` without `ever_busy`, so an
    // exec-only sandbox counts as used and reaps as `idle`.
    let last = seen
        .or(entry.ever_busy.then_some(fallback))
        .or(entry.last_busy_at);
    match last {
        Some(last) if now.saturating_sub(last) > limits.idle => reap("idle"),
        None if never_used_too_long(now, entry, limits) => reap("never-used"),
        _ => match seen {
            Some(at) if !entry.ever_busy || entry.last_busy_at != Some(at) => {
                Action::MarkActive { at }
            }
            _ => Action::Keep,
        },
    }
}

/// True while a `boat_exec` call can still run on the sandbox.
pub fn is_exec_running(now: u64, entry: &Entry) -> bool {
    entry.busy_until.is_some_and(|until| now < until)
}

/// True when a sandbox with no activity has waited past its window: one
/// idle window from the end of `up`, or three from creation when `up`
/// never finished.
fn never_used_too_long(now: u64, entry: &Entry, limits: &Limits) -> bool {
    match entry.ready_at {
        Some(ready) => now.saturating_sub(ready) > limits.idle.saturating_mul(NEVER_USED_FACTOR),
        None => now.saturating_sub(entry.created_at) > limits.idle.saturating_mul(UNREADY_FACTOR),
    }
}

/// Returns the later of `last_busy_at` and the latest thread activity, when
/// the probe saw a thread with an activity time. A thread time past `now`
/// comes from clock skew on the sandbox, so it counts as `now`.
fn seen_activity(now: u64, entry: &Entry, probe: &Probe) -> Option<u64> {
    let latest = probe.latest_activity.filter(|_| probe.threads > 0)?;
    Some(latest.min(now).max(entry.last_busy_at.unwrap_or(0)))
}
