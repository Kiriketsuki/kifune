//! The layered kifune config and the boat API key lookup.
//!
//! The config file lives in the platform config dir (see `crate::paths`).
//! Four layers set each key: defaults, the file, `KIFUNE_*` env variables
//! and `--config-set` flags, in rising precedence. The `*_in` and
//! `layers::*` functions take every input as a value, so tests never touch
//! the real home directory and never change environment variables.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::error::{Error, Result};
use crate::guard;
use crate::install;
use crate::paths::{self, Dirs, Env, Os};
use crate::secrets::{self, SecretStore};

pub mod gist;
pub mod keys;
pub mod layers;
pub mod migrate;

pub use layers::{CONFIG_VERSION, Layer, Resolved};

/// The config file name in the config dir.
pub const CONFIG_FILE: &str = "config.json";

/// The v1 key file. kifune reads it last, until `kifune init` imports it.
const KEY_FILE: &str = "api-key";

const NO_KEY: &str =
    "no boat API key: run kifune init, or set KIFUNE_BOAT_API_KEY for this process";

/// The refusal for a command that needs a config written by `kifune init`.
pub const NOT_SET_UP: &str = "kifune is not set up. Run: kifune init";

/// The JSON Schema of the config file, from the repo root. Its `$id` is the
/// URL that `kifune init` writes into `"$schema"`.
pub const SCHEMA_JSON: &str = include_str!("../config.schema.json");

pub const SANDBOX_TYPES: [&str; 4] = ["small", "default", "large", "xlarge"];
pub const T3_ACCESS_MODES: [&str; 5] = [
    "read-only",
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];
pub const IDLE_MINUTES_RANGE: (u64, u64) = (1, 1440);
pub const TTL_MINUTES_RANGE: (u64, u64) = (5, 10080);

/// The merged settings. `allowed_owners` and `github_user` have no
/// defaults: `kifune init` writes them. An unknown field is an error, so a
/// typo in a key name fails loudly instead of being ignored.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub allowed_owners: Vec<String>,
    /// Owners that pass the guard only with an explicit request in that
    /// call. Each entry names the GitHub account that kifune reads the
    /// clone token for. `kifune init` never adds an entry.
    pub explicit_owners: Vec<ExplicitOwner>,
    /// The one GitHub account that kifune reads a token for. Every token
    /// read uses it, never the repo owner and never the active `gh` account.
    pub github_user: String,
    /// True signs `gh` in on the sandbox as `github_user`.
    pub gh_signin: bool,
    pub idle_minutes: u64,
    pub ttl_minutes: u64,
    /// The sandbox type of a job that asks for no type.
    pub sandbox_type: String,
    /// The largest sandbox type that `sandbox_type` or one job can pick.
    /// It stops an agent from picking a costly machine on its own. Only
    /// the config file can raise it. See `layers::merge`.
    pub max_sandbox_type: String,
    /// The boat environment. The scoped API key works only for it.
    pub environment: String,
    pub t3_access: String,
    pub base_snapshot: Option<String>,
    pub api_base: String,
    /// The random id of this install. `kifune init` writes it once. `up`
    /// puts it on each sandbox as a label, and the reaper, `list` and
    /// `down all` act only on sandboxes with this id. See `crate::install`.
    pub install_id: String,
    /// SSH host names of other machines whose kifune events `stats` adds.
    pub peers: Vec<String>,
    /// The id of the secret gist that `kifune stats --publish` updates.
    /// The first publish writes it, so the embed URL never changes.
    pub stats_gist_id: Option<String>,
    /// The `explicit_owners` names that the config file itself sets, or
    /// `None` when the file does not set the key. It is not a config key:
    /// `layers::merge` fills it, and it seeds `crate::owners` so that env
    /// and flags cannot. A config built in code has `None`.
    #[serde(skip)]
    pub file_explicit_owners: Option<Vec<String>>,
}

