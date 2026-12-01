//! Secret storage for the boat API key.
//!
//! Windows and macOS keep secrets in the OS credential store (Windows
//! Credential Manager, macOS Keychain) under the service `kifune`. Linux keeps
//! them in a mode-600 file in the config dir. Task T4 of
//! `docs/specs/todo/kifune-selfserve-spec.md` chose this split from a
//! prototype on 2026-12-01:
//!
//! - The pure-Rust Secret Service backend (zbus) failed in a headless boat
//!   sandbox with "result not returned from SS API" and added about 1.2 MB.
//! - The kernel keyutils backend worked headless, but the kernel drops its
//!   keys at reboot and after a few idle days. A probe passes on it, so the
//!   key would vanish later with no warning.
//!
//! This module uses only std, `crate::error` and the platform store crates.
//! No value ever goes into an error message or a `Debug` output.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result, redact};

/// The OS credential store service name for every kifune secret.
pub const SERVICE: &str = "kifune";

/// The store key (the OS account name) of the boat API key.
pub const BOAT_API_KEY: &str = "boat-api-key";

/// The environment variable that overrides every stored boat API key.
pub const ENV_KIFUNE_BOAT_API_KEY: &str = "KIFUNE_BOAT_API_KEY";

/// The boat CLI's own key variable. kifune reads it last, as a fallback.
pub const ENV_BOAT_API_KEY: &str = "BOAT_API_KEY";

/// The subdirectory of the config dir that holds the fallback files.
pub const SECRETS_DIR: &str = "secrets";

/// The longest key name that a store accepts.
const MAX_KEY_LEN: usize = 64;

/// One place to keep secrets, addressed by a short key name.
pub trait SecretStore: Send + Sync {
    /// Returns the trimmed value, or `None` when the key is absent or blank.
    fn get(&self, key: &str) -> Result<Option<String>>;
    /// Stores `value` under `key` and replaces any old value.
    fn set(&self, key: &str, value: &str) -> Result<()>;
    /// Removes `key`. A missing key is not an error.
    fn delete(&self, key: &str) -> Result<()>;
    /// A short name for the backend, such as `os` or `file`.
    fn kind(&self) -> &'static str;
}

/// Checks that `key` is a plain name: 1 to 64 characters of `[a-z0-9-]`,
/// not starting with `-`. The file store uses the key as a file name, so
/// this rule also blocks path traversal.
fn check_key(key: &str) -> Result<()> {
    let plain = key
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if key.is_empty() || key.len() > MAX_KEY_LEN || !plain || key.starts_with('-') {
        return Err(Error::Config(format!(
            "secret key {key:?} is invalid: use 1 to {MAX_KEY_LEN} characters of a-z, 0-9 and -"
        )));
    }
    Ok(())
}

/// Checks that a value to store is not blank, and returns it trimmed.
fn check_value(key: &str, value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(Error::Config(format!("secret {key} has an empty value")));
    }
    Ok(trimmed.to_string())
}

/// Trims `value` and turns a blank value into `None`.
fn non_blank(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Keeps secrets as one file per key in a directory.
///
/// On Unix the directory gets mode 700 and each file gets mode 600. On
/// Windows the files inherit the ACL of the user profile directory, which
/// grants access only to the user, SYSTEM and administrators. This store
/// does not set an ACL of its own.
#[derive(Debug, Clone)]
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    /// Makes a store over `dir`. The first `set` creates the directory.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The directory that holds the secret files.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file that holds `key`, after the key passes `check_key`.
    pub fn path(&self, key: &str) -> Result<PathBuf> {
        check_key(key)?;
        Ok(self.dir.join(key))
    }

    fn create_dir(&self) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        restrict_dir(&self.dir)
    }

    /// Writes `value` to a new temp file with mode 600, then renames it over
    /// the target. The rename gives an existing 644 file mode 600 too,
    /// because `mode()` applies only when a file is created.
    fn write_atomic(&self, target: &Path, key: &str, value: &str) -> Result<()> {
        let temp = self.dir.join(temp_name(key));
        let written = write_new_private(&temp, value).and_then(|()| {
            fs::rename(&temp, target)?;
            Ok(())
        });
        if written.is_err() {
            // Best effort: the temp file may not exist, and the first error
            // is the one to report.
            let _ = fs::remove_file(&temp);
        }
        written
    }
}

