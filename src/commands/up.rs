//! `kifune up`: create a sandbox, link it as a T3 environment, and print the
//! outcome as one JSON line.
//!
//! The guard runs first. A refused repo exits with code 2 before kifune
//! reads the key, looks for the t3 CLI or opens a network connection.

use crate::boat::HttpBoat;
use crate::bootstrap;
use crate::config;
use crate::error::Result;
use crate::github::GhCli;
use crate::guard;
use crate::state::Store;
use crate::t3::ProcessT3;

/// Returns the process exit code on success.
pub fn run(repo: &str, git_ref: Option<&str>) -> Result<i32> {
    let cfg = config::load()?;
    let parsed = guard::parse(repo)?;
    guard::check(&parsed, &cfg.allowed_owners)?;
    if let Some(r) = git_ref {
        bootstrap::check_git_ref(r)?;
    }
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    let t3 = ProcessT3::discover()?;
    let store = Store::open(&config::data_dir()?);
    let outcome = bootstrap::up(&boat, &t3, &GhCli, &cfg, &parsed, git_ref, &store)?;
    println!("{}", serde_json::to_string(&outcome)?);
    Ok(0)
}