/// One `explicit_owners` entry: a repo owner and the GitHub account whose
/// token clones its repos.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExplicitOwner {
    pub owner: String,
    pub github_user: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            allowed_owners: Vec::new(),
            explicit_owners: Vec::new(),
            github_user: String::new(),
            gh_signin: false,
            idle_minutes: 10,
            ttl_minutes: 60,
            sandbox_type: "default".to_string(),
            max_sandbox_type: "large".to_string(),
            environment: "kifune".to_string(),
            t3_access: "full-access".to_string(),
            base_snapshot: None,
            api_base: "https://boat.dev/api/v1".to_string(),
            install_id: String::new(),
            peers: Vec::new(),
            stats_gist_id: None,
            file_explicit_owners: None,
        }
    }
}

/// Checks every field range and enum. The error names the field. An empty
/// `allowed_owners` or `github_user` passes here, because `config show`
/// and `doctor` must run before `kifune init`. `require_initialised` gates
/// the commands that need them.
pub fn validate(c: &Config) -> Result<()> {
    check_range("idle_minutes", c.idle_minutes, IDLE_MINUTES_RANGE)?;
    check_range("ttl_minutes", c.ttl_minutes, TTL_MINUTES_RANGE)?;
    if c.ttl_minutes <= c.idle_minutes {
        return Err(field_error(
            "ttl_minutes",
            &format!("must be greater than idle_minutes ({})", c.idle_minutes),
        ));
    }
    check_one_of("max_sandbox_type", &c.max_sandbox_type, &SANDBOX_TYPES)?;
    check_sandbox_type(&c.sandbox_type, &c.max_sandbox_type)?;
    check_one_of("t3_access", &c.t3_access, &T3_ACCESS_MODES)?;
    check_owners(&c.allowed_owners)?;
    check_explicit_owners(&c.explicit_owners, &c.allowed_owners)?;
    if let Some(bad) = c.peers.iter().find(|p| !is_valid_peer(p)) {
        return Err(field_error(
            "peers",
            &format!("{bad:?} must match [A-Za-z0-9_][A-Za-z0-9_.-]*"),
        ));
    }
    if !c.github_user.is_empty() && !guard::is_valid_name(&c.github_user) {
        return Err(field_error(
            "github_user",
            &format!("{:?} must match [A-Za-z0-9_.-]+", c.github_user),
        ));
    }
    if !guard::is_valid_name(&c.environment) {
        return Err(field_error("environment", "must match [A-Za-z0-9_.-]+"));
    }
    if !c.install_id.is_empty() && !install::is_valid(&c.install_id) {
        return Err(field_error(
            "install_id",
            "must be 16 lowercase hex characters. Remove it and run kifune init",
        ));
    }
    if let Some(id) = &c.stats_gist_id
        && !gist::is_valid_id(id)
    {
        return Err(field_error(
            "stats_gist_id",
            &format!("{id:?} must be a gist id: 6 to 64 hex characters"),
        ));
    }
    check_api_base(&c.api_base)
}

/// Returns `cfg` with the sandbox type for one job. `None` keeps the
/// config `sandbox_type`. A type that is not in `SANDBOX_TYPES` is a usage
/// error. A type above `max_sandbox_type` is a guard refusal. The callers
/// run it before any network call.
pub fn with_sandbox_type(cfg: &Config, requested: Option<&str>) -> Result<Config> {
    let Some(t) = requested else {
        return Ok(cfg.clone());
    };
    // The error does not quote an unknown value, because it comes from a
    // flag or a tool input, like the other `up` usage errors.
    if !SANDBOX_TYPES.contains(&t) {
        return Err(Error::Usage(format!(
            "sandbox_type must be one of {}",
            SANDBOX_TYPES.join(", ")
        )));
    }
    if let Some(why) = above_cap(t, &cfg.max_sandbox_type) {
        return Err(Error::Guard(format!("sandbox_type {why}")));
    }
    Ok(Config {
        sandbox_type: t.to_string(),
        ..cfg.clone()
    })
}

/// Checks that the config `sandbox_type` is a known type and is not above
/// `max`. `max` must already be a known type.
fn check_sandbox_type(t: &str, max: &str) -> Result<()> {
    check_one_of("sandbox_type", t, &SANDBOX_TYPES)?;
    match above_cap(t, max) {
        Some(why) => Err(field_error("sandbox_type", &why)),
        None => Ok(()),
    }
}