impl SecretStore for FileStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        let path = self.path(key)?;
        match fs::read_to_string(&path) {
            Ok(text) => Ok(non_blank(Some(text))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(file_error("read", &path, e)),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        let path = self.path(key)?;
        let value = check_value(key, value)?;
        self.create_dir()?;
        self.write_atomic(&path, key, &value).map_err(|e| match e {
            Error::Io(io) => file_error("write", &path, io),
            other => other,
        })
    }

    fn delete(&self, key: &str) -> Result<()> {
        let path = self.path(key)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(file_error("delete", &path, e)),
        }
    }

    fn kind(&self) -> &'static str {
        "file"
    }
}

/// Names the file and the action. The value never reaches this function.
fn file_error(action: &str, path: &Path, e: std::io::Error) -> Error {
    Error::Config(format!(
        "cannot {action} secret file {}: {e}",
        path.display()
    ))
}

/// A temp name that two processes do not share: dot, key, pid, clock.
fn temp_name(key: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!(".{key}.tmp-{}-{nanos}", std::process::id())
}

/// Creates `path` (it must not exist) with mode 600 on Unix and writes `value`.
fn write_new_private(path: &Path, value: &str) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(value.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

/// Gives the secrets directory mode 700 on Unix.
#[cfg(unix)]
fn restrict_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Windows relies on the profile ACL. See the `FileStore` doc.
#[cfg(not(unix))]
fn restrict_dir(_dir: &Path) -> Result<()> {
    Ok(())
}

/// The OS credential store: Windows Credential Manager or macOS Keychain,
/// service `kifune`, one account per key. Other platforms get no OS store,
/// and `OsStore::new` returns an error there.
pub struct OsStore {
    inner: os::Inner,
}

impl std::fmt::Debug for OsStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OsStore")
            .field("service", &SERVICE)
            .finish()
    }
}

impl OsStore {
    /// Opens the platform store. It does not probe it: see `open_default`.
    pub fn new() -> Result<Self> {
        os::open()
            .map(|inner| Self { inner })
            .map_err(|reason| Error::Config(format!("OS credential store: {reason}")))
    }

    /// Writes and deletes a probe entry. The account name holds the process
    /// id, so the CLI, the MCP server and the reaper never share one probe.
    /// A missing entry on the delete means another process removed it, and
    /// the store still works.
    fn probe(&self) -> std::result::Result<(), String> {
        let account = format!("probe-{}", std::process::id());
        os::set(&self.inner, &account, "probe")?;
        os::delete(&self.inner, &account)
    }
}

impl SecretStore for OsStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        check_key(key)?;
        let value = os::get(&self.inner, key).map_err(|r| os_error("read", key, &r))?;
        Ok(non_blank(value))
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        check_key(key)?;
        let value = check_value(key, value)?;
        os::set(&self.inner, key, &value).map_err(|r| os_error("write", key, &r))
    }

    fn delete(&self, key: &str) -> Result<()> {
        check_key(key)?;
        os::delete(&self.inner, key).map_err(|r| os_error("delete", key, &r))
    }

    fn kind(&self) -> &'static str {
        "os"
    }
}

fn os_error(action: &str, key: &str, reason: &str) -> Error {
    Error::Config(format!(
        "cannot {action} secret {key} in the OS credential store: {reason}"
    ))
}

/// The platform half of `OsStore`. Each function returns a plain reason
/// string on failure, built by `describe`, so no store error leaks data.
#[cfg(any(windows, target_os = "macos"))]
mod os {
    use std::sync::Arc;

    use keyring_core::{CredentialStore, Entry, Error as KError};

    use super::SERVICE;
    use crate::error::redact;

    pub type Inner = Arc<CredentialStore>;
    type Reason<T> = std::result::Result<T, String>;

    pub fn open() -> Reason<Inner> {
        #[cfg(windows)]
        let store = windows_native_keyring_store::Store::new();
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new();
        let store: Inner = store.map_err(|e| describe(&e))?;
        Ok(store)
    }

    fn entry(store: &Inner, account: &str) -> Reason<Entry> {
        Entry::new_in_store(store, SERVICE, account).map_err(|e| describe(&e))
    }

