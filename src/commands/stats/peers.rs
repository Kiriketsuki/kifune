//! Reads the events of each peer over SSH and keeps a cache of them.
//!
//! `kifune stats` runs `kifune stats --export` on each peer in `peers`,
//! with `BatchMode=yes`, a connect timeout, an overall limit and a size
//! cap. A good read replaces the cache file of that peer. A failed read
//! uses the cache and marks the peer stale with its age. A peer with an
//! older kifune has no `--export`, and the report gives one note for it.
//! No peer read ever fails the command.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use super::import::{self, Export};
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

/// The exit code of a shell that cannot find the command.
const NOT_FOUND: i32 = 127;

/// The exit code of a kifune usage error, such as an unknown flag.
const USAGE: i32 = 2;

/// The result of one peer read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetch {
    /// The peer printed its export.
    Lines(String),
    /// The read failed. The report turns the code into a fixed phrase.
    Failed(NoteCode),
}

/// Reads the export of one peer. Tests use a fake.
pub trait PeerSource: Sync {
    fn fetch(&self, peer: &str) -> Fetch;

    fn cache_path(&self, cache: &Path, peer: &str) -> PathBuf {
        cache_file(cache, peer)
    }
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
        // The config check refuses such a name. This check keeps SSH from
        // reading a name as an option all the same.
        if peer.starts_with('-') {
            return Fetch::Failed(NoteCode::SshFailed);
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
            Ok(Some((_, true))) => Fetch::Failed(NoteCode::TooLarge),
            Ok(Some((out, false))) => classify(out.status.code(), out.stdout, &out.stderr),
            Ok(None) => Fetch::Failed(NoteCode::Timeout),
            Err(_) => Fetch::Failed(NoteCode::SshFailed),
        }
    }
}

/// Sorts one SSH result into an export or a note code. kifune before
/// v0.3.0 exits 2 with a usage error for the unknown `--export` flag. The
/// stderr text never reaches a note, because it can name the full host.
/// Empty stdout is a failed read: a real export always starts with its
/// owners line, and a lost pipe must not wipe the cache.
pub fn classify(code: Option<i32>, stdout: String, stderr: &str) -> Fetch {
    match code {
        Some(0) if stdout.trim().is_empty() => Fetch::Failed(NoteCode::EmptyExport),
        Some(0) => Fetch::Lines(stdout),
        Some(USAGE) if stderr.contains("export") => Fetch::Failed(NoteCode::OldKifune),
        Some(NOT_FOUND) => Fetch::Failed(NoteCode::NotOnPath),
        _ => Fetch::Failed(NoteCode::SshFailed),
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
/// `kiwork-2`. This machine counts as index 1 of its group. When a made
/// name is already taken, the index goes up until the name is free. The
/// report and `--json` never hold a full host name.
pub fn display_names(peers: &[String], local_host: &str) -> Vec<String> {
    let full: Vec<String> = peers
        .iter()
        .map(|p| p.trim().to_ascii_lowercase())
        .collect();
    let shorts: Vec<String> = full.iter().map(|p| short_host(p)).collect();
    let clashes = |s: &String| shorts.iter().filter(|x| *x == s).count() > 1 || s == local_host;
    let mut taken: BTreeSet<String> = shorts.iter().filter(|s| !clashes(s)).cloned().collect();
    taken.insert(local_host.to_string());
    let mut order: Vec<usize> = (0..peers.len()).filter(|&i| clashes(&shorts[i])).collect();
    order.sort_by(|&a, &b| (&shorts[a], &full[a]).cmp(&(&shorts[b], &full[b])));
    let mut names: Vec<String> = shorts.clone();
    let mut next: BTreeMap<String, usize> = BTreeMap::new();
    for i in order {
        let s = &shorts[i];
        let start = usize::from(s == local_host) + 1;
        let idx = next.entry(s.clone()).or_insert(start);
        let name = loop {
            let candidate = format!("{s}-{idx}");
            *idx += 1;
            if taken.insert(candidate.clone()) {
                break candidate;
            }
        };
        names[i] = name;
    }
    names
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
                    missing(
                        n,
                        vec![Note::new(
                            NoteCode::SshFailed,
                            NoteCode::SshFailed.phrase(n),
                        )],
                    )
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
        Fetch::Failed(NoteCode::Offline)
    } else {
        src.fetch(peer)
    };
    let file = src.cache_path(cache_dir, peer);
    let note = match fetched {
        Fetch::Lines(text) => {
            let notes = write_cache(&file, &text)
                .err()
                .map(|_| Note::new(NoteCode::CacheWrite, NoteCode::CacheWrite.phrase(name)))
                .into_iter()
                .collect();
            return PeerRead {
                status: status(name, PeerState::Live, None, notes),
                export: import::read(&text, unix(now)),
            };
        }
        Fetch::Failed(code) => Note::new(code, code.phrase(name)),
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