/// Says why `t` is above `max`, or returns `None` when it is not. Both
/// must be known types.
fn above_cap(t: &str, max: &str) -> Option<String> {
    (type_rank(t) > type_rank(max)).then(|| {
        format!("{t:?} is above max_sandbox_type {max:?}. Only the user can raise max_sandbox_type in the config file")
    })
}

/// The place of a type in `SANDBOX_TYPES`, from small to large.
pub(crate) fn type_rank(t: &str) -> usize {
    SANDBOX_TYPES
        .iter()
        .position(|x| *x == t)
        .unwrap_or(usize::MAX)
}

/// Returns the URL that `kifune init` writes into `"$schema"`: the `$id`
/// of the embedded `config.schema.json`.
pub fn schema_url() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        serde_json::from_str::<Value>(SCHEMA_JSON)
            .ok()
            .and_then(|v| v.get("$id")?.as_str().map(str::to_string))
            .unwrap_or_default()
    })
}

/// Records the `--config-set` items for this process. `main` calls it once
/// before it runs a command. A second call has no effect.
pub fn set_flags(items: Vec<String>) {
    let _ = flag_items().set(items);
}

fn flag_items() -> &'static OnceLock<Vec<String>> {
    static FLAGS: OnceLock<Vec<String>> = OnceLock::new();
    &FLAGS
}

/// The key names that the `--config-set` flags of this process set.
pub fn config_set_keys() -> Vec<String> {
    set_keys(flag_items().get().map_or(&[][..], Vec::as_slice))
}

/// The key names of `--config-set key=value` items. An item with no `=`
/// sets no key.
pub fn set_keys(items: &[String]) -> Vec<String> {
    items
        .iter()
        .filter_map(|i| i.split_once('='))
        .map(|(k, _)| k.trim().to_string())
        .collect()
}

/// Marks this process as a plan-only run. `dirs` then reports the legacy
/// migration and moves no file. `main` calls it before the first `dirs`
/// call, for `init --print-plan` and `uninstall --print-plan`.
pub fn set_plan_only() {
    PLAN_ONLY.store(true, Ordering::SeqCst);
    set_read_only();
}

/// Marks this process as a run that changes no file, such as `doctor` and
/// `config show`. `dirs` then skips the legacy migration, `config_dir` and
/// `data_dir` point at the legacy files that the migration would move, and
/// `resolve` upgrades a version 1 file in memory only. `main` calls it
/// before the first `dirs` call.
pub fn set_read_only() {
    READ_ONLY.store(true, Ordering::SeqCst);
}

static PLAN_ONLY: AtomicBool = AtomicBool::new(false);
static READ_ONLY: AtomicBool = AtomicBool::new(false);

fn is_read_only() -> bool {
    READ_ONLY.load(Ordering::SeqCst)
}

/// Returns the platform dirs. The first call also runs the legacy
/// migration and prints each change to stderr, once per process. A
/// plan-only run prints each move it would make and moves nothing. A
/// read-only run prints nothing and moves nothing.
pub fn dirs() -> Result<Dirs> {
    static DIRS: OnceLock<std::result::Result<Dirs, String>> = OnceLock::new();
    DIRS.get_or_init(|| {
        let dirs = paths::resolve(Os::current(), &paths::process_env).map_err(message)?;
        let lines = if PLAN_ONLY.load(Ordering::SeqCst) {
            migrate::plan_legacy(&dirs)
        } else if is_read_only() {
            Vec::new()
        } else {
            migrate::migrate_legacy(&dirs).map_err(message)?
        };
        for line in lines {
            crate::stderr_line!("{line}");
        }
        Ok(dirs)
    })
    .clone()
    .map_err(Error::Config)
}

/// Returns the dirs that `config_dir` and `data_dir` read from. A
/// read-only run reads a file that the legacy migration would move from
/// the legacy dir.
fn file_dirs() -> Result<Dirs> {
    let d = dirs()?;
    Ok(if is_read_only() {
        migrate::read_only_view(&d)
    } else {
        d
    })
}

