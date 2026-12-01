//! `kifune config show`: print each config key, its value and the layer it
//! came from. It runs before `kifune init`, so a new user can see what
//! kifune would use. No secret lives in the config, so nothing is masked.

use serde_json::{Value, json};

use crate::config::{self, Resolved, keys::KEYS};
use crate::error::Result;

/// Returns the process exit code on success. `--json` prints one object.
pub fn run(json_flag: bool) -> Result<i32> {
    // config show changes no file, so it reports the legacy items on
    // stderr and leaves the clean up to kifune init.
    for note in config::legacy_notes()? {
        eprintln!("kifune: WARN legacy config: {note} fix: kifune init");
    }
    let resolved = config::resolve()?;
    if json_flag {
        println!("{}", serde_json::to_string_pretty(&to_json(&resolved)?)?);
    } else {
        print!("{}", render_table(&resolved)?);
    }
    Ok(0)
}

/// One row per key: the key, its JSON value and its layer.
pub fn rows(r: &Resolved) -> Result<Vec<(&'static str, Value, &'static str)>> {
    let Value::Object(values) = serde_json::to_value(&r.config)? else {
        return Ok(Vec::new());
    };
    Ok(KEYS
        .iter()
        .map(|k| {
            let value = values.get(k.name).cloned().unwrap_or(Value::Null);
            let layer = r.sources.get(k.name).map_or("default", |l| l.as_str());
            (k.name, value, layer)
        })
        .collect())
}

/// `{file, initialised, keys: [{key, value, layer}]}`.
pub fn to_json(r: &Resolved) -> Result<Value> {
    let keys: Vec<Value> = rows(r)?
        .into_iter()
        .map(|(key, value, layer)| json!({"key": key, "value": value, "layer": layer}))
        .collect();
    Ok(json!({
        "file": r.file.display().to_string(),
        "initialised": r.initialised,
        "keys": keys,
    }))
}

/// A plain table with a header line that names the file and the setup state.
pub fn render_table(r: &Resolved) -> Result<String> {
    let rows = rows(r)?;
    let cells: Vec<(String, String, String)> = rows
        .iter()
        .map(|(k, v, l)| {
            (
                k.to_string(),
                serde_json::to_string(v).unwrap_or_default(),
                l.to_string(),
            )
        })
        .collect();
    let header = ("KEY".to_string(), "VALUE".to_string(), "LAYER".to_string());
    let all: Vec<&(String, String, String)> =
        std::iter::once(&header).chain(cells.iter()).collect();
    let key_w = all.iter().map(|c| c.0.len()).max().unwrap_or(0);
    let val_w = all.iter().map(|c| c.1.len()).max().unwrap_or(0);
    let setup = if r.initialised {
        "set up".to_string()
    } else {
        config::NOT_SET_UP.to_string()
    };
    let mut out = format!("file: {} ({setup})\n", r.file.display());
    for (k, v, l) in all {
        out.push_str(&format!("{k:<key_w$}  {v:<val_w$}  {l}\n"));
    }
    Ok(out)
}
