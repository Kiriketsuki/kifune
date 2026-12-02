//! One module per CLI subcommand. Each exposes `run`, which returns the exit
//! code.

pub mod approve;
pub mod config_show;
pub mod doctor;
pub mod down;
pub mod exec;
pub mod init;
pub mod list;
pub mod reap;
pub mod self_update;
pub mod stats;
pub mod uninstall;
pub mod up;
