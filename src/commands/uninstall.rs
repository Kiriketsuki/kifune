//! `kifune uninstall`: remove the kifune setup from this machine.
//!
//! The steps run in this order, and each prints one line
//! `uninstall: <step>: <status>`:
//! 1. Remove the `kifune` MCP entry from each client, but only when it
//!    starts this kifune. A foreign entry stays, and the line names it.
//! 2. Revoke the stored boat key with the boat CLI, when the CLI is on PATH
//!    and signed in. Otherwise print the manual command.
//!    The key comes from the secret store, the file fallback, or the v1
//!    `api-key` file.
//! 3. Delete the key from the secret store and from the file fallback.
//! 4. Delete the config dir, the data dir and the legacy `~/.kifune`.
//!
//! It never deletes the exe. The last line names it and the command that
//! removes it. A failed step does not stop the later steps, and the exit
//! code is then 1.

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use crate::boatcli::{BoatCli, ProcessBoatCli};
use crate::clients::{self, Entry, McpClient, same_entry};
use crate::config::{self, CONFIG_FILE};
use crate::error::{Result, redact};
use crate::events::{EVENTS_FILE, OLD_EVENTS_FILE};
use crate::grant::GRANTS_FILE;
use crate::owners::OWNERS_FILE;
use crate::paths::{self, Dirs, Os};
use crate::secrets::{BOAT_API_KEY, FileStore, SECRETS_DIR, SecretStore};
use crate::state::STATE_FILE;

/// The parsed `kifune uninstall` flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Skip the confirmation.
    pub yes: bool,
    /// Show what uninstall would do, and change nothing.
    pub print_plan: bool,
}

/// Every input of `run_with`. `run` builds the live ones, and tests pass
/// fakes.
pub struct Deps<'a> {
    pub dirs: Dirs,
    pub store: &'a dyn SecretStore,
    /// `None` when the boat CLI is not on PATH.
    pub boat_cli: Option<&'a dyn BoatCli>,
    pub clients: Vec<&'a dyn McpClient>,
    /// The kifune exe that the MCP entries must start.
    pub exe: PathBuf,
    /// Asks the confirmation. Only a run without `--yes` calls it.
    pub confirm: &'a mut dyn FnMut(&str) -> Result<bool>,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

/// The files that kifune writes into a dir that `KIFUNE_HOME` names. Only
/// these go, because that dir may hold other files.
const KNOWN_FILES: [&str; 9] = [
    CONFIG_FILE,
    STATE_FILE,
    GRANTS_FILE,
    OWNERS_FILE,
    EVENTS_FILE,
    OLD_EVENTS_FILE,
    "state.lock",
    "config.lock",
    "api-key",
];

/// The peer cache dir that `kifune stats` writes in the data dir.
const PEER_CACHE_DIR: &str = crate::commands::stats::peers::CACHE_DIR;

/// Runs `uninstall` with the live dependencies and returns the exit code.
pub fn run(opts: Options) -> Result<i32> {
    if !opts.yes && !opts.print_plan && !std::io::stdin().is_terminal() {
        eprintln!("kifune uninstall: no terminal for the confirmation. Use --yes in scripts");
        return Ok(2);
    }
    // The dirs come straight from the rules, so uninstall never runs the
    // legacy migration that `config::dirs` runs.
    let dirs = paths::resolve(Os::current(), &paths::process_env)?;
    let boat = ProcessBoatCli::discover();
    let live_clients = clients::live_clients();
    let mut confirm = |question: &str| -> Result<bool> {
        let mut err = std::io::stderr();
        write!(err, "{question} [y/N] ")?;
        err.flush()?;
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        Ok(matches!(
            answer.trim().to_ascii_lowercase().as_str(),
            "y" | "yes"
        ))
    };
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    let mut deps = Deps {
        store: config::secret_store(&dirs),
        dirs,
        boat_cli: boat.as_ref().map(|b| b as &dyn BoatCli),
        clients: live_clients
            .iter()
            .map(|c| c.as_ref() as &dyn McpClient)
            .collect(),
        exe: std::env::current_exe()?,
        confirm: &mut confirm,
        out: &mut out,
        err: &mut err,
    };
    Ok(run_with(opts, &mut deps))
}

fn line(out: &mut dyn Write, step: &str, status: &str) {
    // A closed stdout must not stop the cleanup half way.
    let _ = writeln!(out, "uninstall: {step}: {status}");
}

