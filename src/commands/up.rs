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
use crate::grant;
use crate::guard;
use crate::state::Store;
use crate::t3::ProcessT3;

/// Returns the process exit code on success. `explicit` is the reason
/// for an owner in `explicit_owners`, from `--explicit`. `job` is the work
/// to run, from `--job`, for the stats log. `sandbox_type` is the size
/// from `--type`. kifune checks it against `max_sandbox_type` before it
/// reads the key or opens a network connection.
pub fn run(
    repo: &str,
    git_ref: Option<&str>,
    explicit: Option<&str>,
    job: Option<&str>,
    sandbox_type: Option<&str>,
) -> Result<i32> {
    let cfg = config::load()?;
    let parsed = guard::parse(repo)?;
    let store = Store::open(&config::data_dir()?);
    grant::authorize(&parsed, &cfg, explicit, &store, grant::now()?)?;
    if let Some(r) = git_ref {
        bootstrap::check_git_ref(r)?;
    }
    let cfg = config::with_sandbox_type(&cfg, sandbox_type)?;
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    let t3 = ProcessT3::discover()?;
    let deps = bootstrap::Deps {
        boat: &boat,
        t3: &t3,
        gh: &GhCli::default(),
        store: &store,
    };
    let outcome = bootstrap::up(&deps, &cfg, &parsed, git_ref, explicit, job)?;
    // A closed stdout must not panic. `print_outcome` deletes the sandbox
    // when the write fails, because no caller holds its id.
    bootstrap::print_outcome(&deps, &cfg, &outcome, &mut std::io::stdout())?;
    Ok(0)
}
