//! Tests for `kifune::secrets`: the file store, the key lookup order, and a
//! live OS store round trip that runs only with `--ignored`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use kifune::secrets::{
    self, BOAT_API_KEY, ENV_BOAT_API_KEY, ENV_KIFUNE_BOAT_API_KEY, FileStore, SecretStore,
};
use kifune::{Error, Result};

const SECRET: &str = concat!("boat", "_test0000000000000000000000000000value");

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("kifune-secrets-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn store(&self) -> FileStore {
        FileStore::new(self.0.join("secrets"))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An in-memory store, to test the lookup order apart from any backend.
#[derive(Default)]
struct MemStore {
    values: Mutex<HashMap<String, String>>,
    fail: bool,
}

impl MemStore {
    fn with(key: &str, value: &str) -> MemStore {
        let store = MemStore::default();
        store.set(key, value).unwrap();
        store
    }
}

impl SecretStore for MemStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        if self.fail {
            return Err(Error::Config("store is locked".into()));
        }
        Ok(self.values.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.values.lock().unwrap().insert(key.into(), value.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.values.lock().unwrap().remove(key);
        Ok(())
    }
    fn kind(&self) -> &'static str {
        "mem"
    }
}

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |name| map.get(name).cloned()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn file_store_round_trip() {
    let tmp = TempDir::new();
    let store = tmp.store();
    assert_eq!(store.kind(), "file");
    assert_eq!(store.get(BOAT_API_KEY).unwrap(), None);
    store.set(BOAT_API_KEY, SECRET).unwrap();
    assert_eq!(store.get(BOAT_API_KEY).unwrap().as_deref(), Some(SECRET));
    store.set(BOAT_API_KEY, "boat_second").unwrap();
    assert_eq!(
        store.get(BOAT_API_KEY).unwrap().as_deref(),
        Some("boat_second")
    );
    store.delete(BOAT_API_KEY).unwrap();
    assert_eq!(store.get(BOAT_API_KEY).unwrap(), None);
}

#[test]
fn file_store_set_leaves_only_the_key_file() {
    let tmp = TempDir::new();
    let store = tmp.store();
    store.set(BOAT_API_KEY, SECRET).unwrap();
    store.set(BOAT_API_KEY, SECRET).unwrap();
    assert_eq!(files_in(store.dir()), vec![BOAT_API_KEY.to_string()]);
}

#[test]
fn file_store_delete_of_a_missing_key_is_ok() {
    let tmp = TempDir::new();
    let store = tmp.store();
    store.delete(BOAT_API_KEY).unwrap();
    store.set("other", "x").unwrap();
    store.delete(BOAT_API_KEY).unwrap();
}

#[test]
fn file_store_trims_and_treats_blank_as_absent() {
    let tmp = TempDir::new();
    let store = tmp.store();
    store.set(BOAT_API_KEY, "x").unwrap();
    let path = store.path(BOAT_API_KEY).unwrap();
    std::fs::write(&path, format!("  {SECRET}\r\n")).unwrap();
    assert_eq!(store.get(BOAT_API_KEY).unwrap().as_deref(), Some(SECRET));
    std::fs::write(&path, " \n").unwrap();
    assert_eq!(store.get(BOAT_API_KEY).unwrap(), None);
}

#[test]
fn file_store_rejects_a_blank_value() {
    let tmp = TempDir::new();
    let err = tmp.store().set(BOAT_API_KEY, "  \n").unwrap_err();
    assert!(err.to_string().contains("empty value"), "{err}");
}

#[test]
fn file_store_rejects_keys_that_are_not_plain_names() {
    let tmp = TempDir::new();
    let store = tmp.store();
    for key in [
        "", "../x", "a/b", "a\\b", "Upper", "-lead", ".hidden", "a b",
    ] {
        assert!(store.get(key).is_err(), "get {key:?}");
        assert!(store.set(key, "v").is_err(), "set {key:?}");
        assert!(store.delete(key).is_err(), "delete {key:?}");
    }
    assert!(store.get(&"a".repeat(65)).is_err());
    assert!(store.get(&"a".repeat(64)).is_ok());
}

#[test]
fn file_store_errors_never_hold_the_value() {
    let tmp = TempDir::new();
    // A file where the directory should be makes every write fail.
    let blocked = tmp.0.join("blocked");
    std::fs::write(&blocked, "").unwrap();
    let store = FileStore::new(&blocked);
    let err = store.set(BOAT_API_KEY, SECRET).unwrap_err();
    assert!(!err.to_string().contains(SECRET), "{err}");
    assert!(!format!("{err:?}").contains(SECRET), "{err:?}");
    assert!(!format!("{store:?}").contains(SECRET));
}

#[cfg(unix)]
#[test]
fn file_store_uses_mode_600_and_dir_mode_700() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new();
    let store = tmp.store();
    store.set(BOAT_API_KEY, SECRET).unwrap();
    let path = store.path(BOAT_API_KEY).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(store.dir()), 0o700);
}

