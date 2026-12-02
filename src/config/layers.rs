//! The four config layers and the merge that tracks where each value came
//! from. The precedence is defaults, then the file, then `KIFUNE_*` env
//! variables, then `--config-set` flags. A later layer wins.

use std::collections::BTreeMap;
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::keys::{self, KEYS};
use super::{Config, SANDBOX_TYPES, type_rank, validate};
use crate::error::{Error, Result};
use crate::paths::Env;

/// The file key that names the JSON Schema. Only the file holds it.
pub const SCHEMA_KEY: &str = "$schema";

/// The file key that holds the format version. Only the file holds it.
pub const VERSION_KEY: &str = "version";

/// The format version that this kifune reads and writes.
pub const CONFIG_VERSION: u64 = 2;

/// Where a value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Default,
    File,
    Env,
    Flag,
}

impl Layer {
    /// The lower-case name that `config show` prints.
    pub fn as_str(self) -> &'static str {
        match self {
            Layer::Default => "default",
            Layer::File => "file",
            Layer::Env => "env",
            Layer::Flag => "flag",
        }
    }
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The values one layer sets, keyed by config key.
pub type Values = Map<String, Value>;

/// The parsed config file.
#[derive(Debug, Clone, PartialEq)]
pub struct FileLayer {
    pub path: PathBuf,
    pub exists: bool,
    /// The `version` key. `None` means a version 1 file, which had no key.
    pub version: Option<u64>,
    /// The settable keys that the file sets. `$schema` and `version` are
    /// not in this map.
    pub values: Values,
}

/// The merged config and the layer of each key.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub config: Config,
    pub sources: BTreeMap<&'static str, Layer>,
    /// The config file path, whether or not it exists.
    pub file: PathBuf,
    /// True when `kifune init` set kifune up. See `is_initialised`.
    pub initialised: bool,
    /// Lines for stderr about values that the merge ignored, such as an
    /// env or flag value that tries to raise `max_sandbox_type`.
    pub notes: Vec<String>,
}

/// Reads the config file. A missing file gives an empty layer. The errors
/// name the file and the key.
pub fn read_file(path: &Path) -> Result<FileLayer> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(FileLayer {
                path: path.to_path_buf(),
                exists: false,
                version: None,
                values: Values::new(),
            });
        }
        Err(e) => return Err(file_error(path, &format!("cannot read: {e}"))),
    };
    parse_file(&text, path)
}

/// Parses config file text. `path` names the file in errors.
pub fn parse_file(text: &str, path: &Path) -> Result<FileLayer> {
    let value: Value = serde_json::from_str(text).map_err(|e| file_error(path, &e.to_string()))?;
    let Value::Object(object) = value else {
        return Err(file_error(path, "must hold a JSON object"));
    };
    let mut version = None;
    let mut values = Values::new();
    for (name, v) in object {
        match name.as_str() {
            SCHEMA_KEY if v.is_string() => {}
            SCHEMA_KEY => return Err(file_error(path, "$schema must be a string")),
            VERSION_KEY => {
                let n = v
                    .as_u64()
                    .ok_or_else(|| file_error(path, "version must be a whole number"))?;
                version = Some(n);
            }
            _ => {
                let key = keys::find(&name).ok_or_else(|| {
                    file_error(
                        path,
                        &format!("unknown key {name:?}. Known keys: {}", keys::names()),
                    )
                })?;
                if !keys::type_ok(key.kind, &v) {
                    let want = keys::type_name(key.kind);
                    return Err(file_error(path, &format!("{name} must be {want}")));
                }
                values.insert(name, v);
            }
        }
    }
    Ok(FileLayer {
        path: path.to_path_buf(),
        exists: true,
        version,
        values,
    })
}

/// Reads every `KIFUNE_<KEY>` variable. A blank variable counts as unset.
pub fn env_layer(env: Env) -> Result<Values> {
    let mut values = Values::new();
    for key in KEYS {
        let var = keys::env_name(key.name);
        let Some(text) = env(&var).filter(|t| !t.trim().is_empty()) else {
            continue;
        };
        let v = keys::parse_text(key.kind, &text)
            .map_err(|why| Error::Config(format!("{var}: {why}")))?;
        values.insert(key.name.to_string(), v);
    }
    Ok(values)
}

/// Parses `--config-set key=value` items. A later item for the same key
/// wins. An empty value clears a list or `base_snapshot`.
pub fn flag_layer(items: &[String]) -> Result<Values> {
    let mut values = Values::new();
    for item in items {
        let (name, text) = item
            .split_once('=')
            .ok_or_else(|| Error::Usage(format!("--config-set {item:?} needs key=value")))?;
        let name = name.trim();
        let key = keys::find(name).ok_or_else(|| {
            Error::Usage(format!(
                "--config-set: unknown key {name:?}. Known keys: {}",
                keys::names()
            ))
        })?;
        let v = keys::parse_text(key.kind, text)
            .map_err(|why| Error::Usage(format!("--config-set {name}: {why}")))?;
        values.insert(name.to_string(), v);
    }
    Ok(values)
}

