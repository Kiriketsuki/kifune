//! `state.json` in the platform data dir: the sandboxes that kifune tracks.
//!
//! The CLI and the MCP reaper thread both write the file, so `update` holds a
//! lock file for the whole read-modify-write. Each write goes to a temp file
//! in the same directory and then replaces `state.json` with a rename, so a
//! reader never sees half a file.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// The state file name in the data dir.
pub const STATE_FILE: &str = "state.json";
const LOCK_FILE: &str = "state.lock";
const SCHEMA_VERSION: u32 = 1;

/// A lock older than this comes from a crashed process.
const STALE_AFTER: Duration = Duration::from_secs(60);
const RETRY_EVERY: Duration = Duration::from_millis(50);
const LOCK_TIMEOUT: Duration = Duration::from_secs(10);

/// One tracked sandbox. Times are unix seconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Entry {
    pub sandbox_id: String,
    pub environment_id: Option<String>,
    pub repo: String,
    pub url: Option<String>,
    pub created_at: u64,
    /// The last activity of any kind: a T3 thread or a `boat_exec` call.
    /// The idle reaper reads it.
    pub last_busy_at: Option<u64>,
    pub ever_busy: bool,
    /// The earliest thread activity that the reaper saw. Older state files
    /// lack the field, so it defaults to `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_busy_at: Option<u64>,
    /// The last T3 thread activity that the reaper saw. A `boat_exec` call
    /// never moves it, so the delegate stats time only the thread work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_thread_at: Option<u64>,
    /// One hold per running `boat_exec` call. The reaper keeps the sandbox
    /// while any hold is live, so a long exec is never reaped mid-run. Each
    /// exec removes only its own hold, so parallel execs never clear each
    /// other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exec_holds: Vec<ExecHold>,
    /// When `up` finished and handed the sandbox to the agent. The
    /// never-used clock starts here, so a slow `up` does not use up the
    /// agent's window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready_at: Option<u64>,
}

/// A running `boat_exec` call: its own id and the latest time it can run.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ExecHold {
    pub id: String,
    pub until: u64,
}