#[cfg(unix)]
#[test]
fn file_store_overwrite_narrows_an_old_wide_file_to_600() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new();
    let store = tmp.store();
    std::fs::create_dir_all(store.dir()).unwrap();
    let path = store.path(BOAT_API_KEY).unwrap();
    std::fs::write(&path, "old").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    store.set(BOAT_API_KEY, SECRET).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    assert_eq!(store.get(BOAT_API_KEY).unwrap().as_deref(), Some(SECRET));
}

#[test]
fn kifune_env_wins_over_store_and_boat_env() {
    let store = MemStore::with(BOAT_API_KEY, "from-store");
    let env = env_of(&[
        (ENV_KIFUNE_BOAT_API_KEY, " from-kifune-env\n"),
        (ENV_BOAT_API_KEY, "from-boat-env"),
    ]);
    let key = secrets::boat_api_key_from(&env, &store).unwrap();
    assert_eq!(key.as_deref(), Some("from-kifune-env"));
}

#[test]
fn store_wins_over_boat_env() {
    let store = MemStore::with(BOAT_API_KEY, "from-store");
    let env = env_of(&[(ENV_BOAT_API_KEY, "from-boat-env")]);
    let key = secrets::boat_api_key_from(&env, &store).unwrap();
    assert_eq!(key.as_deref(), Some("from-store"));
}

#[test]
fn boat_env_is_the_last_fallback() {
    let store = MemStore::default();
    let env = env_of(&[(ENV_BOAT_API_KEY, "from-boat-env")]);
    let key = secrets::boat_api_key_from(&env, &store).unwrap();
    assert_eq!(key.as_deref(), Some("from-boat-env"));
}

#[test]
fn blank_values_fall_through() {
    let store = MemStore::with(BOAT_API_KEY, "   ");
    let env = env_of(&[
        (ENV_KIFUNE_BOAT_API_KEY, "  "),
        (ENV_BOAT_API_KEY, "from-boat-env"),
    ]);
    let key = secrets::boat_api_key_from(&env, &store).unwrap();
    assert_eq!(key.as_deref(), Some("from-boat-env"));
}

#[test]
fn no_key_anywhere_gives_none() {
    let key = secrets::boat_api_key_from(&env_of(&[]), &MemStore::default()).unwrap();
    assert_eq!(key, None);
}

#[test]
fn store_error_stops_the_search_but_not_the_override() {
    let store = MemStore {
        fail: true,
        ..MemStore::default()
    };
    let env = env_of(&[(ENV_BOAT_API_KEY, "from-boat-env")]);
    assert!(secrets::boat_api_key_from(&env, &store).is_err());
    let env = env_of(&[(ENV_KIFUNE_BOAT_API_KEY, "from-kifune-env")]);
    let key = secrets::boat_api_key_from(&env, &store).unwrap();
    assert_eq!(key.as_deref(), Some("from-kifune-env"));
}

#[test]
fn boat_api_key_reads_a_file_store() {
    let tmp = TempDir::new();
    let store = tmp.store();
    store.set(BOAT_API_KEY, SECRET).unwrap();
    let key = secrets::boat_api_key_from(&env_of(&[]), &store).unwrap();
    assert_eq!(key.as_deref(), Some(SECRET));
}

#[test]
fn fallback_warning_names_the_reason_and_path() {
    let dir = Path::new("/home/u/.config/kifune/secrets");
    let line = secrets::fallback_warning("no store", dir);
    assert_eq!(
        line,
        format!(
            "kifune: OS credential store unavailable (no store), using {} (mode 600)",
            dir.display()
        )
    );
    let masked = secrets::fallback_warning(&format!("bad {SECRET}"), dir);
    assert!(!masked.contains(SECRET), "{masked}");
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn open_default_uses_the_file_store_off_windows_and_macos() {
    let tmp = TempDir::new();
    let store = secrets::open_default(&tmp.0);
    assert_eq!(store.kind(), "file");
    assert!(secrets::OsStore::new().is_err());
}

#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn open_with_note_returns_the_fallback_line_off_windows_and_macos() {
    let tmp = TempDir::new();
    let (store, note) = secrets::open_with_note(&tmp.0);
    assert_eq!(store.kind(), "file");
    let note = note.expect("a fallback note");
    assert!(
        note.starts_with("kifune: OS credential store unavailable ("),
        "{note}"
    );
}

/// Writes to the real OS store. Run with `cargo test --test secrets -- --ignored`.
#[test]
#[ignore = "writes to the real OS credential store"]
fn live_os_store_round_trip() {
    let store = secrets::OsStore::new().expect("open the OS store");
    let key = format!("test-{}", std::process::id());
    assert_eq!(store.kind(), "os");
    store.delete(&key).unwrap();
    assert_eq!(store.get(&key).unwrap(), None);
    store.set(&key, SECRET).unwrap();
    assert_eq!(store.get(&key).unwrap().as_deref(), Some(SECRET));
    store.delete(&key).unwrap();
    assert_eq!(store.get(&key).unwrap(), None);
    store.delete(&key).unwrap();
    let tmp = TempDir::new();
    assert_eq!(secrets::open_default(&tmp.0).kind(), "os");
}
