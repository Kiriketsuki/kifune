//! kifune: offload heavy work from T3 Code to boat.dev sandboxes.
//!
//! The binary in `main.rs` parses arguments and calls into this library.
//! Each module below has one owner task in `docs/specs/done/kifune-spec.md`.

pub mod boat;
pub mod boatcli;
pub mod bootstrap;
pub mod clients;
pub mod commands;
pub mod config;
pub mod console;
pub mod error;
pub mod events;
pub mod github;
pub mod grant;
pub mod guard;
pub mod install;
pub mod mcp;
pub mod owners;
pub mod paths;
pub mod reaper;
pub mod secrets;
pub mod shell;
pub mod state;
pub mod stats;
pub mod t3;

pub use error::{Error, Result};

/// Writes one line to stderr and ignores a failed write. `eprintln!`
/// panics when stderr is closed, for example after the reader of a pipe
/// exits. A panic in `up` skips the rollback and leaves the sandbox alive.
#[macro_export]
macro_rules! stderr_line {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

/// Writes one line to stdout and ignores a failed write, as
/// `stderr_line!` does for stderr.
#[macro_export]
macro_rules! stdout_line {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}
