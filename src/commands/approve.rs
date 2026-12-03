//! `kifune approve <owner/repo|owner> [--ttl 30m]`: let one repo, or every
//! repo, of an explicit owner run on boat for a limited time.
//!
//! The command talks to the controlling terminal itself: `/dev/tty` on
//! Unix, `CONIN$` and `CONOUT$` on Windows. It never reads stdin, so a
//! pipe cannot answer it. With no terminal it refuses. The user must type
//! the repo name, or the owner name for an owner grant, to confirm. There
//! is no flag that skips the question.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, IsTerminal, Write};

use crate::config::{self, Config};
use crate::error::{Error, Result};
use crate::events::utc_offset_minutes;
use crate::grant::{self, DEFAULT_TTL_SECS, Grant, NOTICE_TTL_SECS};
use crate::guard;
use crate::owners;
use crate::state::Store;

/// A terminal that asks one question and returns the typed line.
pub trait Terminal {
    fn ask(&mut self, prompt: &str) -> Result<String>;
}

/// The controlling terminal of the process.
pub struct Tty {
    input: BufReader<File>,
    output: File,
}

impl Tty {
    /// Opens the controlling terminal. It fails when the process has none,
    /// for example in CI without a console. It also fails when stdin is not
    /// a terminal. An agent shell on Windows often has a hidden console, so
    /// `CONIN$` opens there, and the command would wait for input that
    /// nobody types. The answer still comes from the terminal, never stdin.
    pub fn open() -> Result<Tty> {
        if !std::io::stdin().is_terminal() {
            return Err(no_terminal());
        }
        check_console()?;
        let (input, output) = open_terminal().map_err(|_| no_terminal())?;
        Ok(Tty {
            input: BufReader::new(input),
            output,
        })
    }
}

#[cfg(unix)]
fn check_console() -> Result<()> {
    Ok(())
}

/// On Windows, `is_terminal` is also true for the msys pty pipe of mintty
/// (Git Bash). There `CONIN$` is a hidden console that the user cannot
/// type into, so the command would hang. Only a real console passes:
/// `GetConsoleMode` fails on any pipe.
#[cfg(windows)]
fn check_console() -> Result<()> {
    if crate::console::stdin_is_console() {
        return Ok(());
    }
    Err(Error::Guard(
        "kifune approve needs a Windows console. Git Bash (mintty) is not one. Run it in PowerShell or Windows Terminal"
            .into(),
    ))
}

#[cfg(unix)]
fn open_terminal() -> std::io::Result<(File, File)> {
    let tty = OpenOptions::new().read(true).write(true).open("/dev/tty")?;
    let out = tty.try_clone()?;
    Ok((tty, out))
}

#[cfg(windows)]
fn open_terminal() -> std::io::Result<(File, File)> {
    let input = OpenOptions::new().read(true).write(true).open("CONIN$")?;
    let output = OpenOptions::new().read(true).write(true).open("CONOUT$")?;
    Ok((input, output))
}

impl Terminal for Tty {
    fn ask(&mut self, prompt: &str) -> Result<String> {
        self.output.write_all(prompt.as_bytes())?;
        self.output.flush()?;
        let mut line = String::new();
        if self.input.read_line(&mut line)? == 0 {
            return Err(no_terminal());
        }
        Ok(line.trim().to_string())
    }
}

fn no_terminal() -> Error {
    Error::Guard(
        "kifune approve needs an interactive terminal. Run it yourself in a terminal, not through an agent or a pipe"
            .into(),
    )
}

/// Returns the exact TTL as `2 d 1 h 59 min 30 s`, leaving out zero parts.
/// A rounded value would show `--ttl 119s` as 1 min.
pub fn duration(secs: u64) -> String {
    let parts = [
        (secs / 86_400, "d"),
        (secs % 86_400 / 3600, "h"),
        (secs % 3600 / 60, "min"),
        (secs % 60, "s"),
    ];
    let shown: Vec<String> = parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n} {unit}"))
        .collect();
    if shown.is_empty() {
        "0 s".into()
    } else {
        shown.join(" ")
    }
}

/// Returns the process exit code on success.
pub fn run(target: &str, ttl: Option<&str>) -> Result<i32> {
    let cfg = config::load()?;
    let ttl_secs = ttl.map_or(Ok(DEFAULT_TTL_SECS), grant::parse_ttl)?;
    let store = Store::open(&config::data_dir()?);
    let mut tty = Tty::open()?;
    let now = grant::now()?;
    let g = approve_with(&mut tty, &store, &cfg, target, ttl_secs, now)?;
    println!(
        "approved {} for {} (grant {})",
        scope_text(&g),
        duration(ttl_secs),
        g.id
    );
    for line in notice_lines(&g, utc_offset_minutes(g.expires_at)) {
        println!("{line}");
    }
    Ok(0)
}

