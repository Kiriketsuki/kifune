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
pub mod error;
pub mod events;
pub mod github;
pub mod grant;
pub mod guard;
pub mod install;
pub mod mcp;
pub mod paths;
pub mod reaper;
pub mod secrets;
pub mod shell;
pub mod state;
pub mod stats;
pub mod t3;

pub use error::{Error, Result};
