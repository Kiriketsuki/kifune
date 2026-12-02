//! Joins the local log with the peer exports, and writes the export that
//! a peer reads from this machine.

use std::collections::{BTreeMap, BTreeSet};

use super::import;
use super::peers::PeerRead;
use super::settings::StatsConfig;
use crate::error::Result;
use crate::events::{self, Body, Event};
use crate::stats::email;
use crate::stats::peers::{Note, NoteCode, PeerStatus};
use crate::stats::scope::{self, Context};

/// Joins the local log and the peer events, and names each install. The
/// local log claims its install ids first. A peer line from an install id
/// that an earlier source claimed is dropped and noted, so a peer that
/// points back at this machine counts nothing twice. Each status then
/// counts the events that the report used.
pub fn merge(
    local: &[Event],
    reads: Vec<PeerRead>,
    cfg: &StatsConfig,
    local_host: &str,
    fold_private: bool,
) -> (Vec<Event>, Context, Vec<PeerStatus>) {
    let mut machines: BTreeMap<String, String> = BTreeMap::new();
    for e in local {
        machines
            .entry(e.install_id.clone())
            .or_insert_with(|| local_host.to_string());
    }
    let mut all = local.to_vec();
    let mut peer_owners: Vec<String> = Vec::new();
    let mut statuses = Vec::new();
    for r in reads {
        let claimed: BTreeSet<String> = machines.keys().cloned().collect();
        let (fresh, dropped): (Vec<Event>, Vec<Event>) = r
            .export
            .events
            .into_iter()
            .partition(|e| !claimed.contains(&e.install_id));
        for e in &fresh {
            machines
                .entry(e.install_id.clone())
                .or_insert_with(|| r.status.name.clone());
        }
        let mut notes = r.status.notes;
        if !dropped.is_empty() {
            let code = NoteCode::SharedInstallId;
            let n = dropped.len();
            let lines = if n == 1 { "line" } else { "lines" };
            notes.push(Note::new(
                code,
                format!(
                    "{}. kifune dropped {n} {lines}",
                    code.phrase(&r.status.name)
                ),
            ));
        }
        statuses.push(PeerStatus {
            events: fresh.len() as u64,
            notes,
            ..r.status
        });
        peer_owners.extend(r.export.private_owners);
        all.extend(fresh);
    }
    let configured: Vec<String> = cfg
        .explicit_owners
        .iter()
        .cloned()
        .chain(peer_owners)
        .collect();
    let ctx = Context {
        private_owners: scope::private_owners(&all, &configured),
        public_owners: cfg.public_owners.clone(),
        machines,
        fold_private,
    };
    (all, ctx, statuses)
}

/// The owners that this machine tells a peer to keep private: each explicit
/// owner, and with a config that did not load, each owner in the log that
/// is not public.
pub fn private_owners(log: &[Event], cfg: &StatsConfig) -> Vec<String> {
    let mut owners: BTreeSet<String> = cfg
        .explicit_owners
        .iter()
        .map(|o| o.to_ascii_lowercase())
        .collect();
    if let Some(public) = &cfg.public_owners {
        let ctx = Context {
            public_owners: Some(public.clone()),
            ..Context::default()
        };
        owners.extend(
            log.iter()
                .filter_map(repo_of)
                .filter(|r| ctx.is_private(r))
                .filter_map(|r| r.split('/').next())
                .map(str::to_ascii_lowercase),
        );
    }
    owners.into_iter().filter(|o| !o.is_empty()).collect()
}

fn repo_of(e: &Event) -> Option<&str> {
    match &e.body {
        Body::Up(u) => Some(&u.repo),
        Body::Delegate(d) => Some(&d.repo),
        Body::Down(d) => d.repo.as_deref(),
        Body::Explicit(x) => Some(&x.repo),
    }
}

/// Returns the export: one owners line, then this machine's events as
/// JSON lines. Each `explicit` line keeps its repo and account but loses
/// the reason, so a peer never sees the text of a request. Each `up` line
/// masks the email-shaped text in its boat error code and message. The
/// export reads no peer and no cache.
pub fn export(log: &[Event], cfg: &StatsConfig) -> Result<String> {
    let head = import::owners_line(&private_owners(log, cfg))?;
    let body: Result<String> = log
        .iter()
        .map(|e| {
            let line = match &e.body {
                Body::Explicit(x) => Event {
                    body: Body::Explicit(events::Explicit {
                        reason: String::new(),
                        ..x.clone()
                    }),
                    ..e.clone()
                },
                Body::Up(u) => Event {
                    body: Body::Up(events::Up {
                        error_code: u.error_code.as_deref().map(email::mask),
                        error_message: u.error_message.as_deref().map(email::mask),
                        ..u.clone()
                    }),
                    ..e.clone()
                },
                _ => e.clone(),
            };
            Ok(serde_json::to_string(&line)? + "\n")
        })
        .collect();
    Ok(head + &body?)
}