/// Returns the config dir, which holds `config.json`.
pub fn config_dir() -> Result<PathBuf> {
    Ok(file_dirs()?.config)
}

/// Returns the data dir, which holds `state.json`.
pub fn data_dir() -> Result<PathBuf> {
    Ok(file_dirs()?.data)
}

/// Returns one line for each legacy item that `kifune init` cleans up: a
/// file still in `~/.kifune`, an empty `~/.kifune`, and a version 1 config
/// file. It changes no file. `doctor` and `config show` report the lines.
pub fn legacy_notes() -> Result<Vec<String>> {
    let mut notes = migrate::legacy_notes(&dirs()?);
    let path = config_dir()?.join(CONFIG_FILE);
    let file = layers::read_file(&path)?;
    if file.exists && file.version.is_none() {
        notes.push(format!("{} is version 1", path.display()));
    }
    Ok(notes)
}

/// The dir for `state::Store`. It now returns the data dir. New code calls
/// `data_dir`, and this name stays until `doctor` moves over.
pub fn home_dir() -> Result<PathBuf> {
    data_dir()
}

/// Resolves every layer from the real environment, with no init gate.
/// `config show` and `doctor` use it.
pub fn resolve() -> Result<Resolved> {
    let flags = flag_items().get().map_or(&[][..], Vec::as_slice);
    resolve_with(&config_dir()?, &paths::process_env, flags, !is_read_only())
}

/// Resolves every layer from the given inputs. A version 1 file is
/// upgraded to version 2 and written back first.
pub fn resolve_in(config_dir: &Path, env: Env, flags: &[String]) -> Result<Resolved> {
    resolve_with(config_dir, env, flags, true)
}

/// Resolves every layer. A version 1 file is upgraded to version 2. With
/// `write` false, the upgrade stays in memory and prints nothing.
fn resolve_with(config_dir: &Path, env: Env, flags: &[String], write: bool) -> Result<Resolved> {
    let path = config_dir.join(CONFIG_FILE);
    let file = layers::read_file(&path)?;
    let file = match migrate::upgrade_v1(&file, schema_url())? {
        Some((upgraded, _)) if !write => upgraded,
        Some((upgraded, text)) => {
            // The user chose gh sign-in off by default for new installs. A
            // v1 install signed gh in, so the upgrade keeps that and says so.
            let note = if file.values.contains_key("gh_signin") {
                ""
            } else {
                ". It set gh_signin to true, as version 1 signed gh in. Set it to false to turn that off"
            };
            match migrate::write_atomic(&path, &text) {
                Ok(()) => {
                    crate::stderr_line!("kifune: upgraded {} to version 2{note}", path.display())
                }
                Err(e) => crate::stderr_line!(
                    "kifune: cannot write the upgraded {}: {e}. kifune uses it as version 2 for this run",
                    path.display()
                ),
            }
            upgraded
        }
        None => file,
    };
    let env_values = layers::env_layer(env)?;
    let flag_values = layers::flag_layer(flags)?;
    let resolved = layers::merge(&file, &env_values, &flag_values)?;
    for note in &resolved.notes {
        crate::stderr_line!("{note}");
    }
    Ok(resolved)
}

/// Reads the config file layer for `kifune init`. A version 1 file comes
/// back upgraded in memory. This function writes nothing.
pub fn read_file_layer(config_dir: &Path) -> Result<layers::FileLayer> {
    let file = layers::read_file(&config_dir.join(CONFIG_FILE))?;
    Ok(match migrate::upgrade_v1(&file, schema_url())? {
        Some((upgraded, _)) => upgraded,
        None => file,
    })
}

/// Renders the version 2 file text for `values`, after it checks that the
/// values merge into a valid config. The same values always give the same
/// bytes.
pub fn render_config(path: &Path, values: &layers::Values) -> Result<String> {
    let file = layers::FileLayer {
        path: path.to_path_buf(),
        exists: true,
        version: Some(CONFIG_VERSION),
        values: values.clone(),
    };
    let none = layers::Values::new();
    layers::merge(&file, &none, &none)?;
    layers::render_file(values, schema_url())
}

