//! Teardown: unlink, then delete, then forget. `down`, the reaper and the
//! `up` rollback all use it, so it also writes the `down` stats line.

use crate::boat::{BoatApi, Sandbox};
use crate::error::{Error, Result};
use crate::events::clean_text;
use crate::events::{self, Body, CostSource, Delegate, Down, DownReason, Event, Outcome};
use crate::reaper;
use crate::state::{self, Entry, Store};
use crate::t3::T3Cli;

/// Why a teardown runs, and which install it runs for. The install id goes
/// into the stats line. `outcome` is how the work ended, when the caller
/// of `down` said so.
#[derive(Debug, Clone, Copy)]
pub struct Why<'a> {
    pub reason: DownReason,
    pub install_id: &'a str,
    pub outcome: Option<Outcome>,
}

/// What kifune knew about a sandbox just before the delete.
struct Before {
    entry: Option<Entry>,
    listed: Option<Sandbox>,
    cost: Option<(u64, CostSource)>,
}

/// Unlinks `env_id` when it is known, deletes the sandbox, and removes the
/// state entry.
///
/// A failed unlink does not stop the delete, because a running sandbox
/// costs money and a stale link does not. The state entry stays when either
/// call fails, so the next `down` or reaper pass retries the unlink. boat
/// answers 404 for a deleted sandbox, and the client counts that as
/// success, so a second run is safe. A second run can write a second
/// `down` line, and the stats reader keeps only the first.
pub fn teardown(
    boat: &dyn BoatApi,
    t3: &dyn T3Cli,
    store: &Store,
    sandbox_id: &str,
    env_id: Option<&str>,
    why: &Why,
) -> Result<()> {
    let before = read_before(boat, store, sandbox_id, why.reason);
    let unlinked = env_id.map_or(Ok(()), |id| t3.unlink(id));
    let deleted = boat.delete(sandbox_id);
    if deleted.is_ok() {
        record_down(store, sandbox_id, &before, why);
    }
    match (unlinked, deleted) {
        (Ok(()), Ok(())) => {
            store.update(|s| state::without(&s, sandbox_id))?;
            Ok(())
        }
        (Err(u), Ok(())) => Err(u),
        (Ok(()), Err(d)) => Err(d),
        (Err(u), Err(d)) => Err(Error::Step {
            step: "down".to_string(),
            detail: clean_text(&format!("unlink failed: {u}. delete failed: {d}")),
        }),
    }
}

/// Returns the environment id that state holds for `sandbox_id`.
pub fn tracked_env_id(store: &Store, sandbox_id: &str) -> Result<Option<String>> {
    let st = store.load()?;
    Ok(st
        .sandboxes
        .into_iter()
        .find(|e| e.sandbox_id == sandbox_id)
        .and_then(|e| e.environment_id))
}

/// Reads the state entry and the cost. A failed read goes to stderr and
/// gives `None`, because stats must never block a delete.
///
/// The live client bounds each boat read with a short timeout and no
/// retry: 3 s for `/usage` and 2 s for the list. kifune reads the list only
/// when `/usage` gives no cost or state has no entry, so the cost read
/// delays a delete by 5 s at most. A `gone` sandbox makes no boat read.
fn read_before(boat: &dyn BoatApi, store: &Store, sandbox_id: &str, reason: DownReason) -> Before {
    let entry = match store.load() {
        Ok(st) => st
            .sandboxes
            .into_iter()
            .find(|e| e.sandbox_id == sandbox_id),
        Err(e) => {
            stats_warn("cannot read state", &e);
            None
        }
    };
    // boat no longer lists a `gone` sandbox, so any cost read for it is a
    // guess. Stats show its cost as unknown.
    if reason == DownReason::Gone {
        return Before {
            entry,
            listed: None,
            cost: None,
        };
    }
    let usage = match boat.usage(sandbox_id) {
        Ok(v) => v.as_ref().and_then(events::cost_micros),
        Err(e) => {
            stats_warn("cannot read the usage", &e);
            None
        }
    };
    let listed = if usage.is_none() || entry.is_none() {
        read_listed(boat, sandbox_id)
    } else {
        None
    };
    let list_cost = || listed.as_ref()?.cost.as_ref().and_then(events::cost_micros);
    let cost = usage
        .map(|c| (c, CostSource::Usage))
        .or_else(|| list_cost().map(|c| (c, CostSource::List)));
    Before {
        entry,
        listed,
        cost,
    }
}

fn read_listed(boat: &dyn BoatApi, sandbox_id: &str) -> Option<Sandbox> {
    boat.listed_with_cost(sandbox_id).unwrap_or_else(|e| {
        stats_warn("cannot read the boat list", &e);
        None
    })
}

fn stats_warn(what: &str, e: &Error) {
    crate::stderr_line!("kifune: stats: {what}: {}", clean_text(&e.to_string()));
}

/// Writes the `delegate` line when the reaper saw thread activity, then the
/// `down` line.
fn record_down(store: &Store, sandbox_id: &str, before: &Before, why: &Why) {
    let now = reaper::now_secs();
    let repo = repo_of(before);
    if let Some(d) = delegate_of(sandbox_id, repo.as_deref(), before) {
        events::record(store, &Event::now(why.install_id, Body::Delegate(d)));
    }
    let created = created_of(before);
    let last_active = before
        .entry
        .as_ref()
        .and_then(|e| e.last_busy_at)
        .or(created);
    let down = Down {
        sandbox_id: sandbox_id.to_string(),
        repo,
        reason: why.reason,
        cost_micros: before.cost.map(|c| c.0),
        cost_source: before.cost.map_or(CostSource::None, |c| c.1),
        lifetime_secs: created.map(|c| now.saturating_sub(c)),
        idle_secs: last_active.map(|t| now.saturating_sub(t)),
        outcome: why.outcome,
    };
    events::record(store, &Event::now(why.install_id, Body::Down(down)));
}

fn delegate_of(sandbox_id: &str, repo: Option<&str>, before: &Before) -> Option<Delegate> {
    let entry = before.entry.as_ref().filter(|e| e.ever_busy)?;
    Some(Delegate {
        sandbox_id: sandbox_id.to_string(),
        repo: repo.unwrap_or(&entry.repo).to_string(),
        first_activity: entry.first_busy_at,
        // A `boat_exec` call moves `last_busy_at`, so the job time uses the
        // thread clock. Older state lacks it and falls back.
        last_activity: entry.last_thread_at.or(entry.last_busy_at)?,
    })
}

/// The repo from state, else from the `kifune.repo` label. The label holds
/// `owner.name`, and a GitHub owner never holds a dot.
fn repo_of(before: &Before) -> Option<String> {
    if let Some(e) = &before.entry {
        return Some(e.repo.clone());
    }
    let label = before.listed.as_ref()?.labels.get("kifune.repo")?;
    let (owner, name) = label.split_once('.')?;
    Some(format!("{owner}/{name}"))
}

/// The creation time from state, else from the boat listing.
fn created_of(before: &Before) -> Option<u64> {
    if let Some(e) = &before.entry {
        return Some(e.created_at);
    }
    before
        .listed
        .as_ref()?
        .created_at
        .as_deref()
        .and_then(reaper::parse_rfc3339)
}
