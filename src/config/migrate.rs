//! Two one-time migrations: the v1 `~/.kifune` dir to the platform dirs,
//! and a version 1 config file to version 2.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::CONFIG_FILE;
use super::layers::{self, CONFIG_VERSION, FileLayer};
use crate::error::{Error, Result};
use crate::paths::Dirs;
use crate::state::STATE_FILE;

/// The config key of the install id.
pub const INSTALL_ID: &str = "install_id";

/// One file that the legacy migration moves.
struct Move {
    what: &'static str,
    from: PathBuf,
    to: PathBuf,
    dest: PathBuf,
}

/// Lists the files that the legacy migration moves, in move order.
///
/// It lists nothing when `KIFUNE_HOME` is set, the legacy dir is missing,
/// or the new config dir already has `config.json`. It skips a file that
/// is missing in the legacy dir or already present in the new dirs.
/// `config.json` comes last, so a failed run repeats on the next start.
fn pending_moves(dirs: &Dirs) -> Vec<Move> {
    let Some(legacy) = dirs.legacy.as_ref().filter(|_| !dirs.overridden) else {
        return Vec::new();
    };
    let new_config = dirs.config.join(CONFIG_FILE);
    if !legacy.is_dir() || new_config.exists() {
        return Vec::new();
    }
    let candidates = [
        Move {
            what: "state",
            from: legacy.join(STATE_FILE),
            to: dirs.data.join(STATE_FILE),
            dest: dirs.data.clone(),
        },
        Move {
            what: "config",
            from: legacy.join(CONFIG_FILE),
            to: new_config,
            dest: dirs.config.clone(),
        },
    ];
    candidates
        .into_iter()
        .filter(|m| m.from.is_file() && !m.to.exists())
        .collect()
}

/// Moves `config.json` and `state.json` from the legacy dir to the new
/// dirs, then removes the legacy dir when it is empty. It returns one
/// stderr line per change.
///
/// It never overwrites a file in the new dirs. It leaves `api-key` in the
/// legacy dir for `kifune init`, so a dir that holds it stays. See
/// `pending_moves` for when it moves a file.
pub fn migrate_legacy(dirs: &Dirs) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    for m in pending_moves(dirs) {
        if move_if_free(&m.from, &m.to)? {
            lines.push(format!(
                "kifune: moved {} from ~/.kifune to {}",
                m.what,
                m.dest.display()
            ));
        }
    }
    lines.extend(remove_empty_legacy(dirs));
    Ok(lines)
}

/// Returns the legacy dir when it exists, is empty and `KIFUNE_HOME` is
/// not set.
fn empty_legacy(dirs: &Dirs) -> Option<&Path> {
    let legacy = dirs.legacy.as_deref().filter(|_| !dirs.overridden)?;
    let mut entries = fs::read_dir(legacy).ok()?;
    entries.next().is_none().then_some(legacy)
}

/// Removes the empty legacy dir. A dir that holds any file stays, because
/// `fs::remove_dir` never removes contents. Kifune 0.1.0 moved the files
/// and left the empty dir, so this runs even when no file moves.
fn remove_empty_legacy(dirs: &Dirs) -> Option<String> {
    let legacy = empty_legacy(dirs)?;
    Some(match fs::remove_dir(legacy) {
        Ok(()) => "kifune: removed the empty legacy dir ~/.kifune".to_string(),
        Err(e) => format!(
            "kifune: cannot remove the empty legacy dir {}: {e}",
            legacy.display()
        ),
    })
}

/// Returns the dirs that a run which writes nothing reads from. A file
/// that the legacy migration would move is still in the legacy dir, so
/// such a run reads it there. The `legacy` field and the other fields stay.
pub fn read_only_view(dirs: &Dirs) -> Dirs {
    let moves = pending_moves(dirs);
    let source = |what: &str, new: &PathBuf| {
        moves
            .iter()
            .find(|m| m.what == what)
            .and_then(|m| m.from.parent())
            .map_or_else(|| new.clone(), Path::to_path_buf)
    };
    Dirs {
        config: source("config", &dirs.config),
        data: source("state", &dirs.data),
        ..dirs.clone()
    }
}

/// Returns one line for each legacy item that `kifune init` would clean
/// up: a file still in the legacy dir, and an empty legacy dir. It
/// changes no file. `doctor` and `config show` report these lines.
pub fn legacy_notes(dirs: &Dirs) -> Vec<String> {
    let moves = pending_moves(dirs).into_iter().map(|m| {
        format!(
            "the {} is still in the legacy dir {}",
            m.what,
            m.from.display()
        )
    });
    let empty =
        empty_legacy(dirs).map(|d| format!("the empty legacy dir {} is still there", d.display()));
    moves.chain(empty).collect()
}

/// Returns the lines that `migrate_legacy` would print, and changes no
/// file. A plan-only run, such as `init --print-plan`, uses it.
pub fn plan_legacy(dirs: &Dirs) -> Vec<String> {
    let moves = pending_moves(dirs);
    let mut lines: Vec<String> = moves
        .iter()
        .map(|m| {
            format!(
                "kifune: would move {} from ~/.kifune to {}",
                m.what,
                m.dest.display()
            )
        })
        .collect();
    if empty_after(dirs, &moves) {
        lines.push("kifune: would remove the empty legacy dir ~/.kifune".to_string());
    }
    lines
}

/// True when the legacy dir exists and holds only the files in `moves`,
/// so that `migrate_legacy` removes it after the moves.
fn empty_after(dirs: &Dirs, moves: &[Move]) -> bool {
    let Some(legacy) = dirs.legacy.as_deref().filter(|_| !dirs.overridden) else {
        return false;
    };
    let Ok(entries) = fs::read_dir(legacy) else {
        return false;
    };
    entries
        .map(|e| e.map(|e| e.path()))
        .all(|p| p.is_ok_and(|p| moves.iter().any(|m| m.from == p)))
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
