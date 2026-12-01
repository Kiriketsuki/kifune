//! Reads the events of each peer over SSH and keeps a cache of them.
//!
//! `kifune stats` runs `kifune stats --export` on each peer in `peers`,
//! with `BatchMode=yes`, a connect timeout, an overall limit and a size
//! cap. A good read replaces the cache file of that peer. A failed read
//! uses the cache and marks the peer stale with its age. A peer with an
//! older kifune has no `--export`, and the report gives one note for it.
//! No peer read ever fails the command.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use super::import::{self, Export};
use crate::guard::clean_reason;
use crate::stats::peers::{Note, NoteCode, PeerState, PeerStatus};
use crate::stats::scope::short_host;
use crate::t3::{hide_window, run_captured_tree_capped};

/// The overall limit of one peer read.
pub const PEER_TIMEOUT: Duration = Duration::from_secs(10);

/// The most stdout that one peer read keeps: 64 MiB. Two full log files
/// hold about 20 MB, so a real export stays far below it.
pub const PEER_MAX_BYTES: usize = 64 * 1024 * 1024;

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
    /// The peer printed its export.
    Lines(String),
    /// The read failed.
    Failed(Note),
}

/// Reads the export of one peer. Tests use a fake.
pub trait PeerSource: Sync {
    fn fetch(&self, peer: &str) -> Fetch;
}

/// Runs the system `ssh` client.
#[derive(Debug, Clone)]
pub struct Ssh {
    pub exe: PathBuf,
    pub timeout: Duration,
    pub max_bytes: usize,
}

impl Default for Ssh {
    fn default() -> Self {
        Ssh {
            exe: PathBuf::from("ssh"),
            timeout: PEER_TIMEOUT,
            max_bytes: PEER_MAX_BYTES,
        }
    }
}

impl PeerSource for Ssh {
    fn fetch(&self, peer: &str) -> Fetch {
        let name = short_host(peer);
        // The config check refuses such a name. This check keeps SSH from
        // reading a name as an option all the same.
        if peer.starts_with('-') {
            return Fetch::Failed(Note::new(NoteCode::SshFailed, "not a host name"));
        }
        let mut cmd = Command::new(&self.exe);
        cmd.args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECS}"))
            .args([peer, "kifune", "stats", "--export"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);
        match run_captured_tree_capped(cmd, self.timeout, self.max_bytes) {
            Ok(Some((_, true))) => Fetch::Failed(Note::new(
                NoteCode::TooLarge,
                format!("{name} printed more than {} MiB", self.max_bytes >> 20),
            )),
            Ok(Some((out, false))) => classify(&name, out.status.code(), out.stdout, &out.stderr),
            Ok(None) => Fetch::Failed(Note::new(
                NoteCode::Timeout,
                format!("{name} did not answer in {} s", self.timeout.as_secs()),
            )),
            Err(e) => Fetch::Failed(Note::new(
                NoteCode::SshFailed,
                format!("cannot run ssh: {}", e.kind()),
            )),
        }
    }
}

/// Sorts one SSH result into an export or a note. kifune before v0.3.0
/// exits 2 with a usage error for the unknown `--export` flag.
pub fn classify(peer: &str, code: Option<i32>, stdout: String, stderr: &str) -> Fetch {
    let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let short: String = clean_reason(first.trim().trim_start_matches("ssh: "))
        .chars()
        .take(NOTE_CHARS)
        .collect();
    let fail = |code, text: String| Fetch::Failed(Note::new(code, text));
    match code {
        Some(0) => Fetch::Lines(stdout),
        Some(USAGE) if stderr.contains("export") => fail(
            NoteCode::OldKifune,
            format!("{peer} has no stats --export. Run kifune self-update there"),
        ),
        Some(NOT_FOUND) => fail(
            NoteCode::NotOnPath,
            format!("kifune is not on the SSH PATH of {peer}. Link it into /usr/local/bin there"),
        ),
        Some(SSH_FAILED) => fail(
            NoteCode::SshFailed,
            format!("ssh to {peer} failed: {short}"),
        ),
        Some(c) => fail(NoteCode::SshFailed, format!("{peer} exited {c}: {short}")),
        None => fail(NoteCode::SshFailed, format!("{peer} stopped on a signal")),
    }
}

/// The export and the status of one peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerRead {
    pub status: PeerStatus,
    pub export: Export,
}

