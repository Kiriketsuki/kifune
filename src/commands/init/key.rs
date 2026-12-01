//! The boat key steps of `init`: import a v1 key file, then reuse, store or
//! mint the key.

use super::{Deps, Flow, Options, at, line, stop};
use crate::boatcli::{self, BoatCli, BoatEnv};
use crate::config;
use crate::error::Error;
use crate::secrets::BOAT_API_KEY;

/// Imports the v1 `api-key` file into the secret store when the store holds
/// no key. It leaves the file in place and says that it can go. It returns
/// the imported key, so a plan run can go on as if the import happened.
pub fn legacy_import(opts: &Options, d: &mut Deps) -> Flow<Option<String>> {
    const STEP: &str = "legacy key";
    let Some(dir) = d.legacy_dir.clone() else {
        line(d.out, STEP, "skipped (no legacy dir)");
        return Ok(None);
    };
    let path = config::legacy_key_path(&dir);
    let Some(key) = config::legacy_key_file(&dir).map_err(at(STEP))? else {
        line(d.out, STEP, "skipped (no legacy key file)");
        return Ok(None);
    };
    if d.env_key.is_some() {
        let why = format!("skipped ({} wins)", d.env_key_source);
        line(d.out, STEP, &why);
        return Ok(None);
    }
    if d.store.get(BOAT_API_KEY).map_err(at(STEP))?.is_some() {
        let why = format!(
            "skipped (the store already holds a key. You can delete {})",
            path.display()
        );
        line(d.out, STEP, &why);
        return Ok(None);
    }
    let kind = d.store.kind();
    if opts.print_plan {
        let what = format!("would import {} into the {kind} store", path.display());
        line(d.out, STEP, &what);
        return Ok(Some(key));
    }
    d.store.set(BOAT_API_KEY, &key).map_err(at(STEP))?;
    let what = format!(
        "changed (imported {} into the {kind} store. You can delete that file now)",
        path.display()
    );
    line(d.out, STEP, &what);
    Ok(Some(key))
}

/// True for the boat answer to a bad key. A network error or a 5xx is not
/// one, so a short outage never mints a second key.
pub fn is_refused(e: &Error) -> bool {
    matches!(e, Error::Boat { status, .. } if *status == 401 || *status == 403)
}

/// Gets a working boat key into the store. Order: the env or stdin key,
/// then the stored key, then a new key from the boat CLI.
pub fn boat_key(
    opts: &Options,
    d: &mut Deps,
    api_base: &str,
    environment: &str,
    pending: Option<String>,
) -> Flow<()> {
    const STEP: &str = "boat key";
    if let Some(key) = d.env_key.clone() {
        let source = d.env_key_source;
        return store_given_key(opts, d, api_base, &key, source);
    }
    let stored = match pending {
        Some(k) => Some(k),
        None => d.store.get(BOAT_API_KEY).map_err(at(STEP))?,
    };
    if let Some(secret) = stored.as_deref().filter(|_| !opts.force_new_key) {
        match (d.verify_key)(api_base, secret) {
            Ok(()) => {
                line(d.out, STEP, "skipped (the stored key works)");
                return Ok(());
            }
            Err(e) if is_refused(&e) => {
                let _ = writeln!(
                    d.err,
                    "kifune init: boat refused the stored key. kifune mints a new one"
                );
            }
            Err(e) => {
                return Err(stop(
                    1,
                    STEP,
                    format!("cannot check the stored key: {e}. Try again later"),
                ));
            }
        }
    }
    if d.boat_cli.is_none() && !opts.non_interactive && !opts.print_plan {
        return prompt_key(opts, d, api_base);
    }
    mint(opts, d, environment, stored.as_deref())
}

/// The hidden prompt that plain `kifune init` shows when the boat CLI is
/// absent.
pub const KEY_PROMPT: &str = "Paste the boat API key and press Enter: ";

/// Where a key from the prompt came from, in the step lines.
const PROMPT_SOURCE: &str = "the prompt";

/// Asks for the boat key with no echo, then verifies and stores it. A
/// machine with no boat CLI, such as a remote one, uses this path.
fn prompt_key(opts: &Options, d: &mut Deps, api_base: &str) -> Flow<()> {
    const STEP: &str = "boat key";
    let key = d.prompt.secret(KEY_PROMPT).map_err(at(STEP))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(stop(1, STEP, "the prompt read an empty key"));
    }
    store_given_key(opts, d, api_base, key, PROMPT_SOURCE)
}

/// Verifies and stores a key that the user gave: from
/// `KIFUNE_BOAT_API_KEY`, stdin or the key prompt. A bad key stops the run
/// with exit code 1. It never falls back to the boat CLI and never asks
/// again.
fn store_given_key(
    opts: &Options,
    d: &mut Deps,
    api_base: &str,
    key: &str,
    source: &str,
) -> Flow<()> {
    const STEP: &str = "boat key";
    if let Err(e) = (d.verify_key)(api_base, key) {
        let message = if is_refused(&e) {
            format!("boat refused the key from {source}: {e}")
        } else {
            format!("cannot check the key from {source}: {e}")
        };
        return Err(stop(1, STEP, message));
    }
    let note = if opts.force_new_key {
        format!(". --force-new-key has no effect with {source}")
    } else {
        String::new()
    };
    let kind = d.store.kind();
    let status = if d.store.get(BOAT_API_KEY).map_err(at(STEP))?.as_deref() == Some(key) {
        format!("skipped (the {kind} store holds the key from {source}{note})")
    } else if opts.print_plan {
        format!("would store the key from {source} in the {kind} store{note}")
    } else {
        d.store.set(BOAT_API_KEY, key).map_err(at(STEP))?;
        format!("changed (stored the key from {source} in the {kind} store{note})")
    };
    line(d.out, STEP, &status);
    Ok(())
}

