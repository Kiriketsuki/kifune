//! The last steps of `init`: write the config, register the MCP entries,
//! and print the summary.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{Deps, Flow, Inputs, Options, at, config_path, line};
use crate::clients::{self, Entry, Outcome};
use crate::config::{self, layers::Values, migrate};
use crate::error::redact;

/// Writes the version 2 config. It keeps every key the file already sets
/// and sets the four keys that `init` owns. It adds `install_id` only when
/// the file has none, so the id never changes. The same inputs give the
/// same bytes, and an equal file is not written again.
pub fn write_config(
    opts: &Options,
    d: &mut Deps,
    existing: &Values,
    inputs: &Inputs,
) -> Flow<PathBuf> {
    const STEP: &str = "config";
    let path = config_path(&d.config_dir);
    let mut values = existing.clone();
    let owners: Vec<Value> = inputs.owners.iter().map(|o| json!(o)).collect();
    values.insert("allowed_owners".into(), Value::Array(owners));
    values.insert("github_user".into(), json!(inputs.github_user));
    values.insert("gh_signin".into(), json!(inputs.gh_signin));
    values.insert("environment".into(), json!(inputs.environment));
    let has_id = values
        .get(migrate::INSTALL_ID)
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if !has_id {
        let id = (d.new_install_id)().map_err(at(STEP))?;
        values.insert(migrate::INSTALL_ID.into(), json!(id));
    }
    let text = config::render_config(&path, &values).map_err(at(STEP))?;
    let current = std::fs::read_to_string(&path).ok();
    if current.as_deref() == Some(text.as_str()) {
        let what = format!("skipped ({} is up to date)", path.display());
        line(d.out, STEP, &what);
        return Ok(path);
    }
    if opts.print_plan {
        let what = format!("would write {}", path.display());
        line(d.out, STEP, &what);
        return Ok(path);
    }
    std::fs::create_dir_all(&d.config_dir).map_err(|e| at(STEP)(e.into()))?;
    migrate::write_atomic(&path, &text).map_err(at(STEP))?;
    line(d.out, STEP, &format!("changed (wrote {})", path.display()));
    Ok(path)
}

/// Registers `kifune mcp` in each client. A client failure does not stop
/// the others. It returns false when any client failed.
pub fn mcp(opts: &Options, d: &mut Deps) -> bool {
    if opts.no_mcp {
        line(d.out, "mcp", "skipped (--no-mcp)");
        return true;
    }
    let want = Entry::kifune(&d.exe);
    let mut ok = true;
    for client in d.clients.clone() {
        let step = format!("mcp {}", client.name());
        let status = match clients::register(client, &want, opts.print_plan) {
            Ok(Outcome::NotFound) => "skipped (not found)".to_string(),
            Ok(Outcome::Unchanged) => "skipped (same entry)".to_string(),
            Ok(Outcome::Added) if opts.print_plan => "would add the kifune entry".to_string(),
            Ok(Outcome::Added) => "changed (added the kifune entry)".to_string(),
            Ok(Outcome::Replaced) if opts.print_plan => {
                "would replace a different kifune entry".to_string()
            }
            Ok(Outcome::Replaced) => "changed (replaced a different kifune entry)".to_string(),
            Err(e) => {
                ok = false;
                format!("failed ({})", redact(&e.to_string()))
            }
        };
        line(d.out, &step, &status);
    }
    ok
}

/// Prints the closing lines.
pub fn summary(opts: &Options, d: &mut Deps, path: &std::path::Path, mcp_ok: bool) {
    if opts.print_plan {
        let _ = writeln!(
            d.out,
            "init: plan done. Run kifune init without --print-plan to apply it."
        );
        return;
    }
    let head = if mcp_ok {
        "done"
    } else {
        "done with errors. See the failed lines above"
    };
    let _ = writeln!(
        d.out,
        "init: {head}. Config: {}. Key store: {}.",
        path.display(),
        d.store.kind()
    );
    let _ = writeln!(d.out, "Next: kifune doctor");
}
