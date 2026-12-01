//! The thread probe: does a sandbox have a busy T3 thread now, and when
//! did its threads last show activity?
//!
//! The probe runs `t3 thread list --json` on the sandbox through boat exec,
//! and `threads::parse_probe` reads the output. The probe returns an error
//! when it cannot tell, because a wrong "idle" answer kills a sandbox that
//! does real work.

use crate::boat::{BoatApi, ExecRequest};
use crate::error::{Error, Result, redact};
use crate::reaper::threads::{Probe, parse_probe};
use crate::shell::quote;

/// The exec timeout for one probe.
const PROBE_TIMEOUT_SECS: u32 = 30;

/// The directory on the sandbox that holds each clone.
const WORK_DIR: &str = "/home/user/work";

/// Returns `/home/user/work/<name>` for `owner/name`. It returns `None` for
/// a repo without a slash or with an empty name.
pub fn project_path(repo: &str) -> Option<String> {
    let (_, name) = repo.split_once('/')?;
    (!name.is_empty() && !name.contains('/')).then(|| format!("{WORK_DIR}/{name}"))
}

/// Returns the shell string that lists the threads of one project.
pub fn probe_command(project_path: &str) -> String {
    format!(
        "~/.local/bin/t3 thread list --json --project {}",
        quote(project_path)
    )
}

/// Runs the probe on `sandbox_id`. Any exec failure, non-zero exit, timeout
/// or unknown output gives an error, and the caller keeps the sandbox.
pub fn probe_threads(boat: &dyn BoatApi, sandbox_id: &str, project_path: &str) -> Result<Probe> {
    let req = ExecRequest {
        command: probe_command(project_path),
        timeout_seconds: PROBE_TIMEOUT_SECS,
        ..ExecRequest::default()
    };
    let out = boat.exec(sandbox_id, &req)?;
    if out.timed_out {
        return Err(probe_error(sandbox_id, "the thread list timed out"));
    }
    if out.exit_code != Some(0) {
        let why = format!(
            "the thread list exited with {:?}: {}",
            out.exit_code,
            out.stderr.trim()
        );
        return Err(probe_error(sandbox_id, &why));
    }
    parse_probe(&out.stdout).map_err(|e| probe_error(sandbox_id, &e.to_string()))
}

fn probe_error(sandbox_id: &str, why: &str) -> Error {
    Error::Step {
        step: "probe-busy".to_string(),
        detail: redact(&format!("{sandbox_id}: {why}")),
    }
}