/// Mints a key with the boat CLI: sign in, set up the environment, create
/// the key, store it, and with `--force-new-key` revoke the old one.
fn mint(opts: &Options, d: &mut Deps, environment: &str, old_secret: Option<&str>) -> Flow<()> {
    const STEP: &str = "boat key";
    let Some(cli) = d.boat_cli else {
        return Err(stop(
            1,
            STEP,
            format!(
                "the boat CLI is not on PATH. Install it with: {}. Then run kifune init again, or set KIFUNE_BOAT_API_KEY",
                boatcli::install_line()
            ),
        ));
    };
    if !sign_in(opts, d, cli)? {
        let what = format!("would mint {} after boat login", key_name(d));
        line(d.out, STEP, &what);
        return Ok(());
    }
    let env_id = ensure_environment(opts, d, cli, environment)?;
    let old_id = match old_secret {
        Some(secret) => cli
            .list_keys()
            .map_err(at(STEP))?
            .into_iter()
            .find(|k| k.matches_secret(secret))
            .map(|k| k.id),
        None => None,
    };
    let name = key_name(d);
    let revoke = opts.force_new_key.then_some(old_id).flatten();
    if opts.print_plan {
        let mut what = format!(
            "would mint {name} (preset {}, ttl {}) for environment {environment}",
            boatcli::KEY_PRESET,
            boatcli::KEY_TTL
        );
        if let Some(id) = &revoke {
            what.push_str(&format!(", then revoke key {id}"));
        }
        line(d.out, STEP, &what);
        return Ok(());
    }
    let env_id = env_id.ok_or_else(|| stop(1, STEP, "the boat environment has no id"))?;
    let minted = cli.create_key(&name, &env_id).map_err(at(STEP))?;
    let id_text = minted.id.clone().unwrap_or_else(|| "unknown".to_string());
    d.store.set(BOAT_API_KEY, &minted.secret).map_err(|e| {
        stop(
            1,
            STEP,
            format!("{e}. Revoke the new key with: boat api-key revoke {id_text}"),
        )
    })?;
    let what = format!(
        "changed (minted {name}, id {id_text}, stored in the {} store)",
        d.store.kind()
    );
    line(d.out, STEP, &what);
    if opts.force_new_key {
        revoke_old(d, cli, revoke, minted.id.as_deref())?;
    }
    Ok(())
}

fn key_name(d: &Deps) -> String {
    boatcli::key_name_for(&d.hostname)
}

/// Revokes the replaced key after the new one is stored.
fn revoke_old(d: &mut Deps, cli: &dyn BoatCli, old: Option<String>, new: Option<&str>) -> Flow<()> {
    const STEP: &str = "old boat key";
    match old {
        Some(id) if Some(id.as_str()) != new => {
            cli.revoke_key(&id).map_err(at(STEP))?;
            line(d.out, STEP, &format!("changed (revoked {id})"));
        }
        _ => line(
            d.out,
            STEP,
            "skipped (no old key found in boat api-key list)",
        ),
    }
    Ok(())
}

/// Signs the boat CLI in. It returns false in a plan run that would need
/// a sign-in first.
fn sign_in(opts: &Options, d: &mut Deps, cli: &dyn BoatCli) -> Flow<bool> {
    const STEP: &str = "boat login";
    if cli.signed_in().map_err(at(STEP))? {
        line(d.out, STEP, "skipped (signed in)");
        return Ok(true);
    }
    if opts.print_plan {
        line(d.out, STEP, "would run boat login (opens the browser)");
        return Ok(false);
    }
    if opts.non_interactive {
        return Err(stop(
            1,
            STEP,
            "the boat CLI is not signed in. Run: boat login --wait. Then run kifune init again",
        ));
    }
    cli.login().map_err(at(STEP))?;
    if !cli.signed_in().map_err(at(STEP))? {
        return Err(stop(1, STEP, "the boat CLI is still not signed in"));
    }
    line(d.out, STEP, "changed (signed in)");
    Ok(true)
}

/// Creates or reuses the environment and makes its settings match. It
/// returns the id, or `None` in a plan run that would create it.
fn ensure_environment(
    opts: &Options,
    d: &mut Deps,
    cli: &dyn BoatCli,
    name: &str,
) -> Flow<Option<String>> {
    const STEP: &str = "boat environment";
    const WANTED: &str =
        "GitHub off, agent logins on, secrets off, boat credentials off, inbound boat-only";
    let find = |envs: Vec<BoatEnv>| envs.into_iter().find(|e| e.name == name);
    let found = find(cli.environments().map_err(at(STEP))?);
    let status = match &found {
        Some(env) if env.matches_wanted() => format!("skipped ({name} has the wanted settings)"),
        Some(_) if opts.print_plan => format!("would set {name}: {WANTED}"),
        Some(_) => {
            cli.configure_environment(name).map_err(at(STEP))?;
            format!("changed (set {name}: {WANTED})")
        }
        None if opts.print_plan => format!("would create {name}: {WANTED}"),
        None => {
            cli.create_environment(name).map_err(at(STEP))?;
            cli.configure_environment(name).map_err(at(STEP))?;
            format!("changed (created {name}: {WANTED})")
        }
    };
    line(d.out, STEP, &status);
    if found.is_none() && opts.print_plan {
        return Ok(None);
    }
    let env = match found {
        Some(env) => env,
        None => find(cli.environments().map_err(at(STEP))?)
            .ok_or_else(|| stop(1, STEP, format!("boat env list does not show {name}")))?,
    };
    Ok(Some(env.id))
}
