//! `kifune reap`: run one reaper pass: unlink, then delete, each sandbox the reaper picks.
//!
//! `reap_once` is the reconcile step. The CLI calls it once, and the MCP
//! background thread calls it on every tick. It gathers the inputs, runs
//! the pure `reaper::decide`, and tears down through `bootstrap::down`, which
//! unlinks, deletes and forgets in that order.
//!
//! A tracked sandbox is always this install's, because `state.json` is
//! local. The untracked sweep deletes only a sandbox whose install label
//! holds this install's id. It never touches a sandbox of another install
//! on the same boat account, or a sandbox with no install label from an
//! older kifune. See `crate::install`.

use std::collections::BTreeMap;

use crate::boat::{BoatApi, HttpBoat, Sandbox};
use crate::bootstrap::{self, DownReason, Why};
use crate::config::{self, Config};
use crate::error::Result;
use crate::events::clean_text;
use crate::install;
use crate::reaper::{self, Action, Probe};
use crate::state::{self, Entry, Store};
use crate::t3::{ProcessT3, T3Cli};

/// The label that marks a kifune sandbox on boat.
pub const KIFUNE_LABEL: &str = "kifune=1";

/// An untracked sandbox younger than this can belong to an `up` that has
/// not saved its state entry yet. The reaper leaves it alone until then.
pub const ORPHAN_GRACE_SECS: u64 = 600;

/// The prefix of a result line for a teardown that failed.
pub const FAILED_PREFIX: &str = "failed";

/// The dependencies of one reaper pass.
pub struct ReapDeps<'a> {
    pub boat: &'a dyn BoatApi,
    pub t3: &'a dyn T3Cli,
    pub store: &'a Store,
    pub cfg: &'a Config,
    pub now: u64,
}

/// Returns the process exit code on success: 1 when any teardown failed.
pub fn run() -> Result<i32> {
    let cfg = config::load()?;
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    let t3 = ProcessT3::discover()?;
    let store = Store::open(&config::data_dir()?);
    let deps = ReapDeps {
        boat: &boat,
        t3: &t3,
        store: &store,
        cfg: &cfg,
        now: reaper::now_secs(),
    };
    let done = reap_once(&deps)?;
    let failed = done.iter().filter(|l| l.starts_with(FAILED_PREFIX)).count();
    crate::stdout_line!("reap: {} actions, {failed} failed", done.len());
    Ok(i32::from(failed > 0))
}

/// Runs one pass and returns one line per action taken. It fails only when
/// it cannot read the boat list or the state file, because a pass without
/// the boat list would read every tracked sandbox as gone.
pub fn reap_once(d: &ReapDeps) -> Result<Vec<String>> {
    // State loads first. A sandbox that an `up` tracks after this snapshot
    // then reads as a young orphan, which the grace period keeps. The other
    // order reads it as gone and deletes a live sandbox.
    let entries = d.store.load()?.sandboxes;
    let sandboxes = d.boat.list_labelled(KIFUNE_LABEL)?;
    let boat_ids: Vec<String> = sandboxes.iter().map(|s| s.id.clone()).collect();
    let probes = probe_all(d.boat, &entries, &boat_ids);
    let actions = reaper::decide(
        d.now,
        &entries,
        &boat_ids,
        &probes,
        d.cfg.idle_minutes,
        d.cfg.ttl_minutes,
    );
    let mut done = mark_activity(d, &actions, &probes)?;
    for (id, action) in &actions {
        let reason = match action {
            Action::Reap { reason } if is_idle(reason) && in_use_now(d, &entries, id)? => {
                log(&format!(
                    "{id}: keep, activity after the pass began ({reason})"
                ));
                continue;
            }
            Action::Reap { reason } => reason.clone(),
            Action::ReapOrphan if !is_mine(&sandboxes, id, &d.cfg.install_id) => continue,
            Action::ReapOrphan if is_young(&sandboxes, id, d.now) => continue,
            Action::ReapOrphan => "orphan".to_string(),
            Action::Keep | Action::MarkBusy | Action::MarkActive { .. } => continue,
        };
        done.push(tear_down(d, id, &reason));
    }
    Ok(done)
}

