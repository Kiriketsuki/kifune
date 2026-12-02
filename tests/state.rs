//! Store tests through the public API: round trip, atomic replace, stale
//! lock, corrupt file, and two writers under the lock.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kifune::state::{Entry, State, Store, with_entry, without};

/// A unique temp directory that removes itself on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let name = format!("kifune-state-{}-{nanos}-{n}", std::process::id());
        TempDir(std::env::temp_dir().join(name))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn entry(id: &str) -> Entry {
    Entry {
        sandbox_id: id.into(),
        environment_id: Some(format!("env-{id}")),
        repo: "octo-user/sample-repo".into(),
        url: Some("https://x.boat.dev".into()),
        created_at: 1_700_000_000,
        last_busy_at: None,
        ever_busy: false,
        first_busy_at: None,
        ..Default::default()
    }
}

fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn missing_file_loads_as_empty_state() {
    let dir = TempDir::new();
    assert_eq!(Store::open(&dir.0).load().unwrap(), State::default());
}

#[test]
fn round_trip() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    let saved = store.update(|s| with_entry(&s, entry("sb-1"))).unwrap();
    assert_eq!(store.load().unwrap(), saved);
    assert_eq!(saved.sandboxes, vec![entry("sb-1")]);
    let text = fs::read_to_string(store.path()).unwrap();
    assert!(text.contains(r#""version": 1"#), "{text}");
    let removed = store.update(|s| without(&s, "sb-1")).unwrap();
    assert!(removed.sandboxes.is_empty());
}

#[test]
fn atomic_replace_leaves_no_temp_or_lock_files() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    for i in 0..5 {
        store
            .update(|s| with_entry(&s, entry(&format!("sb-{i}"))))
            .unwrap();
    }
    assert_eq!(file_names(&dir.0), vec!["state.json".to_string()]);
}

#[test]
fn stale_lock_is_broken() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    fs::create_dir_all(&dir.0).unwrap();
    let lock = fs::File::create(store.lock_path()).unwrap();
    let old = SystemTime::now() - Duration::from_secs(120);
    lock.set_modified(old).unwrap();
    drop(lock);
    store.update(|s| with_entry(&s, entry("sb-1"))).unwrap();
    assert_eq!(store.load().unwrap().sandboxes.len(), 1);
    assert!(!store.lock_path().exists());
}

#[test]
fn corrupt_file_is_an_error_that_names_it() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    fs::create_dir_all(&dir.0).unwrap();
    fs::write(store.path(), "{ not json").unwrap();
    let err = store.load().unwrap_err().to_string();
    assert!(err.contains("state.json"), "{err}");
    let update_err = store.update(|s| s).unwrap_err().to_string();
    assert!(update_err.contains("state.json"), "{update_err}");
    let text = fs::read_to_string(store.path()).unwrap();
    assert_eq!(text, "{ not json", "a corrupt file is never reset");
    assert!(!store.lock_path().exists(), "the lock is released on error");
}

#[test]
fn unknown_version_is_an_error() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    fs::create_dir_all(&dir.0).unwrap();
    fs::write(store.path(), r#"{"version": 2, "sandboxes": []}"#).unwrap();
    let err = store.load().unwrap_err().to_string();
    assert!(err.contains("version 2"), "{err}");
}

#[test]
fn panic_inside_update_releases_the_lock() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    let result = std::panic::catch_unwind(|| {
        let _ = store.update(|_| panic!("boom"));
    });
    assert!(result.is_err());
    assert!(!store.lock_path().exists());
    assert!(!store.path().exists(), "nothing was written");
}

#[test]
fn two_threads_with_50_updates_each_end_with_100_entries() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    std::thread::scope(|scope| {
        for t in 0..2 {
            let store = store.clone();
            scope.spawn(move || {
                for i in 0..50 {
                    let id = format!("t{t}-{i}");
                    store.update(|s| with_entry(&s, entry(&id))).unwrap();
                }
            });
        }
    });
    assert_eq!(store.load().unwrap().sandboxes.len(), 100);
    assert_eq!(file_names(&dir.0), vec!["state.json".to_string()]);
}

/// `list` reads without the lock while the reaper renames over the file.
/// The rename replaces the file in one step, so a reader never fails.
#[test]
fn unlocked_load_never_fails_during_updates() {
    let dir = TempDir::new();
    let store = Store::open(&dir.0);
    store.update(|s| s).unwrap();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let reader = store.clone();
        let done = &done;
        scope.spawn(move || {
            while !done.load(Ordering::SeqCst) {
                reader.load().unwrap();
            }
        });
        for i in 0..100 {
            let id = format!("x{i}");
            store.update(|s| with_entry(&s, entry(&id))).unwrap();
        }
        done.store(true, Ordering::SeqCst);
    });
}
