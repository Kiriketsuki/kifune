//! `kifune down`: unlink, then delete, one sandbox or all of them.
//!
//! `all` covers every state entry and every boat sandbox labelled
//! `kifune=1`, so a sandbox that state lost still goes.

use std::collections::BTreeSet;

use crate::boat::{BoatApi, HttpBoat};
use crate::bootstrap;
use crate::config;
use crate::error::{Error, Result, redact};
use crate::state::Store;
use crate::t3::{LinkedEnv, ProcessT3, T3Cli};

/// The boat label that marks a kifune sandbox.
const KIFUNE_LABEL: &str = "kifune=1";

/// Returns 0 when every teardown succeeds, else 1.
pub fn run(target: &str) -> Result<i32> {
    if target != "all" {
        bootstrap::check_sandbox_id(target)?;
    }
    let cfg = config::load()?;
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    let store = Store::open(&config::home_dir()?);
    // A missing t3 CLI must not stop the delete, because a running sandbox
    // costs money. The stand-in fails each unlink, so state keeps the entry.
    let t3: Box<dyn T3Cli> = match ProcessT3::discover() {
        Ok(t3) => Box::new(t3),
        Err(e) => {
            eprintln!("kifune: {}", redact(&e.to_string()));
            Box::new(MissingT3(e.to_string()))
        }
    };
    run_with(&boat, t3.as_ref(), &store, target)
}

/// Runs `down` for `target` through any services.
pub fn run_with(boat: &dyn BoatApi, t3: &dyn T3Cli, store: &Store, target: &str) -> Result<i32> {
    if target != "all" {
        bootstrap::down(boat, t3, store, target)?;
        println!("{target}");
        return Ok(0);
    }
    let (ids, mut failed) = all_ids(boat, store);
    for id in ids {
        match bootstrap::down(boat, t3, store, &id) {
            Ok(()) => println!("{id}"),
            Err(e) => {
                eprintln!("kifune: down {id} failed: {}", redact(&e.to_string()));
                failed = true;
            }
        }
    }
    Ok(i32::from(failed))
}

/// Returns the union of the state ids and the labelled boat ids. The flag
/// is true when either source could not be read.
fn all_ids(boat: &dyn BoatApi, store: &Store) -> (BTreeSet<String>, bool) {
    let mut failed = false;
    let mut ids = BTreeSet::new();
    match store.load() {
        Ok(st) => ids.extend(st.sandboxes.into_iter().map(|e| e.sandbox_id)),
        Err(e) => {
            eprintln!("kifune: cannot read state: {}", redact(&e.to_string()));
            failed = true;
        }
    }
    match boat.list_labelled(KIFUNE_LABEL) {
        Ok(list) => ids.extend(list.into_iter().map(|s| s.id)),
        Err(e) => {
            eprintln!(
                "kifune: cannot list boat sandboxes: {}",
                redact(&e.to_string())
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