/// Runs `uninstall` on the given dependencies and returns the exit code.
pub fn run_with(opts: Options, d: &mut Deps) -> i32 {
    if opts.print_plan {
        let _ = writeln!(
            d.out,
            "uninstall: plan only. kifune changes nothing in this run."
        );
    } else if !opts.yes {
        let question = "Remove the kifune MCP entries, revoke and delete the boat key, and delete the kifune config and state?";
        match (d.confirm)(question) {
            Ok(true) => {}
            Ok(false) => {
                let _ = writeln!(d.err, "kifune uninstall: you said no. Nothing changed");
                return 2;
            }
            Err(e) => {
                let _ = writeln!(d.err, "kifune uninstall: {}", redact(&e.to_string()));
                return 2;
            }
        }
    }
    let dry = opts.print_plan;
    let mut ok = mcp(d, dry);
    let file_store = FileStore::new(d.dirs.config.join(SECRETS_DIR));
    ok &= revoke(d, &file_store, dry);
    ok &= forget_key(d, &file_store, dry);
    let peer_root = d.dirs.data.join(crate::commands::stats::paired::DIR);
    let sharing_removed = if !peer_root.is_dir() {
        true
    } else if dry {
        line(
            d.out,
            "stats listener",
            "would remove the login registration and pairing",
        );
        true
    } else {
        match crate::commands::stats::paired::uninstall(&peer_root) {
            Ok(()) => {
                line(
                    d.out,
                    "stats listener",
                    "changed (removed login registration and pairing)",
                );
                true
            }
            Err(e) => {
                line(
                    d.out,
                    "stats listener",
                    &format!("failed ({})", redact(&e.to_string())),
                );
                false
            }
        }
    };
    ok &= sharing_removed && remove_dirs(d, dry);
    let remove = if cfg!(windows) {
        format!("del \"{}\"", d.exe.display())
    } else {
        format!("rm '{}'", d.exe.display())
    };
    let what = format!("kept ({}). Remove it with: {remove}", d.exe.display());
    line(d.out, "binary", &what);
    let head = match (dry, ok) {
        (true, _) => "plan done. Run kifune uninstall without --print-plan to apply it",
        (false, true) => "done",
        (false, false) => "done with errors. See the failed lines above",
    };
    let _ = writeln!(d.out, "uninstall: {head}.");
    i32::from(!ok)
}

/// Removes the entry of each client that starts this kifune.
fn mcp(d: &mut Deps, dry: bool) -> bool {
    let want = Entry::kifune(&d.exe);
    let mut ok = true;
    for client in d.clients.clone() {
        let step = format!("mcp {}", client.name());
        let status = match mcp_one(client, &want, dry) {
            Ok(s) => s,
            Err(e) => {
                ok = false;
                format!("failed ({})", redact(&e.to_string()))
            }
        };
        line(d.out, &step, &status);
    }
    ok
}

fn mcp_one(client: &dyn McpClient, want: &Entry, dry: bool) -> Result<String> {
    if !client.detect() {
        return Ok("skipped (not found)".to_string());
    }
    let Some(have) = client.get()? else {
        return Ok("skipped (no kifune entry)".to_string());
    };
    if !same_entry(&have, want) {
        let manual = match client.name() {
            "claude" => "claude mcp remove kifune -s user",
            _ => "codex mcp remove kifune",
        };
        return Ok(format!(
            "skipped (the kifune entry starts {} {}, not this kifune. Remove it by hand if you want: {manual})",
            have.command,
            have.args.join(" ")
        ));
    }
    if dry {
        return Ok("would remove the kifune entry".to_string());
    }
    client.remove()?;
    Ok("changed (removed the kifune entry)".to_string())
}

/// The stored key: the secret store, the file fallback, then the v1
/// `api-key` file. The dir step deletes that file, so its key must be
/// revoked here too.
fn stored_key(d: &Deps, file_store: &FileStore) -> Result<Option<String>> {
    if let Some(k) = d.store.get(BOAT_API_KEY)? {
        return Ok(Some(k));
    }
    if let Some(k) = file_store.get(BOAT_API_KEY)? {
        return Ok(Some(k));
    }
    match config::legacy_key_dir(&d.dirs) {
        Some(dir) => config::legacy_key_file(&dir),
        None => Ok(None),
    }
}

/// The last four characters of a key, the part that boat also shows.
fn tail(secret: &str) -> String {
    let n = secret.chars().count();
    secret.chars().skip(n.saturating_sub(4)).collect()
}