/// Keeps the first entry of each peer name, compared in lower case, so
/// `Kiwork` and `kiwork` share no thread and no cache file.
pub fn dedupe(peers: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    peers
        .iter()
        .map(|p| p.trim().to_string())
        .filter(|p| seen.insert(p.to_ascii_lowercase()))
        .collect()
}

/// The report name of each peer: the short host name. When other peers or
/// this machine share that short name, each peer of the group gets the
/// short name plus an index, in the order of the full names, such as
/// `kiwork-2`. This machine counts as index 1 of its group. The report and
/// `--json` never hold a full host name.
pub fn display_names(peers: &[String], local_host: &str) -> Vec<String> {
    let shorts: Vec<String> = peers.iter().map(|p| short_host(p)).collect();
    peers
        .iter()
        .zip(&shorts)
        .map(|(p, s)| {
            let mut group: Vec<String> = peers
                .iter()
                .zip(&shorts)
                .filter(|(_, x)| *x == s)
                .map(|(q, _)| q.trim().to_ascii_lowercase())
                .collect();
            let local = s == local_host;
            if group.len() == 1 && !local {
                return s.clone();
            }
            group.sort();
            let me = p.trim().to_ascii_lowercase();
            let rank = group.iter().position(|q| *q == me).unwrap_or(0);
            format!("{s}-{}", rank + 1 + usize::from(local))
        })
        .collect()
}

/// Reads every peer at once on its own thread, so dead peers do not add up
/// their timeouts. `offline` skips SSH and uses the caches.
pub fn gather(
    peers: &[String],
    src: &dyn PeerSource,
    cache_dir: &Path,
    now: SystemTime,
    offline: bool,
    local_host: &str,
) -> Vec<PeerRead> {
    let peers = dedupe(peers);
    let names = display_names(&peers, local_host);
    std::thread::scope(|s| {
        let handles: Vec<_> = peers
            .iter()
            .zip(&names)
            .map(|(p, n)| s.spawn(move || read_one(p, n, src, cache_dir, now, offline)))
            .collect();
        handles
            .into_iter()
            .zip(&names)
            .map(|(h, n)| {
                h.join().unwrap_or_else(|_| {
                    missing(n, vec![Note::new(NoteCode::SshFailed, "the read panicked")])
                })
            })
            .collect()
    })
}

fn status(name: &str, state: PeerState, age_secs: Option<u64>, notes: Vec<Note>) -> PeerStatus {
    PeerStatus {
        name: name.to_string(),
        state,
        age_secs,
        events: 0,
        notes,
    }
}

fn missing(name: &str, notes: Vec<Note>) -> PeerRead {
    PeerRead {
        status: status(name, PeerState::Missing, None, notes),
        export: Export::default(),
    }
}

/// The cache file of `peer`. It is keyed on the full peer name, so two
/// peers with one short name never share a file.
pub fn cache_file(cache_dir: &Path, peer: &str) -> PathBuf {
    cache_dir.join(format!("{}.jsonl", peer.trim().to_ascii_lowercase()))
}

fn unix(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read_one(
    peer: &str,
    name: &str,
    src: &dyn PeerSource,
    cache_dir: &Path,
    now: SystemTime,
    offline: bool,
) -> PeerRead {
    let fetched = if offline {
        Fetch::Failed(Note::new(NoteCode::Offline, "--offline skipped SSH"))
    } else {
        src.fetch(peer)
    };
    let file = cache_file(cache_dir, peer);
    let note = match fetched {
        Fetch::Lines(text) => {
            let notes = write_cache(&file, &text)
                .err()
                .map(|e| {
                    Note::new(
                        NoteCode::CacheWrite,
                        format!("cannot write the cache: {}", e.kind()),
                    )
                })
                .into_iter()
                .collect();
            return PeerRead {
                status: status(name, PeerState::Live, None, notes),
                export: import::read(&text, unix(now)),
            };
        }
        Fetch::Failed(note) => note,
    };
    let Ok(text) = fs::read_to_string(&file) else {
        return missing(name, vec![note]);
    };
    let age = fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| now.duration_since(t).ok())
        .map(|d| d.as_secs());
    PeerRead {
        status: status(name, PeerState::Stale, age, vec![note]),
        export: import::read(&text, unix(now)),
    }
}

/// Writes the cache through a temp file and a rename, so a crash never
/// leaves half a cache. The temp name holds the process id, so two stats
/// runs at once never write one temp file.
fn write_cache(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension(format!("jsonl.{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, file).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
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