/// The lock file in the config dir that guards the install id migration.
const CONFIG_LOCK: &str = "config.lock";

/// Loads the merged config for a command that needs `kifune init`. It
/// refuses with exit code 2 before any key read or network call when
/// kifune is not set up.
///
/// A config from before the install id gets one here, once: this is the
/// migration for item "install id" of the self-serve spec. When the write
/// fails, the run goes on with no id, so it owns no sandbox and `up`
/// refuses. It never runs on a throwaway id.
pub fn load() -> Result<Config> {
    let resolved = resolve()?;
    require_initialised(&resolved)?;
    sync_owner_record(&resolved.config);
    if !resolved.config.install_id.is_empty() {
        return Ok(resolved.config);
    }
    let dir = config_dir()?;
    match ensure_install_id(&dir, &install::new_id) {
        Ok(Some(id)) => crate::stderr_line!(
            "kifune: added install_id {id} to {}",
            dir.join(CONFIG_FILE).display()
        ),
        Ok(None) => {}
        Err(e) => {
            crate::stderr_line!(
                "kifune: cannot add install_id to {}: {e}. Run kifune init",
                dir.join(CONFIG_FILE).display()
            );
            return Ok(resolved.config);
        }
    }
    Ok(resolve()?.config)
}

/// Writes the record of confirmed explicit owners when it is missing, and
/// adds new explicit owners to it (see `crate::owners`). An early record
/// means that a later file edit cannot change its seed. A failure only
/// prints a note: `grant::authorize` syncs again and refuses on an error.
fn sync_owner_record(cfg: &Config) {
    let result = data_dir().and_then(|dir| {
        std::fs::create_dir_all(&dir)?;
        crate::owners::sync(&crate::state::Store::open(&dir), cfg)
    });
    if let Err(e) = result {
        eprintln!("kifune: cannot update the owner record: {e}");
    }
}

/// Loads the merged config like `load`, but never adds the install id.
/// `doctor` uses it, because a check must not change the setup. In a
/// read-only run, `resolve` also skips the version 1 to version 2 write.
pub fn load_no_write() -> Result<Config> {
    let resolved = resolve()?;
    require_initialised(&resolved)?;
    Ok(resolved.config)
}

/// Writes a new install id into the config file in `config_dir` when the
/// file has none, and returns that id. It holds `config.lock` and reads the
/// file again inside the lock, so two processes that start at once agree
/// on one id: the second one finds the id of the first one on disk.
pub fn ensure_install_id(
    config_dir: &Path,
    new_id: &dyn Fn() -> Result<String>,
) -> Result<Option<String>> {
    let path = config_dir.join(CONFIG_FILE);
    crate::state::with_lock(&config_dir.join(CONFIG_LOCK), || {
        let file = layers::read_file(&path)?;
        let id = new_id()?;
        match migrate::add_install_id(&file, &id, schema_url())? {
            Some((_, text)) => {
                migrate::write_atomic(&path, &text)?;
                Ok(Some(id))
            }
            None => Ok(None),
        }
    })
}

/// Refuses when `kifune init` has not set kifune up.
pub fn require_initialised(r: &Resolved) -> Result<()> {
    if r.initialised {
        return Ok(());
    }
    Err(Error::Guard(NOT_SET_UP.to_string()))
}

/// True for the error that `require_initialised` returns.
pub fn is_not_set_up(e: &Error) -> bool {
    matches!(e, Error::Guard(m) if m == NOT_SET_UP)
}

/// Returns the trimmed boat API key: `KIFUNE_BOAT_API_KEY`, then the
/// secret store, then `BOAT_API_KEY`, then the v1 `api-key` file. The v1
/// file is `~/.kifune/api-key`, or `<KIFUNE_HOME>/api-key` when that is
/// set. The store opens once per process.
pub fn api_key() -> Result<String> {
    let d = dirs()?;
    let store = secret_store(&d);
    if let Some(key) = secrets::boat_api_key(store)? {
        return Ok(key);
    }
    match legacy_key_dir(&d) {
        Some(dir) => legacy_key_file(&dir)?.ok_or_else(|| Error::Config(NO_KEY.into())),
        None => Err(Error::Config(NO_KEY.into())),
    }
}

