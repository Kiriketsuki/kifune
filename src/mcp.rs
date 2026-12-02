//! The stdio MCP server: newline-delimited JSON-RPC 2.0, no async runtime.
//!
//! Only MCP messages go to `output`, one JSON value per line. Logs go to
//! stderr. A background thread runs one reaper pass per interval and stops
//! when the input reaches EOF.

use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use crate::boat::BoatApi;
use crate::commands::reap::{ReapDeps, reap_once};
use crate::config::Config;
use crate::error::Result;
use crate::events::clean_text;
use crate::github::{GhCli, GitHubToken};
use crate::reaper;
use crate::state::Store;
use crate::t3::T3Cli;

pub mod protocol;
pub mod tools;

/// The reaper interval in production, from the spec.
pub const REAP_EVERY: Duration = Duration::from_secs(60);

/// The dependencies that every tool call needs.
pub struct Ctx {
    pub boat: Box<dyn BoatApi>,
    pub t3: Box<dyn T3Cli>,
    pub cfg: Config,
    pub store: Store,
}

/// Server settings that are not plain dependencies. `Ctx` keeps its four
/// fields, so `main.rs` builds it unchanged.
pub struct Options {
    /// The GitHub token source for `boat_up`.
    pub gh: Box<dyn GitHubToken>,
    /// The reaper interval. `None` turns the background reaper off.
    pub reap_every: Option<Duration>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            gh: Box::new(GhCli::default()),
            reap_every: Some(REAP_EVERY),
        }
    }
}

/// Serves with the live GitHub token source and the 60 s reaper.
pub fn serve<R: BufRead, W: Write>(input: R, output: W, ctx: &Ctx) -> Result<()> {
    serve_with(input, output, ctx, &Options::default())
}

/// Serves until the input reaches EOF, then stops the reaper thread and
/// waits for it. A reaper pass in progress finishes first.
pub fn serve_with<R: BufRead, W: Write>(
    input: R,
    output: W,
    ctx: &Ctx,
    opts: &Options,
) -> Result<()> {
    let (stop, stopped) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        if let Some(every) = opts.reap_every {
            scope.spawn(move || reaper_loop(ctx, every, &stopped));
        }
        let served = read_loop(input, output, ctx, opts);
        drop(stop);
        served
    })
}

fn read_loop<R: BufRead, W: Write>(
    mut input: R,
    mut output: W,
    ctx: &Ctx,
    opts: &Options,
) -> Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf)? == 0 {
            return Ok(());
        }
        let line = buf.trim_ascii();
        if line.is_empty() {
            continue;
        }
        if let Some(reply) = protocol::handle(line, ctx, opts) {
            write_message(&mut output, &reply)?;
        }
    }
}

/// Writes one message on one line. serde_json escapes every newline inside
/// a string, so the line holds exactly one JSON value.
fn write_message<W: Write>(output: &mut W, msg: &serde_json::Value) -> Result<()> {
    let text = serde_json::to_string(msg)?;
    output.write_all(text.as_bytes())?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

/// Waits one interval before the first pass, so a client that only lists
/// tools never causes a boat call. It stops when `stopped` disconnects.
fn reaper_loop(ctx: &Ctx, every: Duration, stopped: &Receiver<()>) {
    loop {
        match stopped.recv_timeout(every) {
            Err(RecvTimeoutError::Timeout) => reap_tick(ctx),
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Runs one pass. An error or a panic goes to stderr and never stops the
/// server. `panic = "abort"` in the release profile makes `catch_unwind` a
/// debug-only net, so the pass itself must not panic.
fn reap_tick(ctx: &Ctx) {
    let deps = ReapDeps {
        boat: ctx.boat.as_ref(),
        t3: ctx.t3.as_ref(),
        store: &ctx.store,
        cfg: &ctx.cfg,
        now: reaper::now_secs(),
    };
    match catch_unwind(AssertUnwindSafe(|| reap_once(&deps))) {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            crate::stderr_line!("kifune reaper: pass failed: {}", clean_text(&e.to_string()))
        }
        Err(_) => crate::stderr_line!("kifune reaper: pass panicked"),
    }
}