impl ExecHold {
    /// Returns a hold that ends at `until`, with an id unique to this
    /// process and call.
    pub fn new(until: u64) -> ExecHold {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
        ExecHold {
            id: format!("{}-{nanos}-{n}", std::process::id()),
            until,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct State {
    pub version: u32,
    pub sandboxes: Vec<Entry>,
}

/// A new state starts at schema version 1. A derived default gives 0.
impl Default for State {
    fn default() -> Self {
        State {
            version: SCHEMA_VERSION,
            sandboxes: Vec::new(),
        }
    }
}

/// Returns a new state that holds `entry`. An entry with the same
/// `sandbox_id` is replaced, so a retried `up` never tracks one sandbox twice.
pub fn with_entry(state: &State, entry: Entry) -> State {
    let others: Vec<Entry> = without(state, &entry.sandbox_id).sandboxes;
    State {
        version: state.version,
        sandboxes: others.into_iter().chain(std::iter::once(entry)).collect(),
    }
}

/// Returns a new state without the entry for `sandbox_id`.
pub fn without(state: &State, sandbox_id: &str) -> State {
    State {
        version: state.version,
        sandboxes: state
            .sandboxes
            .iter()
            .filter(|e| e.sandbox_id != sandbox_id)
            .cloned()
            .collect(),
    }
}

/// Returns a new state where `f` changed the entry of `sandbox_id`. An
/// unknown id gives an unchanged copy.
fn update_entry(state: &State, sandbox_id: &str, f: impl Fn(&Entry) -> Entry) -> State {
    let map = |e: &Entry| {
        if e.sandbox_id == sandbox_id {
            f(e)
        } else {
            e.clone()
        }
    };
    State {
        version: state.version,
        sandboxes: state.sandboxes.iter().map(map).collect(),
    }
}

fn later(old: Option<u64>, at: u64) -> Option<u64> {
    Some(old.map_or(at, |o| o.max(at)))
}

/// Returns a new state where a T3 thread of `sandbox_id` was busy at `at`.
/// `last_busy_at` and `last_thread_at` take the later of the old value and
/// `at`, so an old thread time never moves a clock back. `first_busy_at`
/// takes the earlier one.
pub fn mark_busy(state: &State, sandbox_id: &str, at: u64) -> State {
    update_entry(state, sandbox_id, |e| Entry {
        last_busy_at: later(e.last_busy_at, at),
        last_thread_at: later(e.last_thread_at, at),
        first_busy_at: Some(e.first_busy_at.map_or(at, |old| old.min(at))),
        ever_busy: true,
        ..e.clone()
    })
}

/// Returns a new state where a `boat_exec` call started at `at` with
/// `hold`. `last_busy_at` moves, never back, and the hold joins the list.
/// Holds that ended before `at` go, so a crashed exec leaves no trace. The
/// thread fields stay, because the stats log reads them as a delegated job.
pub fn start_exec(state: &State, sandbox_id: &str, at: u64, hold: &ExecHold) -> State {
    update_entry(state, sandbox_id, |e| Entry {
        last_busy_at: later(e.last_busy_at, at),
        exec_holds: e
            .exec_holds
            .iter()
            .filter(|h| h.until > at)
            .cloned()
            .chain(std::iter::once(hold.clone()))
            .collect(),
        ..e.clone()
    })
}

/// Returns a new state where the `boat_exec` call with hold `hold_id`
/// ended at `at`. It removes only that hold.
pub fn end_exec(state: &State, sandbox_id: &str, at: u64, hold_id: &str) -> State {
    update_entry(state, sandbox_id, |e| Entry {
        last_busy_at: later(e.last_busy_at, at),
        exec_holds: e
            .exec_holds
            .iter()
            .filter(|h| h.id != hold_id)
            .cloned()
            .collect(),
        ..e.clone()
    })
}

/// Returns a new state where `up` handed `sandbox_id` to the agent at `at`.
/// A second call keeps the first time.
pub fn mark_ready(state: &State, sandbox_id: &str, at: u64) -> State {
    update_entry(state, sandbox_id, |e| Entry {
        ready_at: e.ready_at.or(Some(at)),
        ..e.clone()
    })
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// Points the store at `<dir>/state.json`. It does not touch the disk.
    pub fn open(dir: &Path) -> Store {
        Store {
            dir: dir.to_path_buf(),
        }
    }

    /// Returns the data dir that holds `state.json`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Returns the path of `state.json`.
    pub fn path(&self) -> PathBuf {
        self.dir.join(STATE_FILE)
    }

    /// Returns the path of the lock file.
    pub fn lock_path(&self) -> PathBuf {
        self.dir.join(LOCK_FILE)
    }

    /// Reads the state without the lock. A missing file gives an empty state.
    /// A corrupt file is an error, and the file stays as it is.
    pub fn load(&self) -> Result<State> {
        read_state(&self.path())
    }

    /// Runs `f` on the current state under the lock and saves what `f`
    /// returns. `f` builds a new `State` and does not mutate the old one.
    /// `f` must be fast: another process breaks a lock older than 60 s.
    pub fn update<F: FnOnce(State) -> State>(&self, f: F) -> Result<State> {
        self.update_with_timeout(LOCK_TIMEOUT, f)
    }

    fn update_with_timeout<F: FnOnce(State) -> State>(
        &self,
        timeout: Duration,
        f: F,
    ) -> Result<State> {
        // `open` does not touch the disk, so the first update makes the dir.
        fs::create_dir_all(&self.dir)?;
        let _lock = LockGuard::acquire(&self.lock_path(), timeout)?;
        let next = f(self.load()?);
        write_atomic(&self.path(), &next)?;
        Ok(next)
    }
}

/// Runs `f` while this process holds the lock file `lock`. The config
/// migration uses it, so two kifune processes never write two install ids.
pub fn with_lock<T>(lock: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    if let Some(parent) = lock.parent() {
        fs::create_dir_all(parent)?;
    }
    let _lock = LockGuard::acquire(lock, LOCK_TIMEOUT)?;
    f()
}

fn read_state(path: &Path) -> Result<State> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(State::default()),
        Err(e) => return Err(e.into()),
    };
    let state: State = serde_json::from_str(&text)
        .map_err(|e| invalid_data(format!("corrupt state file {}: {e}", path.display())))?;
    if state.version != SCHEMA_VERSION {
        let msg = format!(
            "state file {} has version {}, want {SCHEMA_VERSION}",
            path.display(),
            state.version
        );
        return Err(invalid_data(msg));
    }
    Ok(state)
}

fn invalid_data(msg: String) -> Error {
    Error::Io(io::Error::new(ErrorKind::InvalidData, msg))
}

/// Writes `state` to a temp file, syncs it, then renames it over `path`.
/// The temp file sits in the same directory, so the rename stays on one
/// file system and replaces the target in one step. `grant` uses it too.
pub(crate) fn write_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_json(path, value, false)
}

