//! `kifune self-update`: replace this exe with the newest release.
//!
//! The steps: read the latest GitHub release, pick the asset for this OS
//! and CPU, download it and its `.sha256` file, check the SHA-256, unpack
//! the exe into memory, write it next to this exe, run it once with
//! `--version`, then swap it in (see `replace`). Any failure before the
//! swap leaves the installed exe as it was.
//!
//! Task T8 of `docs/specs/todo/kifune-selfserve-spec.md` compared this
//! native path with a run of the dist installer script. The installers of
//! dist 0.34 check no checksum, install to `$CARGO_HOME/bin` and not to the
//! path of this exe, and cannot replace a running exe on Windows. The
//! native path adds no crate, because ureq already links ring and flate2.

use std::io::Write;
use std::path::Path;

use crate::error::{Error, Result};
use crate::t3::version;

pub mod archive;
pub mod release;
pub mod replace;

use release::{ENV_UPDATE_BASE, Http, Release};

/// The parsed `kifune self-update` flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Only report whether a newer release exists.
    pub check: bool,
}

/// Deletes the exe that an earlier update renamed. `main` calls it at each
/// start. It runs only on Windows, and it never prints.
pub fn cleanup_old() {
    if cfg!(windows)
        && let Ok(exe) = std::env::current_exe()
    {
        replace::cleanup_old_next_to(&exe);
    }
}

/// Runs `self-update` for this exe and returns the exit code.
pub fn run(opts: Options) -> Result<i32> {
    let base = std::env::var(ENV_UPDATE_BASE)
        .ok()
        .filter(|b| !b.trim().is_empty());
    let mut out = std::io::stdout();
    if let Some(b) = &base {
        line(&mut out, "source", &format!("{b} (from {ENV_UPDATE_BASE})"));
    }
    let base = base.unwrap_or_else(release::default_base);
    let exe = std::env::current_exe()?;
    run_with(opts, &base, &exe, env!("CARGO_PKG_VERSION"), &mut out)
}

fn line(out: &mut dyn Write, step: &str, status: &str) {
    let _ = writeln!(out, "self-update: {step}: {status}");
}

/// Runs `self-update` against the release API at `base` for the exe at
/// `exe`, which reports version `current`.
pub fn run_with(
    opts: Options,
    base: &str,
    exe: &Path,
    current: &str,
    out: &mut dyn Write,
) -> Result<i32> {
    let asset = release::asset_name().ok_or_else(|| {
        Error::Config(format!(
            "self-update: no release exists for {} {}. Build kifune from source",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    })?;
    let current_v = version::parse(current)
        .ok_or_else(|| Error::Config(format!("self-update: {current:?} is not a version")))?;
    let http = Http::new();
    let latest = http.latest(base)?;
    let latest_text = latest.tag.trim_start_matches('v').to_string();
    if !release::is_newer(&latest.version, &current_v) {
        let what = format!("kifune {current} is up to date (latest release {latest_text})");
        line(out, "check", &what);
        return Ok(0);
    }
    if opts.check {
        let what = format!(
            "kifune {latest_text} is available (this is {current}). Run: kifune self-update"
        );
        line(out, "check", &what);
        return Ok(0);
    }
    line(
        out,
        "check",
        &format!("updating {current} to {latest_text}"),
    );
    let bytes = fetch_exe(&http, &latest, asset, out)?;
    install(exe, &bytes, out)?;
    Ok(0)
}

/// Downloads, checks and unpacks the exe of `asset`.
fn fetch_exe(http: &Http, latest: &Release, asset: &str, out: &mut dyn Write) -> Result<Vec<u8>> {
    let sha_name = format!("{asset}.sha256");
    let want = release::parse_sha256(&http.sha256_file(latest.url_of(&sha_name)?)?, asset)?;
    let archive = http.archive(latest.url_of(asset)?)?;
    line(
        out,
        "download",
        &format!("{asset} ({} bytes)", archive.len()),
    );
    release::verify(&archive, &want, asset)?;
    line(out, "verify", &format!("SHA-256 {want} matches"));
    let exe_name = if asset.ends_with(".zip") {
        "kifune.exe"
    } else {
        "kifune"
    };
    if asset.ends_with(".zip") {
        archive::from_zip(&archive, exe_name)
    } else {
        archive::from_tar_gz(&archive, exe_name)
    }
}

/// Stages the new exe, runs it once, and swaps it in.
fn install(exe: &Path, bytes: &[u8], out: &mut dyn Write) -> Result<()> {
    let staged = replace::stage(exe, bytes)?;
    if let Err(e) = replace::probe(&staged) {
        let _ = std::fs::remove_file(&staged);
        return Err(e);
    }
    match replace::swap(exe, &staged)? {
        Some(old) => line(
            out,
            "replace",
            &format!(
                "done ({}). The old exe moved to {}, and the next kifune start deletes it",
                exe.display(),
                old.display()
            ),
        ),
        None => line(out, "replace", &format!("done ({})", exe.display())),
    }
    Ok(())
}
