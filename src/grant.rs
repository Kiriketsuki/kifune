//! Approval grants for explicit owners.
//!
//! A repo of an owner in `explicit_owners` runs only while a live grant
//! for that repo exists. The user makes a grant with `kifune approve` at a
//! real terminal. A grant binds to one repo, allows many uses, and expires
//! after its TTL. `up` and `boat_up` refuse without one.
//!
//! The grants live in `grants.json` in the data dir. Every write holds the
//! state lock and replaces the file with a rename.
//!
//! The limit: an agent that runs as the same OS user can write this file
//! or drive a fake terminal. See SECURITY.md.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::guard::{self, Access, RepoRef};
use crate::state::{self, Store};

/// The grants file name in the data dir.
pub const GRANTS_FILE: &str = "grants.json";

/// The TTL of a grant when `--ttl` is not given: 30 minutes.
pub const DEFAULT_TTL_SECS: u64 = 30 * 60;

/// The longest TTL that `--ttl` accepts: 8 hours, one working day. A
/// longer grant is close to no control at all.
pub const MAX_TTL_SECS: u64 = 8 * 3600;

const SCHEMA_VERSION: u32 = 1;

/// One approval. Times are unix seconds. `repo` is `owner/name` in lower
/// case, because GitHub names ignore case.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub repo: String,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Grants {
    pub version: u32,
    pub grants: Vec<Grant>,
}

impl Default for Grants {
    fn default() -> Self {
        Grants {
            version: SCHEMA_VERSION,
            grants: Vec::new(),
        }
    }
}

/// Returns the path of `grants.json` next to `state.json`.
pub fn path(store: &Store) -> PathBuf {
    store.dir().join(GRANTS_FILE)
}

/// Reads the grants. A missing file gives none. A corrupt file is an
/// error, so a broken file never reads as a grant.
pub fn load(store: &Store) -> Result<Grants> {
    let p = path(store);
    match fs::read_to_string(&p) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| Error::Config(format!("{} is not valid: {e}", p.display()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Grants::default()),
        Err(e) => Err(e.into()),
    }
}

/// A grant made this far in the future still counts, because two clocks on
/// one machine can differ by a little. More than that is a forged or
/// broken grant.
pub const CLOCK_SLACK_SECS: u64 = 60;

/// Returns the current unix time in seconds. A clock that reads before
/// 1970 is an error, so a broken clock never makes an old grant live.
pub fn now() -> Result<u64> {
    std::time::UNIX_EPOCH
        .elapsed()
        .map(|d| d.as_secs())
        .map_err(|_| {
            Error::Config(
                "the system clock reads before 1970, so kifune cannot check an approval".into(),
            )
        })
}

/// Returns the grant that is live for `repo` at `now`, the one that lasts
/// longest when there are several. A grant made in the future, or one that
/// lasts longer than `MAX_TTL_SECS`, never counts.
pub fn live<'a>(grants: &'a Grants, repo: &RepoRef, now: u64) -> Option<&'a Grant> {
    let key = key(repo);
    grants
        .grants
        .iter()
        .filter(|g| g.repo == key && is_live(g, now))
        .max_by_key(|g| g.expires_at)
}

/// True when `g` counts at `now`: sane and not expired. `live` and
/// `list_live` share it, so `--list` shows exactly the grants that `up`
/// accepts.
pub fn is_live(g: &Grant, now: u64) -> bool {
    is_sane(g, now) && g.expires_at > now
}

/// Returns every grant that is live at `now`, sorted by repo and then by
/// expiry.
pub fn list_live(grants: &Grants, now: u64) -> Vec<&Grant> {
    let mut out: Vec<&Grant> = grants.grants.iter().filter(|g| is_live(g, now)).collect();
    out.sort_by(|a, b| (&a.repo, a.expires_at).cmp(&(&b.repo, b.expires_at)));
    out
}

/// True when `kifune approve` could have made the grant: made no later
/// than `now` plus the slack, and no longer than the TTL cap.
fn is_sane(g: &Grant, now: u64) -> bool {
    g.created_at <= now.saturating_add(CLOCK_SLACK_SECS)
        && g.expires_at >= g.created_at
        && g.expires_at - g.created_at <= MAX_TTL_SECS
}