/// Merges the layers over the defaults, records the layer of each key and
/// validates the result.
pub fn merge(file: &FileLayer, env: &Values, flags: &Values) -> Result<Resolved> {
    let Value::Object(mut merged) = serde_json::to_value(Config::default())? else {
        return Err(Error::Config(
            "config: the defaults are not an object".into(),
        ));
    };
    let mut sources: BTreeMap<&'static str, Layer> =
        KEYS.iter().map(|k| (k.name, Layer::Default)).collect();
    let layers = [
        (Layer::File, &file.values),
        (Layer::Env, env),
        (Layer::Flag, flags),
    ];
    for (layer, values) in layers {
        for key in KEYS {
            if let Some(v) = values.get(key.name) {
                merged.insert(key.name.to_string(), v.clone());
                sources.insert(key.name, layer);
            }
        }
    }
    let mut config: Config = serde_json::from_value(Value::Object(merged))
        .map_err(|e| Error::Config(format!("config: {e}")))?;
    config.file_explicit_owners = file_explicit_owners(file);
    let notes = cap_from_file(file, &mut config, &mut sources)
        .into_iter()
        .collect();
    validate(&config)?;
    let initialised = is_initialised(file, &config);
    Ok(Resolved {
        config,
        sources,
        file: file.path.clone(),
        initialised,
        notes,
    })
}

/// The key that only the config file can raise.
const CAP_KEY: &str = "max_sandbox_type";

/// Sets `max_sandbox_type` from the file layer. An env or flag value may
/// lower the cap, but a value above the file cap is ignored, so an agent
/// cannot raise it for one run. The returned note says what was ignored.
fn cap_from_file(
    file: &FileLayer,
    config: &mut Config,
    sources: &mut BTreeMap<&'static str, Layer>,
) -> Option<String> {
    let cap = file_cap(file);
    let file_layer = if file.values.contains_key(CAP_KEY) {
        Layer::File
    } else {
        Layer::Default
    };
    let layer = sources.get(CAP_KEY).copied().unwrap_or(Layer::Default);
    let asked = config.max_sandbox_type.clone();
    let above = SANDBOX_TYPES.contains(&asked.as_str()) && type_rank(&asked) > type_rank(&cap);
    let note = match layer {
        Layer::Env | Layer::Flag if above => Some(format!(
            "kifune: ignored max_sandbox_type {asked:?} from {layer}: it is above the config file cap {cap:?}. Only the user can raise max_sandbox_type in the config file"
        )),
        Layer::Env | Layer::Flag => return None,
        Layer::Default | Layer::File => None,
    };
    config.max_sandbox_type = cap;
    sources.insert(CAP_KEY, file_layer);
    note
}

/// The cap that the file sets. A file with no `max_sandbox_type` gets the
/// larger of `large` and its own `sandbox_type`, so a file from before
/// the cap keeps working.
fn file_cap(file: &FileLayer) -> String {
    if let Some(cap) = file.values.get(CAP_KEY).and_then(Value::as_str) {
        return cap.to_string();
    }
    let base = Config::default().max_sandbox_type;
    match file.values.get("sandbox_type").and_then(Value::as_str) {
        Some(t) if SANDBOX_TYPES.contains(&t) && type_rank(t) > type_rank(&base) => t.to_string(),
        _ => base,
    }
}

/// Returns the owner names of the `explicit_owners` key in the file layer,
/// or `None` when the file does not set it. `merge` has already checked
/// the shape of the value.
fn file_explicit_owners(file: &FileLayer) -> Option<Vec<String>> {
    let entries = file.values.get("explicit_owners")?.as_array()?;
    Some(
        entries
            .iter()
            .filter_map(|e| e.get("owner")?.as_str().map(str::to_string))
            .collect(),
    )
}

/// True when the file exists at version 2 and itself sets a non-empty
/// `allowed_owners` and `github_user`, and the merged config keeps both
/// non-empty. An identity from env or flags alone does not count, because
/// only `kifune init` sets kifune up.
pub fn is_initialised(file: &FileLayer, merged: &Config) -> bool {
    let owners = file
        .values
        .get("allowed_owners")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    let user = file
        .values
        .get("github_user")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    file.exists
        && file.version == Some(CONFIG_VERSION)
        && owners
        && user
        && !merged.allowed_owners.is_empty()
        && !merged.github_user.is_empty()
}

/// Renders a version 2 file: `$schema`, `version`, then each key the layer
/// sets, in table order, one key per line. The output is stable, so the
/// same values always give the same bytes.
pub fn render_file(values: &Values, schema_url: &str) -> Result<String> {
    let mut lines = vec![
        format!("  {}: {}", json(SCHEMA_KEY)?, json(schema_url)?),
        format!("  {}: {CONFIG_VERSION}", json(VERSION_KEY)?),
    ];
    for key in KEYS {
        if let Some(v) = values.get(key.name) {
            lines.push(format!(
                "  {}: {}",
                json(key.name)?,
                serde_json::to_string(v)?
            ));
        }
    }
    Ok(format!("{{\n{}\n}}\n", lines.join(",\n")))
}

fn json(s: &str) -> Result<String> {
    Ok(serde_json::to_string(s)?)
}

fn file_error(path: &Path, why: &str) -> Error {
    Error::Config(format!("{}: {why}", path.display()))
}
