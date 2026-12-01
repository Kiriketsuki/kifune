//! `kifune exec`: run a command on a sandbox, for debugging.
//!
//! The user gives a shell string, split across arguments by the local
//! shell. kifune joins the arguments with spaces and sends the string as is.

use std::io::Write;

use crate::boat::{BoatApi, ExecRequest, HttpBoat};
use crate::bootstrap;
use crate::config;
use crate::error::{Result, redact};

/// The longest exec that boat accepts.
const EXEC_TIMEOUT: u32 = 600;

/// Returns the remote exit code, or 1 when the command has none.
pub fn run(id: &str, cmd: &[String]) -> Result<i32> {
    bootstrap::check_sandbox_id(id)?;
    let cfg = config::load()?;
    let boat = HttpBoat::new(cfg.api_base.clone(), config::api_key()?);
    run_with(&boat, id, cmd)
}

/// Runs `cmd` through any `BoatApi`. Output passes through `redact`, so a
/// boat key or a pairing code in the remote output does not reach the terminal.
pub fn run_with(boat: &dyn BoatApi, id: &str, cmd: &[String]) -> Result<i32> {
    bootstrap::check_sandbox_id(id)?;
    let req = ExecRequest {
        command: cmd.join(" "),
        timeout_seconds: EXEC_TIMEOUT,
        ..ExecRequest::default()
    };
    let out = boat.exec(id, &req)?;
    print!("{}", redact(&out.stdout));
    std::io::stdout().flush()?;
    eprint!("{}", redact(&out.stderr));
    if out.timed_out {
        eprintln!("kifune: the command timed out after {EXEC_TIMEOUT} s");
    }
    Ok(out.exit_code.unwrap_or(1))
}
