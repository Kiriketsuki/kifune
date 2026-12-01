//! Two one-time migrations: the v1 `~/.kifune` dir to the platform dirs,
//! and a version 1 config file to version 2.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::CONFIG_FILE;
use super::layers::{self, CONFIG_VERSION, FileLayer};
use crate::error::{Error, Result};
use crate::paths::Dirs;
use crate::state::STATE_FILE;

/// The config key of the install id.
pub const INSTALL_ID: &str = "install_id";

/// Moves `config.json` and `state.json` from the legacy dir to the new
/// dirs, and returns one stderr line per moved file.
///
/// It runs only when `KIFUNE_HOME` is unset, the legacy dir exists, and the
/// new config dir has no `config.json`. It never overwrites a file in the
/// new dirs, and it moves `config.json` last, so a failed run repeats on the
/// next start. It leaves `api-key` in the legacy dir for `kifune init`.
pub fn migrate_legacy(dirs: &Dirs) -> Result<Vec<String>> {
    let Some(legacy) = dirs.legacy.as_ref().filter(|_| !dirs.overridden) else {
        return Ok(Vec::new());
    };
    let new_config = dirs.config.join(CONFIG_FILE);
    if !legacy.is_dir() || new_config.exists() {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    if move_if_free(&legacy.join(STATE_FILE), &dirs.data.join(STATE_FILE))? {
        lines.push(format!(
            "kifune: moved state from ~/.kifune to {}",
            dirs.data.display()
        ));
    }
    if move_if_free(&legacy.join(CONFIG_FILE), &new_config)? {
        lines.push(format!(
            "kifune: moved config from ~/.kifune to {}",
            dirs.config.display()
        ));
    }
    Ok(lines)
}

/// Moves `from` to `to` when `from` exists and `to` does not. A rename
/// across volumes fails, so a copy and a remove follow it.
fn move_if_free(from: &Path, to: &Path) -> Result<bool> {
    if !from.is_file() || to.exists() {
        return Ok(false);
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(from, to).is_err() {
        fs::copy(from, to).map_err(|e| move_error(from, to, &e))?;
        fs::remove_file(from).map_err(|e| move_error(from, to, &e))?;
    }
    Ok(true)
}

fn move_error(from: &Path, to: &Path, e: &std::io::Error) -> Error {
    Error::Config(format!(
        "cannot move {} to {}: {e}",
        from.display(),
        to.display()
    ))
}

/// Upgrades a version 1 file layer to version 2 and returns it with the
/// new text to write back. A layer that is missing or already at version
/// 2 gives `None`. Version 1 kifune signed `gh` in on the sandbox, so an
/// upgraded file keeps that with `gh_signin: true` unless it says
/// otherwise. A version other than 2 is an error.
pub fn upgrade_v1(file: &FileLayer, schema_url: &str) -> Result<Option<(FileLayer, String)>> {
    match file.version {
        _ if !file.exists => Ok(None),
        Some(CONFIG_VERSION) => Ok(None),
        Some(n) => Err(Error::Config(format!(
            "{}: version {n} is not supported. This kifune reads version {CONFIG_VERSION}",
            file.path.display()
        ))),
        None => {
            let mut values = file.values.clone();
            values
                .entry("gh_signin".to_string())
                .or_insert(Value::Bool(true));
            let text = layers::render_file(&values, schema_url)?;
            let upgraded = FileLayer {
                version: Some(CONFIG_VERSION),
                values,
                ..file.clone()
            };
            Ok(Some((upgraded, text)))
        }
    }
}

/// Adds `install_id` to a version 2 file that has none, and returns the
/// new layer with the text to write back. A missing file, a version 1 file
/// and a file that already holds an id give `None`, so the id never
/// changes once it is on disk.
pub fn add_install_id(
    file: &FileLayer,
    new_id: &str,
    schema_url: &str,
) -> Result<Option<(FileLayer, String)>> {
    let has_id = file
        .values
        .get(INSTALL_ID)
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if !file.exists || file.version != Some(CONFIG_VERSION) || has_id {
        return Ok(None);
    }
    let mut values = file.values.clone();
    values.insert(INSTALL_ID.to_string(), Value::String(new_id.to_string()));
    let text = layers::render_file(&values, schema_url)?;
    let upgraded = FileLayer {
        values,
        ..file.clone()
    };
    Ok(Some((upgraded, text)))
}

/// Writes `text` to `path` through a temp file and a rename, so a reader
/// never sees half a file.
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    let written = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        // The write already failed. A stray temp file is harmless.
        let _ = fs::remove_file(&tmp);
    }
    written.map_err(Error::from)
}