/// Probes each tracked sandbox that boat still lists. A failed probe leaves
/// the id out of the map, and `decide` keeps that sandbox.
fn probe_all(
    boat: &dyn BoatApi,
    entries: &[Entry],
    boat_ids: &[String],
) -> BTreeMap<String, Probe> {
    let live = entries.iter().filter(|e| boat_ids.contains(&e.sandbox_id));
    live.filter_map(|e| {
        let path = reaper::project_path(&e.repo)?;
        match reaper::probe_threads(boat, &e.sandbox_id, &path) {
            Ok(probe) => Some((e.sandbox_id.clone(), probe)),
            Err(err) => {
                log(&format!("{}: keep, probe failed: {err}", e.sandbox_id));
                None
            }
        }
    })
    .collect()
}

/// Saves `last_busy_at` for every busy or newly active sandbox in one
/// short locked update. A busy sandbox was busy at `now`. An active one
/// was last active at the time the probe read from its threads. The
/// earliest thread time of the probe also moves `first_busy_at` back, so
/// the stats log can time the whole job.
fn mark_activity(
    d: &ReapDeps,
    actions: &[(String, Action)],
    probes: &BTreeMap<String, Probe>,
) -> Result<Vec<String>> {
    let marks: Vec<(&String, u64, &str)> = actions
        .iter()
        .filter_map(|(id, a)| match a {
            Action::MarkBusy => Some((id, d.now, "busy")),
            Action::MarkActive { at } => Some((id, *at, "active")),
            _ => None,
        })
        .collect();
    if marks.is_empty() {
        return Ok(Vec::new());
    }
    d.store.update(|s| {
        marks.iter().fold(s, |acc, (id, at, _)| {
            let marked = state::mark_busy(&acc, id, *at);
            match probes.get(*id).and_then(|p| p.earliest_activity) {
                Some(first) => state::mark_busy(&marked, id, first.min(*at)),
                None => marked,
            }
        })
    })?;
    Ok(marks
        .iter()
        .map(|(id, _, word)| format!("{word} {id}"))
        .collect())
}

/// True for the two reap reasons that depend on use.
fn is_idle(reason: &str) -> bool {
    matches!(reason, "idle" | "never-used")
}

/// Reads state again just before an idle teardown. A `boat_exec` call can
/// mark the sandbox after the first load. This check makes that race
/// small. It does not close it: an exec that starts between this read and
/// the delete still loses its sandbox.
fn in_use_now(d: &ReapDeps, before: &[Entry], id: &str) -> Result<bool> {
    let fresh = d.store.load()?.sandboxes;
    let running = fresh
        .iter()
        .find(|e| e.sandbox_id == id)
        .is_some_and(|e| reaper::is_exec_running(d.now, e));
    Ok(running || moved_since(before, &fresh, id))
}

/// True when `last_busy_at` of `id` moved between the two loads. A
/// `gone` or `ttl` reap stays: both act on the sandbox whatever its use.
fn moved_since(before: &[Entry], after: &[Entry], id: &str) -> bool {
    let busy = |list: &[Entry]| {
        list.iter()
            .find(|e| e.sandbox_id == id)
            .and_then(|e| e.last_busy_at)
    };
    busy(after) > busy(before)
}

/// True when the listed sandbox `id` carries this install's label.
fn is_mine(sandboxes: &[Sandbox], id: &str, install_id: &str) -> bool {
    sandboxes
        .iter()
        .find(|s| s.id == id)
        .is_some_and(|s| install::is_mine(s, install_id))
}

/// True when boat created the untracked sandbox less than the grace period
/// ago, or when its creation time is unknown.
fn is_young(sandboxes: &[Sandbox], id: &str, now: u64) -> bool {
    let created = sandboxes
        .iter()
        .find(|s| s.id == id)
        .and_then(|s| s.created_at.as_deref())
        .and_then(reaper::parse_rfc3339);
    match created {
        Some(at) if now.saturating_sub(at) >= ORPHAN_GRACE_SECS => false,
        _ => {
            log(&format!(
                "{id}: keep untracked sandbox inside the grace period"
            ));
            true
        }
    }
}

fn tear_down(d: &ReapDeps, id: &str, reason: &str) -> String {
    let why = Why {
        reason: DownReason::from_reaper(reason).unwrap_or(DownReason::Idle),
        install_id: &d.cfg.install_id,
        outcome: None,
    };
    let line = match bootstrap::down(d.boat, d.t3, d.store, id, &why) {
        Ok(()) => format!("reaped {id} ({reason})"),
        Err(e) => format!("{FAILED_PREFIX} {id} ({reason}): {e}"),
    };
    log(&line);
    clean_text(&line)
}

fn log(line: &str) {
    crate::stderr_line!("kifune reap: {}", clean_text(line));
}
