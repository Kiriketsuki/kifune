//! `kifune down`: unlink, then delete, one sandbox or all of them.
//!
//! `all` covers every state entry and every boat sandbox with this
//! install's `kifune-install` label, so a sandbox that state lost still
//! goes. It never deletes a sandbox of another install on the same boat
//! account, or one with no install label. `kifune down <id>` deletes any
//! one sandbox that the user names.

use std::collections::BTreeSet;

use crate::boat::{BoatApi, HttpBoat};
use crate::bootstrap::{self, DownReason, Why};
use crate::commands::reap::KIFUNE_LABEL;
use crate::config;
use crate::error::{Error, Result};
use crate::events::Outcome;
use crate::events::clean_text;
use crate::install;
use crate::state::Store;
use crate::t3::{LinkedEnv, ProcessT3, T3Cli};

/// Returns 0 when every teardown succeeds, else 1. `outcome` is how the
/// work ended, from `--outcome`, for the stats log.
pub fn run(target: &str, outcome: Option<Outcome>) -> Result<i32> {
    if target != "all" {
        bootstrap::check_sandbox_id(target)?;
    }
    let cfg = config::load()?;
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    let store = Store::open(&config::data_dir()?);
    // A missing t3 CLI must not stop the delete, because a running sandbox
    // costs money. The stand-in fails each unlink, so state keeps the entry.
    let t3: Box<dyn T3Cli> = match ProcessT3::discover() {
        Ok(t3) => Box::new(t3),
        Err(e) => {
            crate::stderr_line!("kifune: {}", clean_text(&e.to_string()));
            Box::new(MissingT3(e.to_string()))
        }
    };
    run_with(&boat, t3.as_ref(), &store, &cfg.install_id, target, outcome)
}

/// Runs `down` for `target` through any services. `install_id` picks the
/// boat sandboxes that `all` covers. Each `down` line gets `outcome`.
pub fn run_with(
    boat: &dyn BoatApi,
    t3: &dyn T3Cli,
    store: &Store,
    install_id: &str,
    target: &str,
    outcome: Option<Outcome>,
) -> Result<i32> {
    let why = Why {
        reason: DownReason::User,
        install_id,
        outcome,
    };
    if target != "all" {
        bootstrap::down(boat, t3, store, target, &why)?;
        crate::stdout_line!("{target}");
        return Ok(0);
    }
    let (ids, mut failed) = all_ids(boat, store, install_id);
    for id in ids {
        match bootstrap::down(boat, t3, store, &id, &why) {
            Ok(()) => crate::stdout_line!("{id}"),
            Err(e) => {
                crate::stderr_line!("kifune: down {id} failed: {}", clean_text(&e.to_string()));
                failed = true;
            }
        }
    }
    Ok(i32::from(failed))
}

/// Returns the union of the state ids and the boat ids with this install's
/// label. The flag is true when either source could not be read.
fn all_ids(boat: &dyn BoatApi, store: &Store, install_id: &str) -> (BTreeSet<String>, bool) {
    let mut failed = false;
    let mut ids = BTreeSet::new();
    match store.load() {
        Ok(st) => ids.extend(st.sandboxes.into_iter().map(|e| e.sandbox_id)),
        Err(e) => {
            crate::stderr_line!("kifune: cannot read state: {}", clean_text(&e.to_string()));
            failed = true;
        }
    }
    match boat.list_labelled(KIFUNE_LABEL) {
        Ok(list) => ids.extend(
            list.into_iter()
                .filter(|s| install::is_mine(s, install_id))
                .map(|s| s.id),
        ),
        Err(e) => {
            crate::stderr_line!(
                "kifune: cannot list boat sandboxes: {}",
                clean_text(&e.to_string())
            );
            failed = true;
        }
    }
    (ids, failed)
}

/// Stands in for a t3 CLI that discovery could not find.
struct MissingT3(String);

impl MissingT3 {
    fn err(&self) -> Error {
        Error::T3(self.0.clone())
    }
}

impl T3Cli for MissingT3 {
    fn version(&self) -> Result<String> {
        Err(self.err())
    }
    fn linked_environments_enabled(&self) -> Result<bool> {
        Err(self.err())
    }
    fn link(&self, _url: &str, _code: &str, _access: &str) -> Result<LinkedEnv> {
        Err(self.err())
    }
    fn list(&self) -> Result<Vec<LinkedEnv>> {
        Err(self.err())
    }
    fn unlink(&self, _environment_id: &str) -> Result<()> {
        Err(self.err())
    }
}