/// Adds a grant for `repo` that expires `ttl_secs` after `now`. It drops
/// every expired grant in the same write.
pub fn add(store: &Store, repo: &RepoRef, now: u64, ttl_secs: u64) -> Result<Grant> {
    let grant = Grant {
        id: new_id()?,
        repo: key(repo),
        created_at: now,
        expires_at: now.saturating_add(ttl_secs),
    };
    state::with_lock(&store.lock_path(), || {
        let old = load(store)?;
        let next = Grants {
            version: old.version,
            grants: old
                .grants
                .into_iter()
                .filter(|g| g.expires_at > now)
                .chain(std::iter::once(grant.clone()))
                .collect(),
        };
        state::write_atomic_private(&path(store), &next)
    })?;
    Ok(grant)
}

/// The grants that `kifune approve --revoke` removes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Revoke {
    /// Every grant.
    All,
    /// Every grant for one repo, as a lower case `owner/name`.
    Repo(String),
    /// The grant with this id, in lower case.
    Id(String),
}

/// Parses a revoke target: `all`, an `owner/repo`, or a grant id of 16 hex
/// characters. Case does not matter.
pub fn parse_revoke(s: &str) -> Result<Revoke> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("all") {
        return Ok(Revoke::All);
    }
    if s.contains('/') {
        return guard::parse(s)
            .map(|r| Revoke::Repo(key(&r)))
            .map_err(|_| revoke_usage());
    }
    if s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Revoke::Id(s.to_ascii_lowercase()));
    }
    Err(revoke_usage())
}

fn revoke_usage() -> Error {
    Error::Usage(
        "--revoke takes <owner/repo>, a grant id from kifune approve --list, or all".into(),
    )
}

fn matches(g: &Grant, target: &Revoke) -> bool {
    match target {
        Revoke::All => true,
        Revoke::Repo(repo) => &g.repo == repo,
        Revoke::Id(id) => &g.id == id,
    }
}

/// Removes every grant that matches `target`, live or not, and returns
/// them. The same write drops every expired grant. It holds the state lock
/// and replaces the file with a rename. A corrupt file is an error and
/// stays as it is.
pub fn revoke(store: &Store, target: &Revoke, now: u64) -> Result<Vec<Grant>> {
    state::with_lock(&store.lock_path(), || {
        let old = load(store)?;
        let (removed, kept): (Vec<Grant>, Vec<Grant>) =
            old.grants.into_iter().partition(|g| matches(g, target));
        let next = Grants {
            version: old.version,
            grants: kept.into_iter().filter(|g| g.expires_at > now).collect(),
        };
        state::write_atomic_private(&path(store), &next)?;
        Ok(removed)
    })
}

/// The refusal for an explicit owner repo with no live grant. An agent
/// reads it, so it says that the user must run the command.
pub fn no_grant_refusal(slug: &str) -> String {
    format!(
        "repo {slug:?} has no live approval. Ask the user to run `kifune approve {slug}` in their own terminal, then try again"
    )
}

/// Checks the owner against the record of confirmed explicit owners (see
/// `crate::owners`), runs `guard::authorize`, then, for an explicit owner,
/// finds the live grant. It returns the access and the grant, or a guard error. It makes
/// no network call, so every entry point runs it before the first one.
pub fn authorize(
    r: &RepoRef,
    cfg: &Config,
    reason: Option<&str>,
    store: &Store,
    now: u64,
) -> Result<(Access, Option<Grant>)> {
    // The owner list check runs first: an owner moved out of
    // explicit_owners would pass the guard as an allowed owner.
    crate::owners::check(store, cfg, &r.owner)?;
    let access = guard::authorize(r, cfg, reason)?;
    if access == Access::Allowed {
        return Ok((access, None));
    }
    let grants = load(store)?;
    let grant = live(&grants, r, now)
        .cloned()
        .ok_or_else(|| Error::Guard(no_grant_refusal(&r.slug())))?;
    Ok((access, Some(grant)))
}

