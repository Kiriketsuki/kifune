//! The record of confirmed explicit owners (#62).
//!
//! An owner in `explicit_owners` needs a reason and a grant for each run.
//! An agent could skip both if it moved the owner out of that list for one
//! run, with `--config-set`, a `KIFUNE_*` variable or a file edit. So kifune
//! keeps `owners.json` in the data dir: the explicit owners that the user
//! confirmed. An owner in the record that is not in the merged
//! `explicit_owners` stays refused until the user runs
//! `kifune approve --owners` at a terminal.
//!
//! A path with no terminal can add an owner to the record, because that
//! only takes access away. Only the terminal confirm removes one.
//!
//! With no record, kifune seeds one from the config file layer only, never
//! from env or flags. So `--config-set` and `KIFUNE_*` cannot reset it.
//!
//! The limit: an agent that runs as the same OS user can edit the config
//! file and delete or write this record. See SECURITY.md.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::{Config, ExplicitOwner};
use crate::error::{Error, Result};
use crate::state::{self, Store};

/// The record file name in the data dir.
pub const OWNERS_FILE: &str = "owners.json";

const SCHEMA_VERSION: u32 = 1;

/// The confirmed explicit owners, in lower case and sorted, because GitHub
/// names ignore case.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub version: u32,
    pub explicit_owners: Vec<String>,
}

/// Returns the path of `owners.json` next to `state.json`.
pub fn path(store: &Store) -> PathBuf {
    store.dir().join(OWNERS_FILE)
}

/// Reads the record. A missing file gives `None`. A corrupt file, a read
/// error or an unknown version is an error, so a broken record never reads
/// as an empty one. Every entry comes back in lower case.
pub fn load(store: &Store) -> Result<Option<Record>> {
    let p = path(store);
    let text = match fs::read_to_string(&p) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let record: Record = serde_json::from_str(&text)
        .map_err(|e| Error::Config(format!("{} is not valid: {e}", p.display())))?;
    if record.version != SCHEMA_VERSION {
        return Err(Error::Config(format!(
            "{} has version {}, and this kifune reads only version {SCHEMA_VERSION}",
            p.display(),
            record.version
        )));
    }
    Ok(Some(Record {
        version: record.version,
        explicit_owners: record
            .explicit_owners
            .iter()
            .map(|o| o.to_ascii_lowercase())
            .collect(),
    }))
}

/// The refusal for a repo whose owner left `explicit_owners` without a
/// confirm. An agent reads it, so it says that the user must act.
pub fn owner_left_refusal(owner: &str) -> String {
    format!(
        "repo owner {:?} left explicit_owners without a confirm. Ask the user to run `kifune approve --owners` in their own terminal, then try again",
        owner.to_ascii_lowercase()
    )
}

fn names(entries: &[ExplicitOwner]) -> BTreeSet<String> {
    entries
        .iter()
        .map(|e| e.owner.to_ascii_lowercase())
        .collect()
}

/// Returns the record set, or the seed when there is no record: the file
/// layer owners. The bool is true when the record exists.
fn recorded_or_seed(store: &Store, cfg: &Config) -> Result<(BTreeSet<String>, bool)> {
    Ok(match load(store)? {
        Some(r) => (r.explicit_owners.into_iter().collect(), true),
        None => (
            cfg.file_explicit_owners
                .iter()
                .flatten()
                .map(|o| o.to_ascii_lowercase())
                .collect(),
            false,
        ),
    })
}

fn write(store: &Store, set: &BTreeSet<String>) -> Result<()> {
    let record = Record {
        version: SCHEMA_VERSION,
        explicit_owners: set.iter().cloned().collect(),
    };
    state::write_atomic_private(&path(store), &record)
}

/// Seeds a missing record and adds each owner of the merged
/// `explicit_owners` that the record lacks. It returns the record set.
/// `config::load` calls it on every command that loads the config, so the
/// record exists before a later file edit can change the seed.
pub fn sync(store: &Store, cfg: &Config) -> Result<BTreeSet<String>> {
    let current = names(&cfg.explicit_owners);
    state::with_lock(&store.lock_path(), || {
        let (mut set, exists) = recorded_or_seed(store, cfg)?;
        let before = set.len();
        set.extend(current.iter().cloned());
        if !exists || set.len() != before {
            write(store, &set)?;
        }
        Ok(set)
    })
}

/// Checks `owner` against the record, after `sync`. It refuses when the
/// record names `owner` and the merged `explicit_owners` does not. It
/// makes no network call.
pub fn check(store: &Store, cfg: &Config, owner: &str) -> Result<()> {
    let current = names(&cfg.explicit_owners);
    let recorded = sync(store, cfg)?;
    let owner = owner.to_ascii_lowercase();
    if recorded.contains(&owner) && !current.contains(&owner) {
        return Err(Error::Guard(owner_left_refusal(&owner)));
    }
    Ok(())
}

/// Returns the recorded owners that the merged `explicit_owners` lacks.
/// These are the owners that `kifune approve --owners` asks about.
pub fn removed(store: &Store, cfg: &Config) -> Result<Vec<String>> {
    let (set, _) = recorded_or_seed(store, cfg)?;
    let current = names(&cfg.explicit_owners);
    Ok(set.difference(&current).cloned().collect())
}

/// Removes the `confirmed` owners from the record and adds the merged
/// `explicit_owners`. Only the terminal confirm passes owners to remove.
/// It reads the record again inside the lock, so an owner that left the
/// list after the question stays in the record.
pub fn confirm(store: &Store, cfg: &Config, confirmed: &[String]) -> Result<()> {
    let current = names(&cfg.explicit_owners);
    state::with_lock(&store.lock_path(), || {
        let (mut set, _) = recorded_or_seed(store, cfg)?;
        for owner in confirmed {
            set.remove(&owner.to_ascii_lowercase());
        }
        set.extend(current.iter().cloned());
        write(store, &set)
    })
}