/// Returns the scope of a grant as the user reads it: the repo, or every
/// repo of the owner.
pub fn scope_text(g: &Grant) -> String {
    if g.is_owner_grant() {
        format!("every repo of {}", g.repo)
    } else {
        g.repo.clone()
    }
}

/// Returns unix time `at` as a local date and time with its UTC offset,
/// such as `2026-12-10 14:30 +08:00`. The offset shows, because the OS
/// gives the current offset, and a daylight saving change before the
/// expiry can move the local hour.
pub fn local_time(at: u64, offset_min: i32) -> String {
    let t = i64::try_from(at).unwrap_or(i64::MAX - 86_400) + i64::from(offset_min) * 60;
    let day = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let sign = if offset_min < 0 { '-' } else { '+' };
    let off = offset_min.unsigned_abs();
    format!(
        "{} {:02}:{:02} {sign}{:02}:{:02}",
        crate::stats::calendar::date_text(day),
        secs / 3600,
        secs % 3600 / 60,
        off / 60,
        off % 60
    )
}

/// Returns the notice for a grant longer than `NOTICE_TTL_SECS` or an
/// owner grant: its scope, its local expiry and the revoke command. The
/// command names the grant id, because an owner name of 16 hex characters
/// reads as an id. Any other grant gets no notice.
pub fn notice_lines(g: &Grant, offset_min: i32) -> Vec<String> {
    let ttl = g.expires_at.saturating_sub(g.created_at);
    if ttl <= NOTICE_TTL_SECS && !g.is_owner_grant() {
        return Vec::new();
    }
    vec![
        format!("  scope:   {}", scope_text(g)),
        format!("  expires: {}", local_time(g.expires_at, offset_min)),
        format!("  revoke:  kifune approve --revoke {}", g.id),
    ]
}

/// `kifune approve --list`: prints each live grant. It needs no terminal
/// and no config, because it changes nothing.
pub fn run_list() -> Result<i32> {
    let store = Store::open(&config::data_dir()?);
    let grants = grant::load(&store)?;
    let now = grant::now()?;
    for line in list_lines(&grants, now, utc_offset_minutes(now)) {
        println!("{line}");
    }
    Ok(0)
}

/// Returns one line per live grant: scope, grant id, local expiry and time
/// left. A grant holds no reason, so no line can show one.
pub fn list_lines(grants: &grant::Grants, now: u64, offset_min: i32) -> Vec<String> {
    let live = grant::list_live(grants, now);
    if live.is_empty() {
        return vec!["no live approval grants".into()];
    }
    live.iter()
        .map(|g| {
            let scope = if g.is_owner_grant() {
                format!("owner {} (every repo)", g.repo)
            } else {
                format!("repo {}", g.repo)
            };
            format!(
                "{scope}  grant {}  expires {}  {} left",
                g.id,
                local_time(g.expires_at, offset_min),
                duration(g.expires_at - now)
            )
        })
        .collect()
}

/// `kifune approve --revoke <target>`: removes the matching grants. It
/// needs no terminal, because it only takes access away.
pub fn run_revoke(target: &str) -> Result<i32> {
    let target = grant::parse_revoke(target)?;
    let store = Store::open(&config::data_dir()?);
    let now = grant::now()?;
    let removed = grant::revoke(&store, &target, now)?;
    let noun = if removed.len() == 1 {
        "grant"
    } else {
        "grants"
    };
    println!("revoked {} {noun}", removed.len());
    if let Some(note) = still_covered_note(&grant::load(&store)?, &target, now) {
        println!("{note}");
    }
    Ok(0)
}

/// Returns a note when a revoke leaves live grants that still cover its
/// target, so the user does not think the target is now closed. A repo
/// revoke can leave an owner grant. An owner revoke can leave repo grants
/// of that owner.
pub fn still_covered_note(
    grants: &grant::Grants,
    target: &grant::Revoke,
    now: u64,
) -> Option<String> {
    match target {
        grant::Revoke::Repo(slug) => {
            let repo = guard::parse(slug).ok()?;
            let g = grant::live(grants, &repo, now)?;
            Some(format!(
                "note: the owner grant {} still covers {slug}. Run kifune approve --revoke {} to end it",
                g.id, g.id
            ))
        }
        grant::Revoke::Owner(owner) => {
            let prefix = format!("{owner}/");
            let left: Vec<&str> = grant::list_live(grants, now)
                .into_iter()
                .filter(|g| g.repo.starts_with(&prefix))
                .map(|g| g.repo.as_str())
                .collect();
            if left.is_empty() {
                return None;
            }
            Some(format!(
                "note: repo grants of {owner} stay live: {}. Revoke each with kifune approve --revoke <owner/repo>",
                left.join(", ")
            ))
        }
        _ => None,
    }
}