/// Like `write_atomic`, but the file gets mode 600 on Unix from the start,
/// so no other user can read it, not even for a moment.
pub(crate) fn write_atomic_private<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_json(path, value, true)
}

fn write_json<T: Serialize>(path: &Path, value: &T, private: bool) -> Result<()> {
    let text = serde_json::to_string_pretty(value)? + "\n";
    let tmp = temp_path(path);
    let written =
        write_synced(&tmp, text.as_bytes(), private).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        // The write already failed and that error goes back to the caller.
        // A failed cleanup leaves only a stray temp file, which is harmless.
        let _ = fs::remove_file(&tmp);
    }
    written.map_err(Error::from)
}

fn temp_path(path: &Path) -> PathBuf {
    let nanos = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let name = path.file_name().map_or_else(
        || STATE_FILE.to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!("{name}.tmp-{}-{nanos}", std::process::id()))
}

fn write_synced(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.flush()?;
    file.sync_all()
}

/// Holds `state.lock` and removes it on drop, so an early return or a panic
/// still releases the lock. The guard keeps only the path: the file handle
/// closes right after the create, because Windows cannot delete an open file.
struct LockGuard {
    path: PathBuf,
}

impl LockGuard {
    fn acquire(path: &Path, timeout: Duration) -> Result<LockGuard> {
        let start = Instant::now();
        loop {
            match try_create_lock(path) {
                Ok(()) => return Ok(LockGuard { path: path.into() }),
                Err(e) if is_contended(&e) => {}
                Err(e) => return Err(e.into()),
            }
            // Known v1 limit: two writers can see the same stale lock. If the
            // first one breaks it and takes a new lock, the second one can
            // then remove that new lock, and both write. A lock goes stale
            // only after a crash, so this race needs a crash plus two
            // waiting writers in the same 50 ms window.
            if is_stale(path) && fs::remove_file(path).is_ok() {
                continue;
            }
            if start.elapsed() >= timeout {
                return Err(lock_timeout(path, timeout));
            }
            std::thread::sleep(RETRY_EVERY);
        }
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        // Drop cannot return an error. If the remove fails, the lock goes
        // stale after 60 s and the next writer breaks it.
        let _ = fs::remove_file(&self.path);
    }
}

/// Creates the lock with create-new semantics and writes the pid and the
/// unix time into it, so a person can see who holds it.
fn try_create_lock(path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let now = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
    let written = writeln!(file, "{} {now}", std::process::id());
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

/// On Windows, `create_new` on a file that waits for deletion gives
/// `PermissionDenied`. That is contention, not a real permission fault.
fn is_contended(e: &io::Error) -> bool {
    e.kind() == ErrorKind::AlreadyExists
        || (cfg!(windows) && e.kind() == ErrorKind::PermissionDenied)
}

/// True when the lock mtime is more than 60 s old. A future mtime is not
/// stale, so clock skew never breaks a live lock.
fn is_stale(path: &Path) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|mtime| SystemTime::now().duration_since(mtime).ok())
        .is_some_and(|age| age > STALE_AFTER)
}