/// The store of this process and its fallback note.
type OpenedStore = (Box<dyn SecretStore>, Option<String>);

fn opened_store(d: &Dirs) -> &'static OpenedStore {
    static STORE: OnceLock<OpenedStore> = OnceLock::new();
    STORE.get_or_init(|| secrets::open_with_note(&d.config))
}

/// Returns the secret store of this process. It opens once. `api_key`,
/// `doctor` and `kifune init` share it. It prints nothing.
pub fn secret_store(d: &Dirs) -> &'static dyn SecretStore {
    opened_store(d).0.as_ref()
}

/// Returns the fallback note of the secret store, or `None` for the OS
/// store. Only `kifune init` prints it.
pub fn secret_store_note(d: &Dirs) -> Option<String> {
    opened_store(d).1.clone()
}

/// Returns the dir of the v1 `api-key` file: `<KIFUNE_HOME>` when that is
/// set, else the legacy `~/.kifune`.
pub fn legacy_key_dir(d: &Dirs) -> Option<PathBuf> {
    if d.overridden {
        Some(d.config.clone())
    } else {
        d.legacy.clone()
    }
}

/// Returns the path of the v1 `api-key` file in `dir`.
pub fn legacy_key_path(dir: &Path) -> PathBuf {
    dir.join(KEY_FILE)
}

/// Reads `<dir>/api-key`. A missing or blank file gives `None`. No error
/// carries the key.
pub fn legacy_key_file(dir: &Path) -> Result<Option<String>> {
    let path = legacy_key_path(dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text.trim().to_string()).filter(|k| !k.is_empty())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        // The io error text names only the error kind, never the file content.
        Err(e) => Err(Error::Config(format!(
            "cannot read {}: {e}",
            path.display()
        ))),
    }
}

/// Returns the inner text of a config error, so a cached error does not
/// gain a second `config error:` prefix.
fn message(e: Error) -> String {
    match e {
        Error::Config(m) => m,
        other => other.to_string(),
    }
}

fn field_error(field: &str, why: &str) -> Error {
    Error::Config(format!("{field}: {why}"))
}

fn check_range(field: &str, value: u64, (min, max): (u64, u64)) -> Result<()> {
    if (min..=max).contains(&value) {
        return Ok(());
    }
    Err(field_error(
        field,
        &format!("{value} is outside {min}..={max}"),
    ))
}

fn check_one_of(field: &str, value: &str, allowed: &[&str]) -> Result<()> {
    if allowed.contains(&value) {
        return Ok(());
    }
    Err(field_error(
        field,
        &format!("{value:?} is not one of {}", allowed.join(", ")),
    ))
}