/// `kifune approve --owners`: confirms each owner that left
/// `explicit_owners` since the last confirm. With no such owner it records
/// the list and needs no terminal, because that only takes access away.
pub fn run_owners() -> Result<i32> {
    let cfg = config::load()?;
    let store = Store::open(&config::data_dir()?);
    if owners::removed(&store, &cfg)?.is_empty() {
        owners::confirm(&store, &cfg, &[])?;
        println!("no owner left explicit_owners, so there is nothing to confirm");
        return Ok(0);
    }
    let mut tty = Tty::open()?;
    let (confirmed, revoked) = confirm_owners_with(&mut tty, &store, &cfg)?;
    println!("{}", confirmed_line(&confirmed));
    let noun = if revoked == 1 { "grant" } else { "grants" };
    println!("revoked {revoked} {noun} of the confirmed owners");
    Ok(0)
}

/// The success line of `kifune approve --owners`. The verb agrees with
/// the number of owners.
pub fn confirmed_line(owners: &[String]) -> String {
    let verb = if owners.len() == 1 { "needs" } else { "need" };
    format!(
        "confirmed: {} no longer {verb} an approval",
        owners.join(", ")
    )
}

/// Asks the user to type the name of each owner that left
/// `explicit_owners`, then deletes every grant of each confirmed owner and
/// updates the record. Without the delete, an agent could add the owner
/// back with `--config-set` and reuse an old grant. One wrong answer
/// cancels the whole confirm and keeps the record and the grants. It
/// returns the confirmed owners and the number of deleted grants.
pub fn confirm_owners_with(
    term: &mut dyn Terminal,
    store: &Store,
    cfg: &Config,
) -> Result<(Vec<String>, usize)> {
    let removed = owners::removed(store, cfg)?;
    for owner in &removed {
        let prompt = format!(
            "Owner {owner} left explicit_owners. Agents can then run its repos with no reason and no grant, if allowed_owners has it.\n\
             Type the owner name ({owner}) to confirm: "
        );
        let answer = term.ask(&prompt)?;
        if !answer.eq_ignore_ascii_case(owner) {
            return Err(Error::Guard(
                "confirm cancelled: the typed name does not match. Nothing changed".into(),
            ));
        }
    }
    // The grant delete runs first. It only takes access away, so a failed
    // record write after it is safe. If the delete fails, the owner stays
    // in the record, and the next `--owners` asks again and retries it.
    let revoked = grant::revoke_owners(store, &removed, grant::now()?)?;
    owners::confirm(store, cfg, &removed)?;
    Ok((removed, revoked.len()))
}

/// Checks the target, asks the user to type its name, and saves the
/// grant. A target with a `/` is one repo. A bare name is an owner, and
/// the grant covers every repo of it. Only an owner in `explicit_owners`
/// takes a grant.
pub fn approve_with(
    term: &mut dyn Terminal,
    store: &Store,
    cfg: &Config,
    target: &str,
    ttl_secs: u64,
    now: u64,
) -> Result<Grant> {
    let target = target.trim();
    if guard::is_valid_name(target) {
        return approve_owner_with(term, store, cfg, target, ttl_secs, now);
    }
    let parsed = guard::parse(target)?;
    require_explicit(cfg, &parsed.owner)?;
    let slug = parsed.slug();
    let prompt = format!(
        "Allow agents to run {slug} on boat for {}, any number of times.\n\
         Type the repo name ({slug}) to approve: ",
        duration(ttl_secs)
    );
    confirm(term, &prompt, &slug)?;
    grant::add(store, &parsed, now, ttl_secs)
}

fn approve_owner_with(
    term: &mut dyn Terminal,
    store: &Store,
    cfg: &Config,
    owner: &str,
    ttl_secs: u64,
    now: u64,
) -> Result<Grant> {
    require_explicit(cfg, owner)?;
    let prompt = format!(
        "Allow agents to run EVERY repo of {owner} on boat for {}, any number of times.\n\
         Type the owner name ({owner}) to approve: ",
        duration(ttl_secs)
    );
    confirm(term, &prompt, owner)?;
    grant::add_owner(store, owner, now, ttl_secs)
}

fn require_explicit(cfg: &Config, owner: &str) -> Result<()> {
    let explicit = cfg
        .explicit_owners
        .iter()
        .any(|e| e.owner.eq_ignore_ascii_case(owner));
    if explicit {
        return Ok(());
    }
    Err(Error::Guard(format!(
        "repo owner {owner:?} is not in explicit_owners, so it needs no approval"
    )))
}

fn confirm(term: &mut dyn Terminal, prompt: &str, want: &str) -> Result<()> {
    let answer = term.ask(prompt)?;
    if answer.eq_ignore_ascii_case(want) {
        return Ok(());
    }
    Err(Error::Guard(
        "approval cancelled: the typed name does not match".into(),
    ))
}