fn lock_timeout(path: &Path, timeout: Duration) -> Error {
    Error::Io(io::Error::new(
        ErrorKind::TimedOut,
        format!(
            "state lock {} is held by another kifune process. Waited {} ms. If no kifune runs, delete the file",
            path.display(),
            timeout.as_millis()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str) -> Entry {
        Entry {
            sandbox_id: id.into(),
            environment_id: None,
            repo: "octo-user/sample-repo".into(),
            url: None,
            created_at: 100,
            last_busy_at: None,
            ever_busy: false,
            first_busy_at: None,
            ..Default::default()
        }
    }

    #[test]
    fn default_state_is_version_one() {
        let s = State::default();
        assert_eq!(s.version, 1);
        assert!(s.sandboxes.is_empty());
    }

    #[test]
    fn with_entry_replaces_same_id() {
        let s = with_entry(&with_entry(&State::default(), entry("a")), entry("b"));
        let replaced = Entry {
            created_at: 7,
            ..entry("a")
        };
        let s2 = with_entry(&s, replaced.clone());
        assert_eq!(s2.sandboxes, vec![entry("b"), replaced]);
        assert_eq!(s.sandboxes.len(), 2, "the input state is unchanged");
    }

    #[test]
    fn without_and_mark_busy() {
        let s = with_entry(&with_entry(&State::default(), entry("a")), entry("b"));
        assert_eq!(without(&s, "a").sandboxes, vec![entry("b")]);
        let busy = mark_busy(&s, "b", 500);
        assert_eq!(busy.sandboxes[1].last_busy_at, Some(500));
        assert!(busy.sandboxes[1].ever_busy);
        assert_eq!(busy.sandboxes[0], entry("a"));
        assert_eq!(mark_busy(&s, "zzz", 1), s);
        let earlier = mark_busy(&busy, "b", 400);
        assert_eq!(
            earlier.sandboxes[1].last_busy_at,
            Some(500),
            "never moves back"
        );
        assert_eq!(earlier.sandboxes[1].first_busy_at, Some(400));
    }

    fn hold(id: &str, until: u64) -> ExecHold {
        ExecHold {
            id: id.into(),
            until,
        }
    }

    #[test]
    fn exec_marks_move_only_the_idle_clock_and_the_holds() {
        let s = with_entry(&State::default(), entry("a"));
        let ran = start_exec(&s, "a", 500, &hold("x", 1200));
        let e = &ran.sandboxes[0];
        assert_eq!(e.last_busy_at, Some(500));
        assert_eq!(e.exec_holds, vec![hold("x", 1200)]);
        assert!(!e.ever_busy, "an exec is not a T3 thread");
        assert_eq!((e.first_busy_at, e.last_thread_at), (None, None));
        let done = end_exec(&ran, "a", 700, "x");
        assert!(done.sandboxes[0].exec_holds.is_empty());
        assert_eq!(done.sandboxes[0].last_busy_at, Some(700));
        assert_eq!(end_exec(&done, "a", 100, "x"), done, "never moves back");
        assert_eq!(start_exec(&s, "zzz", 1, &hold("y", 2)), s);
    }

    /// The longer exec ends first. The shorter one keeps its hold.
    #[test]
    fn each_exec_removes_only_its_own_hold() {
        let s = with_entry(&State::default(), entry("a"));
        let both = start_exec(
            &start_exec(&s, "a", 0, &hold("long", 660)),
            "a",
            0,
            &hold("short", 365),
        );
        let long_done = end_exec(&both, "a", 10, "long");
        assert_eq!(long_done.sandboxes[0].exec_holds, vec![hold("short", 365)]);
        // Two execs with the same end time keep two holds.
        let twins = start_exec(
            &start_exec(&s, "a", 0, &hold("p", 660)),
            "a",
            0,
            &hold("q", 660),
        );
        let one_done = end_exec(&twins, "a", 10, "p");
        assert_eq!(one_done.sandboxes[0].exec_holds, vec![hold("q", 660)]);
    }

    #[test]
    fn a_new_exec_drops_holds_that_already_ended() {
        let s = with_entry(&State::default(), entry("a"));
        let stale = start_exec(&s, "a", 0, &hold("old", 100));
        let fresh = start_exec(&stale, "a", 200, &hold("new", 900));
        assert_eq!(fresh.sandboxes[0].exec_holds, vec![hold("new", 900)]);
    }

    #[test]
    fn hold_ids_differ() {
        assert_ne!(ExecHold::new(1).id, ExecHold::new(1).id);
    }

    #[test]
    fn thread_marks_move_the_thread_clock_and_ready_keeps_the_first_time() {
        let s = with_entry(&State::default(), entry("a"));
        let busy = mark_busy(&start_exec(&s, "a", 900, &hold("h", 1000)), "a", 300);
        let e = &busy.sandboxes[0];
        assert_eq!((e.last_busy_at, e.last_thread_at), (Some(900), Some(300)));
        let ready = mark_ready(&mark_ready(&s, "a", 50), "a", 80);
        assert_eq!(ready.sandboxes[0].ready_at, Some(50));
    }

    #[test]
    fn live_lock_blocks_then_times_out() {
        let dir = std::env::temp_dir().join(format!(
            "kifune-state-lock-{}-{}",
            std::process::id(),
            UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
        let store = Store::open(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(store.lock_path(), "1 1").unwrap();
        let start = Instant::now();
        let err = store
            .update_with_timeout(Duration::from_millis(200), |s| s)
            .unwrap_err();
        assert!(start.elapsed() >= Duration::from_millis(200));
        assert!(err.to_string().contains("state.lock"), "{err}");
        assert!(store.lock_path().exists(), "a live lock is never broken");
        assert!(!store.path().exists(), "no write without the lock");
        fs::remove_dir_all(&dir).unwrap();
    }
}