/// Parses a TTL such as `30m`, `2h` or `90s` to seconds. The range is
/// 1 minute to `MAX_TTL_SECS`.
pub fn parse_ttl(s: &str) -> Result<u64> {
    let bad = || {
        Error::Usage(format!(
            "--ttl takes a number with s, m or h, from 1m to {}h, such as 30m",
            MAX_TTL_SECS / 3600
        ))
    };
    let s = s.trim();
    let unit = match s.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 3600,
        _ => return Err(bad()),
    };
    let digits = &s[..s.len() - 1];
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let n: u64 = digits.parse().map_err(|_| bad())?;
    let secs = n.checked_mul(unit).ok_or_else(bad)?;
    if !(60..=MAX_TTL_SECS).contains(&secs) {
        return Err(bad());
    }
    Ok(secs)
}

fn key(repo: &RepoRef) -> String {
    repo.slug().to_ascii_lowercase()
}

/// Returns a random grant id: 16 lowercase hex characters.
fn new_id() -> Result<String> {
    let mut bytes = [0u8; 8];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Config("cannot read random bytes for the grant id".into()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(s: &str) -> RepoRef {
        guard::parse(s).unwrap()
    }

    fn temp_store(tag: &str) -> Store {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir =
            std::env::temp_dir().join(format!("kifune-grant-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Store::open(&dir)
    }

    #[test]
    fn ttl_parses_units_and_refuses_the_rest() {
        assert_eq!(parse_ttl("30m").unwrap(), 1800);
        assert_eq!(parse_ttl("2h").unwrap(), 7200);
        assert_eq!(parse_ttl("90s").unwrap(), 90);
        assert_eq!(parse_ttl("8h").unwrap(), MAX_TTL_SECS);
        for bad in [
            "",
            "m",
            "30",
            "59s",
            "9h",
            "-5m",
            "1.5h",
            "30 m",
            "99999999999999999999h",
        ] {
            assert!(parse_ttl(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_grant_binds_to_one_repo_and_expires() {
        let store = temp_store("bind");
        let g = add(&store, &repo("Example-Org/sample-repo"), 1000, 1800).unwrap();
        assert_eq!(g.repo, "example-org/sample-repo");
        assert_eq!(g.expires_at, 2800);
        let all = load(&store).unwrap();
        assert_eq!(live(&all, &repo("example-org/SAMPLE-repo"), 2799), Some(&g));
        assert_eq!(live(&all, &repo("example-org/sample-repo"), 2800), None);
        assert_eq!(live(&all, &repo("example-org/other-repo"), 1500), None);
        let _ = fs::remove_dir_all(store.dir());
    }

    fn grant(created_at: u64, expires_at: u64) -> Grants {
        Grants {
            version: 1,
            grants: vec![Grant {
                id: "00112233aabbccdd".into(),
                repo: "example-org/sample-repo".into(),
                created_at,
                expires_at,
            }],
        }
    }

    #[test]
    fn a_grant_from_the_future_or_too_long_never_counts() {
        let r = repo("example-org/sample-repo");
        let now = 10_000;
        assert!(live(&grant(now - 10, now + 100), &r, now).is_some());
        assert!(live(&grant(now + CLOCK_SLACK_SECS, now + 100), &r, now).is_some());
        assert!(live(&grant(now + CLOCK_SLACK_SECS + 1, now + 100), &r, now).is_none());
        assert!(live(&grant(now - 10, now - 10 + MAX_TTL_SECS), &r, now).is_some());
        assert!(live(&grant(now - 10, now - 9 + MAX_TTL_SECS), &r, now).is_none());
        assert!(live(&grant(now + 50, now + 40), &r, now).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_grants_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let store = temp_store("mode");
        add(&store, &repo("example-org/a"), 0, 100).unwrap();
        let mode = fs::metadata(path(&store)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn add_drops_expired_grants_and_keeps_live_ones() {
        let store = temp_store("prune");
        add(&store, &repo("example-org/a"), 0, 100).unwrap();
        let keep = add(&store, &repo("example-org/b"), 50, 1000).unwrap();
        let newest = add(&store, &repo("example-org/c"), 200, 100).unwrap();
        assert_eq!(load(&store).unwrap().grants, vec![keep, newest]);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn a_missing_file_has_no_grants_and_a_corrupt_one_is_an_error() {
        let store = temp_store("load");
        assert_eq!(load(&store).unwrap(), Grants::default());
        fs::write(path(&store), "not json").unwrap();
        assert!(load(&store).is_err());
        let _ = fs::remove_dir_all(store.dir());
    }
}