/// Revokes the stored key with the boat CLI, or prints how to do it.
fn revoke(d: &mut Deps, file_store: &FileStore, dry: bool) -> bool {
    const STEP: &str = "boat key";
    let secret = match stored_key(d, file_store) {
        Ok(Some(s)) => s,
        Ok(None) => {
            line(d.out, STEP, "skipped (no stored key)");
            return true;
        }
        Err(e) => {
            line(d.out, STEP, &format!("failed ({})", redact(&e.to_string())));
            return false;
        }
    };
    let manual = format!(
        "boat api-key list, then boat api-key revoke <id> for the key that ends in {}",
        tail(&secret)
    );
    let Some(cli) = d.boat_cli else {
        let what = format!("skipped (the boat CLI is not on PATH). Revoke it by hand: {manual}");
        line(d.out, STEP, &what);
        return true;
    };
    match cli.signed_in() {
        Ok(true) => {}
        _ => {
            let what =
                format!("skipped (the boat CLI is not signed in). Run boat login, then {manual}");
            line(d.out, STEP, &what);
            return true;
        }
    }
    let found = match cli.list_keys() {
        Ok(keys) => keys.into_iter().find(|k| k.matches_secret(&secret)),
        Err(e) => {
            let what = format!(
                "failed ({}). Revoke it by hand: {manual}",
                redact(&e.to_string())
            );
            line(d.out, STEP, &what);
            return false;
        }
    };
    let Some(key) = found else {
        let what = "skipped (boat api-key list does not show the stored key. boat may have revoked it already)";
        line(d.out, STEP, what);
        return true;
    };
    if dry {
        line(
            d.out,
            STEP,
            &format!("would revoke {} ({})", key.id, key.name),
        );
        return true;
    }
    match cli.revoke_key(&key.id) {
        Ok(()) => {
            line(
                d.out,
                STEP,
                &format!("changed (revoked {} ({}))", key.id, key.name),
            );
            true
        }
        Err(e) => {
            let what = format!(
                "failed ({}). Revoke it by hand: boat api-key revoke {}",
                redact(&e.to_string()),
                key.id
            );
            line(d.out, STEP, &what);
            false
        }
    }
}

/// Deletes the key from the secret store and the file fallback.
fn forget_key(d: &mut Deps, file_store: &FileStore, dry: bool) -> bool {
    let mut ok = true;
    let stores: [(&str, &dyn SecretStore); 2] =
        [("secret store", d.store), ("key file", file_store)];
    for (step, store) in stores {
        let kind = store.kind();
        let status = match store.get(BOAT_API_KEY) {
            Ok(None) => format!("skipped (the {kind} store holds no key)"),
            Ok(Some(_)) if dry => format!("would delete {BOAT_API_KEY} from the {kind} store"),
            Ok(Some(_)) => match store.delete(BOAT_API_KEY) {
                Ok(()) => format!("changed (deleted {BOAT_API_KEY} from the {kind} store)"),
                Err(e) => {
                    ok = false;
                    format!("failed ({})", redact(&e.to_string()))
                }
            },
            Err(e) => {
                ok = false;
                format!("failed ({})", redact(&e.to_string()))
            }
        };
        line(d.out, step, &status);
        if d.store.kind() == "file" {
            // The secret store is the file fallback itself.
            break;
        }
    }
    ok
}

/// Deletes the config dir, the data dir and the legacy dir.
fn remove_dirs(d: &mut Deps, dry: bool) -> bool {
    let mut targets: Vec<(&str, PathBuf)> = vec![("config dir", d.dirs.config.clone())];
    if d.dirs.data != d.dirs.config {
        targets.push(("data dir", d.dirs.data.clone()));
    }
    if let Some(legacy) = &d.dirs.legacy {
        targets.push(("legacy dir", legacy.clone()));
    }
    let overridden = d.dirs.overridden;
    let mut ok = true;
    for (step, dir) in targets {
        let status = match remove_dir(&dir, overridden, dry) {
            Ok(s) => s,
            Err(e) => {
                ok = false;
                format!("failed ({e})")
            }
        };
        line(d.out, step, &status);
    }
    ok
}

/// True for a dir that kifune owns as a whole: its name is `kifune` or
/// `.kifune`, and `KIFUNE_HOME` did not pick it.
fn owned_whole(dir: &Path, overridden: bool) -> bool {
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    !overridden && matches!(name, "kifune" | ".kifune")
}

fn remove_dir(dir: &Path, overridden: bool, dry: bool) -> std::io::Result<String> {
    if !dir.exists() {
        return Ok(format!("skipped ({} does not exist)", dir.display()));
    }
    let whole = owned_whole(dir, overridden);
    if dry {
        return Ok(if whole {
            format!("would delete {}", dir.display())
        } else {
            format!("would delete the kifune files in {}", dir.display())
        });
    }
    if whole {
        std::fs::remove_dir_all(dir)?;
        return Ok(format!("changed (deleted {})", dir.display()));
    }
    for name in KNOWN_FILES {
        match std::fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    // The secrets dir and the peer cache of `kifune stats` are dirs that
    // only kifune writes.
    for sub in [SECRETS_DIR, PEER_CACHE_DIR] {
        let path = dir.join(sub);
        if path.exists() {
            std::fs::remove_dir_all(&path)?;
        }
    }
    // The dir goes only when nothing else is left in it.
    let left = std::fs::remove_dir(dir).is_err();
    Ok(if left {
        format!(
            "changed (deleted the kifune files in {}. Other files stay)",
            dir.display()
        )
    } else {
        format!("changed (deleted {})", dir.display())
    })
}