    pub fn get(store: &Inner, account: &str) -> Reason<Option<String>> {
        match entry(store, account)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(KError::NoEntry) => Ok(None),
            Err(e) => Err(describe(&e)),
        }
    }

    pub fn set(store: &Inner, account: &str, value: &str) -> Reason<()> {
        entry(store, account)?
            .set_password(value)
            .map_err(|e| describe(&e))
    }

    pub fn delete(store: &Inner, account: &str) -> Reason<()> {
        match entry(store, account)?.delete_credential() {
            Ok(()) | Err(KError::NoEntry) => Ok(()),
            Err(e) => Err(describe(&e)),
        }
    }

    /// Maps each variant by hand. `BadEncoding` and `BadDataFormat` carry
    /// the stored bytes, and `Ambiguous` carries entries, so this function
    /// never formats a store error with `{:?}` or with its own `Display`.
    fn describe(e: &KError) -> String {
        let text = match e {
            KError::PlatformFailure(p) => format!("platform failure: {p}"),
            KError::NoStorageAccess(p) => format!("no access to the store: {p}"),
            KError::NoEntry => "no such entry".to_string(),
            KError::BadEncoding(_) => "the stored value is not UTF-8".to_string(),
            KError::BadDataFormat(..) => "the stored value is malformed".to_string(),
            KError::BadStoreFormat(r) => format!("the store is malformed: {r}"),
            KError::TooLong(name, len) => format!("{name} is longer than {len} characters"),
            KError::Invalid(name, r) => format!("{name} is invalid: {r}"),
            KError::Ambiguous(items) => format!("{} entries match", items.len()),
            KError::NoDefaultStore => "no store is set".to_string(),
            KError::NotSupportedByStore(r) => format!("not supported: {r}"),
            _ => "unknown store error".to_string(),
        };
        redact(&text)
    }
}

/// Platforms with no OS store in this build. Every call returns the reason.
#[cfg(not(any(windows, target_os = "macos")))]
mod os {
    type Reason<T> = std::result::Result<T, String>;

    /// No value of this type exists, because `open` always fails.
    pub enum Inner {}

    const REASON: &str = "kifune has no OS credential store on this platform";

    pub fn open() -> Reason<Inner> {
        Err(REASON.to_string())
    }

    pub fn get(inner: &Inner, _account: &str) -> Reason<Option<String>> {
        match *inner {}
    }

    pub fn set(inner: &Inner, _account: &str, _value: &str) -> Reason<()> {
        match *inner {}
    }

    pub fn delete(inner: &Inner, _account: &str) -> Reason<()> {
        match *inner {}
    }
}

/// The stderr line that `open_default` prints when it falls back to a file.
pub fn fallback_warning(reason: &str, dir: &Path) -> String {
    format!(
        "kifune: OS credential store unavailable ({}), using {} (mode 600)",
        redact(reason),
        dir.display()
    )
}

/// Opens the OS store and probes it once. If either step fails, it returns
/// a `FileStore` over `<config_dir>/secrets`. It prints nothing: see
/// `open_with_note`.
pub fn open_default(config_dir: &Path) -> Box<dyn SecretStore> {
    open_with_note(config_dir).0
}

/// Opens the store like `open_default`, and also returns the
/// `fallback_warning` line when it falls back to the file store. Only
/// `kifune init` prints that line, because on Linux the fallback is the
/// normal case and a line on every command is noise. `doctor` shows the
/// store as an INFO line instead.
pub fn open_with_note(config_dir: &Path) -> (Box<dyn SecretStore>, Option<String>) {
    let opened = os::open().and_then(|inner| {
        let store = OsStore { inner };
        store.probe().map(|()| store)
    });
    match opened {
        Ok(store) => (Box::new(store), None),
        Err(reason) => {
            let file = FileStore::new(config_dir.join(SECRETS_DIR));
            let note = fallback_warning(&reason, file.dir());
            (Box::new(file), Some(note))
        }
    }
}

/// The detail of the doctor INFO line `secret store`: `os`, or `file` and
/// the dir that holds the secret files.
pub fn store_info(kind: &str, config_dir: &Path) -> String {
    if kind == "file" {
        format!("file {}", config_dir.join(SECRETS_DIR).display())
    } else {
        kind.to_string()
    }
}

/// Returns the boat API key: `KIFUNE_BOAT_API_KEY`, then the store key
/// `boat-api-key`, then `BOAT_API_KEY`. Values are trimmed, and a blank
/// value counts as absent. A store error stops the search, so a broken
/// store is not hidden behind an older `BOAT_API_KEY`.
pub fn boat_api_key(store: &dyn SecretStore) -> Result<Option<String>> {
    boat_api_key_from(&|name| std::env::var(name).ok(), store)
}

/// `boat_api_key` with the environment passed in, for tests.
pub fn boat_api_key_from(
    env: &dyn Fn(&str) -> Option<String>,
    store: &dyn SecretStore,
) -> Result<Option<String>> {
    if let Some(key) = non_blank(env(ENV_KIFUNE_BOAT_API_KEY)) {
        return Ok(Some(key));
    }
    if let Some(key) = non_blank(store.get(BOAT_API_KEY)?) {
        return Ok(Some(key));
    }
    Ok(non_blank(env(ENV_BOAT_API_KEY)))
}
