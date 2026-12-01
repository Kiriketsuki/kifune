//! Reads the events of each peer over SSH and keeps a cache of them.
//!
//! `kifune stats` runs `kifune stats --export` on each peer in `peers`,
//! with `BatchMode=yes`, a connect timeout and an overall limit. A good
//! read replaces the cache file of that peer. A failed read uses the cache
//! and marks the peer stale with its age. A peer with an older kifune has
//! no `--export`, and the report gives one note line for it. No peer read
//! ever fails the command.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use crate::events::{self, Event};
use crate::stats::peers::{PeerState, PeerStatus};
use crate::stats::scope::short_host;
use crate::t3::{hide_window, run_captured_tree};

/// The overall limit of one peer read.
pub const PEER_TIMEOUT: Duration = Duration::from_secs(10);

/// The SSH connect timeout, in seconds.
const CONNECT_TIMEOUT_SECS: u32 = 5;

/// The dir in the data dir that holds one cache file per peer.
pub const CACHE_DIR: &str = "peers";

/// The longest note text from SSH that the report keeps.
const NOTE_CHARS: usize = 60;

/// The exit code of SSH when the connection fails.
const SSH_FAILED: i32 = 255;

/// The exit code of a shell that cannot find the command.
const NOT_FOUND: i32 = 127;

/// The exit code of a kifune usage error, such as an unknown flag.
const USAGE: i32 = 2;

/// The result of one peer read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetch {
    /// The peer printed its events as JSON lines.
    Lines(String),
    /// The read failed. The text is one short line for the report.
    Failed(String),
}

/// Reads the events of one peer. Tests use a fake.
pub trait PeerSource: Sync {
    fn fetch(&self, peer: &str) -> Fetch;
}

/// Runs the system `ssh` client.
#[derive(Debug, Clone)]
pub struct Ssh {
    pub exe: PathBuf,
    pub timeout: Duration,
}

impl Default for Ssh {
    fn default() -> Self {
        Ssh {
            exe: PathBuf::from("ssh"),
            timeout: PEER_TIMEOUT,
        }
    }
}

impl PeerSource for Ssh {
    fn fetch(&self, peer: &str) -> Fetch {
        // The config check refuses such a name. This check keeps SSH from
        // reading a name as an option all the same.
        if peer.starts_with('-') {
            return Fetch::Failed(format!("{peer:?} is not a host name"));
        }
        let mut cmd = Command::new(&self.exe);
        cmd.args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"))
            .args([peer, "kifune", "stats", "--export"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        match run_captured_tree(cmd, self.timeout) {
            Ok(Some(out)) => classify(
                &short_host(peer),
                out.status.code(),
                out.stdout,
                &out.stderr,
            ),
            Ok(None) => Fetch::Failed(format!(
                "{} did not answer in {} s",
                short_host(peer),
                self.timeout.as_secs()
            )),
            Err(e) => Fetch::Failed(format!("cannot run ssh: {e}")),
        }
    }
}

/// Sorts one SSH result into events or a note. kifune before v0.3.0 exits
/// 2 with a usage error for the unknown `--export` flag.
pub fn classify(peer: &str, code: Option<i32>, stdout: String, stderr: &str) -> Fetch {
    let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let short: String = first
        .trim()
        .trim_start_matches("ssh: ")
        .chars()
        .take(NOTE_CHARS)
        .collect();
    match code {
        Some(0) => Fetch::Lines(stdout),
        Some(USAGE) if stderr.contains("export") => Fetch::Failed(format!(
            "{peer} has no stats --export. Run kifune self-update there"
        )),
        Some(NOT_FOUND) => Fetch::Failed(format!(
            "kifune is not on the SSH PATH of {peer}. Link it into /usr/local/bin there"
        )),
        Some(SSH_FAILED) => Fetch::Failed(format!("ssh to {peer} failed: {short}")),
        Some(c) => Fetch::Failed(format!("{peer} exited {c}: {short}")),
        None => Fetch::Failed(format!("{peer} stopped on a signal")),
    }
}

/// The events and the status of one peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerRead {
    pub status: PeerStatus,
    pub events: Vec<Event>,
}

/// Reads every peer at once on its own thread, so dead peers do not add up
/// their timeouts. `offline` skips SSH and uses the caches.
pub fn gather(
    peers: &[String],
    src: &dyn PeerSource,
    cache_dir: &Path,
    now: SystemTime,
    offline: bool,
) -> Vec<PeerRead> {
    std::thread::scope(|s| {
        let handles: Vec<_> = peers
            .iter()
            .map(|p| s.spawn(move || read_one(p, src, cache_dir, now, offline)))
            .collect();
        handles
            .into_iter()
            .zip(peers)
            .map(|(h, p)| {
                h.join()
                    .unwrap_or_else(|_| missing(p, "the peer read panicked".to_string()))
            })
            .collect()
    })
}

fn missing(peer: &str, note: String) -> PeerRead {
    PeerRead {
        status: PeerStatus {
            name: short_host(peer),
            state: PeerState::Missing,
            age_secs: None,
            events: 0,
            note: Some(note),
        },
        events: Vec::new(),
    }
}

/// The cache file of `peer`.
pub fn cache_file(cache_dir: &Path, peer: &str) -> PathBuf {
    cache_dir.join(format!("{}.jsonl", short_host(peer)))
}

fn read_one(
    peer: &str,
    src: &dyn PeerSource,
    cache_dir: &Path,
    now: SystemTime,
    offline: bool,
) -> PeerRead {
    let fetched = if offline {
        Fetch::Failed("--offline skipped SSH".to_string())
    } else {
        src.fetch(peer)
    };
    let file = cache_file(cache_dir, peer);
    let note = match fetched {
        Fetch::Lines(text) => {
            let events = events::parse(&text);
            let note = write_cache(&file, &text)
                .err()
                .map(|e| format!("cannot write the cache: {e}"));
            return PeerRead {
                status: PeerStatus {
                    name: short_host(peer),
                    state: PeerState::Live,
                    age_secs: None,
                    events: events.len() as u64,
                    note,
                },
                events,
            };
        }
        Fetch::Failed(note) => note,
    };
    let Ok(events) = events::read(&file) else {
        return missing(peer, note);
    };
    let age = fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| now.duration_since(t).ok())
        .map(|d| d.as_secs());
    if age.is_none() && events.is_empty() {
        return missing(peer, note);
    }
    PeerRead {
        status: PeerStatus {
            name: short_host(peer),
            state: PeerState::Stale,
            age_secs: age,
            events: events.len() as u64,
            note: Some(note),
        },
        events,
    }
}

/// Writes the cache through a temp file and a rename, so a crash never
/// leaves half a cache.
fn write_cache(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("jsonl.tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, file)
}

/// Returns the short host name of this machine, or `this machine` when the
/// OS gives none.
pub fn local_host() -> String {
    os_host()
        .map(|h| short_host(&h))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this machine".to_string())
}

#[cfg(unix)]
fn os_host() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for its whole length, and gethostname
    // writes at most that many bytes.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return None;
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8(buf[..end].to_vec()).ok()
}

#[cfg(not(unix))]
fn os_host() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}