/// True for an SSH host name or alias: letters, digits, `_`, `.` and
/// `-`, at most 253 characters, and no `-` or `.` first, so SSH never reads
/// it as an option.
pub fn is_valid_peer(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 253
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn check_owners(owners: &[String]) -> Result<()> {
    match owners.iter().find(|o| !guard::is_valid_name(o)) {
        Some(bad) => Err(field_error(
            "allowed_owners",
            &format!("{bad:?} must match [A-Za-z0-9_.-]+"),
        )),
        None => Ok(()),
    }
}

/// Checks each `explicit_owners` entry. An owner that is also in
/// `allowed_owners` is an error, because the permanent entry would make the
/// explicit gate do nothing. A repeated owner is an error, so one owner
/// cannot map to two accounts. Both checks ignore case, like the guard.
fn check_explicit_owners(entries: &[ExplicitOwner], allowed: &[String]) -> Result<()> {
    const FIELD: &str = "explicit_owners";
    for (i, e) in entries.iter().enumerate() {
        for (what, value) in [("owner", &e.owner), ("github_user", &e.github_user)] {
            if !guard::is_valid_name(value) {
                let why = format!("{what} {value:?} must match [A-Za-z0-9_.-]+");
                return Err(field_error(FIELD, &why));
            }
        }
        if allowed.iter().any(|a| a.eq_ignore_ascii_case(&e.owner)) {
            let why = format!(
                "{:?} is also in allowed_owners. Remove it from one of the two lists",
                e.owner
            );
            return Err(field_error(FIELD, &why));
        }
        if entries[..i]
            .iter()
            .any(|p| p.owner.eq_ignore_ascii_case(&e.owner))
        {
            return Err(field_error(FIELD, &format!("{:?} appears twice", e.owner)));
        }
    }
    Ok(())
}

/// The key travels in a header to `api_base`. Plain HTTP is allowed only for
/// a loopback host, so a test server works and the key never crosses a
/// network in clear text.
fn check_api_base(api_base: &str) -> Result<()> {
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"];
    let is_loopback = loopback.iter().any(|p| {
        api_base
            .strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
    });
    if api_base.starts_with("https://") || is_loopback {
        return Ok(());
    }
    Err(field_error(
        "api_base",
        "must use https (http only for loopback)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_error(text: &str) -> String {
        let layer = layers::parse_file(text, Path::new(CONFIG_FILE)).and_then(|f| {
            let none = layers::Values::new();
            layers::merge(&f, &none, &none)
        });
        match layer {
            Err(Error::Config(m)) => m,
            other => panic!("want a config error, got {other:?}"),
        }
    }

    #[test]
    fn defaults_match_the_spec() {
        let c = Config::default();
        assert!(c.allowed_owners.is_empty());
        assert!(c.explicit_owners.is_empty());
        assert_eq!(c.github_user, "");
        assert!(!c.gh_signin);
        assert_eq!(c.idle_minutes, 10);
        assert_eq!(c.ttl_minutes, 60);
        assert_eq!(c.sandbox_type, "default");
        assert_eq!(c.max_sandbox_type, "large");
        assert_eq!(c.environment, "kifune");
        assert_eq!(c.t3_access, "full-access");
        assert_eq!(c.base_snapshot, None);
        assert_eq!(c.api_base, "https://boat.dev/api/v1");
        validate(&c).unwrap();
    }

    #[test]
    fn a_job_type_defaults_to_the_config_type() {
        let c = Config {
            sandbox_type: "small".into(),
            ..Config::default()
        };
        assert_eq!(with_sandbox_type(&c, None).unwrap().sandbox_type, "small");
    }

    #[test]
    fn a_job_type_at_or_below_the_cap_replaces_the_config_type() {
        let c = Config::default();
        for t in ["small", "default", "large"] {
            let got = with_sandbox_type(&c, Some(t)).unwrap();
            assert_eq!(got.sandbox_type, t);
            assert_eq!(
                got,
                Config {
                    sandbox_type: t.into(),
                    ..c.clone()
                }
            );
        }
    }

    #[test]
    fn a_job_type_above_the_cap_is_refused_and_names_the_cap() {
        let e = with_sandbox_type(&Config::default(), Some("xlarge")).unwrap_err();
        assert!(matches!(e, Error::Guard(_)), "{e}");
        let m = e.to_string();
        assert!(m.contains("\"xlarge\""), "{m}");
        assert!(m.contains("max_sandbox_type"), "{m}");
        assert!(m.contains("\"large\""), "{m}");
        let c = Config {
            max_sandbox_type: "xlarge".into(),
            ..Config::default()
        };
        assert_eq!(
            with_sandbox_type(&c, Some("xlarge")).unwrap().sandbox_type,
            "xlarge"
        );
    }

    #[test]
    fn an_unknown_job_type_is_refused_with_the_list() {
        let e = with_sandbox_type(&Config::default(), Some("hunter2")).unwrap_err();
        assert!(matches!(e, Error::Usage(_)), "{e}");
        let m = e.to_string();
        assert!(
            m.contains("sandbox_type must be one of small, default, large, xlarge"),
            "{m}"
        );
        assert!(!m.contains("hunter2"), "{m}");
    }

    #[test]
    fn unknown_field_is_an_error_that_names_it() {
        let m = config_error(r#"{"public_host": true}"#);
        assert!(m.contains("public_host"), "{m}");
        assert!(m.contains(CONFIG_FILE), "{m}");
    }

    #[test]
    fn validation_names_the_field() {
        let cases = [
            (r#"{"idle_minutes": 0}"#, "idle_minutes"),
            (r#"{"idle_minutes": 1441}"#, "idle_minutes"),
            (r#"{"ttl_minutes": 4}"#, "ttl_minutes"),
            (r#"{"ttl_minutes": 10081}"#, "ttl_minutes"),
            (r#"{"idle_minutes": 30, "ttl_minutes": 30}"#, "ttl_minutes"),
            (r#"{"sandbox_type": "huge"}"#, "sandbox_type"),
            (r#"{"max_sandbox_type": "huge"}"#, "max_sandbox_type"),
            (
                r#"{"sandbox_type": "large", "max_sandbox_type": "default"}"#,
                "sandbox_type",
            ),
            (r#"{"t3_access": "root"}"#, "t3_access"),
            (r#"{"allowed_owners": ["a b"]}"#, "allowed_owners"),
            (r#"{"allowed_owners": ["-x"]}"#, "allowed_owners"),
            (r#"{"environment": "a;b"}"#, "environment"),
            (
                r#"{"explicit_owners": [{"owner": "a b", "github_user": "u"}]}"#,
                "explicit_owners",
            ),
            (
                r#"{"explicit_owners": [{"owner": "o", "github_user": "-u"}]}"#,
                "explicit_owners",
            ),
            (
                r#"{"allowed_owners": ["Org"], "explicit_owners": [{"owner": "org", "github_user": "u"}]}"#,
                "explicit_owners",
            ),
            (
                r#"{"explicit_owners": [{"owner": "o", "github_user": "u"}, {"owner": "O", "github_user": "v"}]}"#,
                "explicit_owners",
            ),
            (r#"{"github_user": "-x"}"#, "github_user"),
            (r#"{"github_user": "a b"}"#, "github_user"),
            (r#"{"github_user": "$(id)"}"#, "github_user"),
            (r#"{"api_base": "http://boat.dev/api/v1"}"#, "api_base"),
            (r#"{"api_base": "http://localhost.evil.com"}"#, "api_base"),
        ];
        for (text, field) in cases {
            let m = config_error(text);
            assert!(m.starts_with(field), "{text}: {m}");
        }
    }

    #[test]
    fn wrong_type_in_the_file_names_the_key() {
        let m = config_error(r#"{"idle_minutes": "ten"}"#);
        assert!(m.contains("idle_minutes must be a whole number"), "{m}");
        let m = config_error(r#"{"version": "2"}"#);
        assert!(m.contains("version must be a whole number"), "{m}");
    }

    #[test]
    fn every_listed_enum_value_is_valid() {
        for t in SANDBOX_TYPES {
            validate(&Config {
                sandbox_type: t.into(),
                max_sandbox_type: "xlarge".into(),
                ..Config::default()
            })
            .unwrap();
            validate(&Config {
                sandbox_type: "small".into(),
                max_sandbox_type: t.into(),
                ..Config::default()
            })
            .unwrap();
        }
        for a in T3_ACCESS_MODES {
            validate(&Config {
                t3_access: a.into(),
                ..Config::default()
            })
            .unwrap();
        }
    }

    #[test]
    fn loopback_http_api_base_is_valid() {
        for base in [
            "http://127.0.0.1:8080/api/v1",
            "http://localhost",
            "http://[::1]:9/",
        ] {
            check_api_base(base).unwrap();
        }
    }

    #[test]
    fn schema_url_comes_from_the_schema_id() {
        let url = schema_url();
        assert!(url.starts_with("https://"), "{url}");
        assert!(url.ends_with("/config.schema.json"), "{url}");
    }

    #[test]
    fn not_set_up_is_a_guard_error_with_exit_two() {
        let e = Error::Guard(NOT_SET_UP.into());
        assert!(is_not_set_up(&e));
        assert_eq!(e.exit_code(), 2);
        assert!(!is_not_set_up(&Error::Guard("other".into())));
    }
}
