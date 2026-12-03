//! Approval grants for explicit owners.
//!
//! A repo of an owner in `explicit_owners` runs only while a live grant
//! for that repo, or for its whole owner, exists. The user makes a grant
//! with `kifune approve` at a real terminal. A repo grant binds to one
//! repo. An owner grant (#95) covers every repo of one explicit owner.
//! Both allow many uses and expire after their TTL. `up` and `boat_up`
//! refuse without one.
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

/// The longest TTL that `--ttl` accepts: 30 days (#95). A team that runs
/// suites for an explicit owner over several days asked for it. A grant
/// over `NOTICE_TTL_SECS` prints its expiry and the revoke command, so the
/// user sees how long it lasts.
pub const MAX_TTL_SECS: u64 = 30 * DAY_SECS;

/// A grant longer than this, or any owner grant, prints a notice with its
/// scope, its expiry and the revoke command: 8 hours, one working day.
pub const NOTICE_TTL_SECS: u64 = 8 * 3600;

const DAY_SECS: u64 = 24 * 3600;

const SCHEMA_VERSION: u32 = 1;

/// One approval. Times are unix seconds. `repo` is `owner/name` for a repo
/// grant, or `owner` alone for an owner grant, in lower case, because
/// GitHub names ignore case. The field keeps its old name, so a
/// `grants.json` from an older kifune still reads. An older kifune reads an
/// owner grant as a repo grant that matches no repo, so it never counts
/// there.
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

impl Grant {
    /// True when the grant covers every repo of one owner.
    pub fn is_owner_grant(&self) -> bool {
        !self.repo.contains('/')
    }

    /// True when the grant covers `repo`: the same repo, or the same owner
    /// for an owner grant. The owner must match exactly, so a grant for
    /// `example-org` never covers `example-org2/x`.
    pub fn covers(&self, repo: &RepoRef) -> bool {
        if self.is_owner_grant() {
            self.repo.eq_ignore_ascii_case(&repo.owner)
        } else {
            self.repo == key(repo)
        }
    }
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
/// longest when there are several. A repo grant and an owner grant both
/// count. A grant made in the future, or one that lasts longer than
/// `MAX_TTL_SECS`, never counts. The caller checks that the owner is an
/// explicit owner: `authorize` reaches this only for one.
pub fn live<'a>(grants: &'a Grants, repo: &RepoRef, now: u64) -> Option<&'a Grant> {
    grants
        .grants
        .iter()
        .filter(|g| g.covers(repo) && is_live(g, now))
        .max_by_key(|g| g.expires_at)
}

/// True when `g` counts at `now`: sane and not expired. `live` and
/// `list_live` share it. `--list` reads no config, so it can also show an
/// owner grant for an owner that left `explicit_owners`. `up` refuses such
/// an owner at the guard.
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
    insert(store, key(repo), now, ttl_secs)
}

/// Adds an owner grant that covers every repo of `owner` and expires
/// `ttl_secs` after `now`. The caller checks that the owner is a valid
/// name in `explicit_owners`.
pub fn add_owner(store: &Store, owner: &str, now: u64, ttl_secs: u64) -> Result<Grant> {
    if !guard::is_valid_name(owner) {
        return Err(Error::Guard(format!("invalid owner name {owner:?}")));
    }
    insert(store, owner.to_ascii_lowercase(), now, ttl_secs)
}

fn insert(store: &Store, scope: String, now: u64, ttl_secs: u64) -> Result<Grant> {
    let grant = Grant {
        id: new_id()?,
        repo: scope,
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
    /// Every grant for one repo, as a lower case `owner/name`. An owner
    /// grant for its owner stays.
    Repo(String),
    /// Every owner grant for one owner, in lower case. Repo grants of the
    /// owner stay.
    Owner(String),
    /// The grant with this id, in lower case.
    Id(String),
}

/// Parses a revoke target: `all`, an `owner/repo`, a grant id of 16 hex
/// characters, or an owner name. Case does not matter. `all` and a 16 hex
/// value win over an owner of the same name. For such an owner, revoke the
/// grant by its id.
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
    if guard::is_valid_name(s) {
        return Ok(Revoke::Owner(s.to_ascii_lowercase()));
    }
    Err(revoke_usage())
}

fn revoke_usage() -> Error {
    Error::Usage(
        "--revoke takes <owner/repo>, <owner>, a grant id from kifune approve --list, or all"
            .into(),
    )
}

fn matches(g: &Grant, target: &Revoke) -> bool {
    match target {
        Revoke::All => true,
        Revoke::Repo(repo) => &g.repo == repo,
        Revoke::Owner(owner) => g.is_owner_grant() && &g.repo == owner,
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

/// Removes every grant of each owner in `owners`: the owner grant and each
/// repo grant of that owner, live or not. The match ignores case. It
/// returns the removed grants. `kifune approve --owners` calls it, so an
/// owner that an agent adds back later cannot reuse an old grant. The same
/// write drops every expired grant.
pub fn revoke_owners(store: &Store, owners: &[String], now: u64) -> Result<Vec<Grant>> {
    state::with_lock(&store.lock_path(), || {
        let old = load(store)?;
        let (removed, kept): (Vec<Grant>, Vec<Grant>) = old.grants.into_iter().partition(|g| {
            let owner = g.repo.split('/').next().unwrap_or_default();
            owners.iter().any(|o| o.eq_ignore_ascii_case(owner))
        });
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
        "repo {slug:?} has no live approval. Ask the user to run `kifune approve {slug}`, or `kifune approve {}` for every repo of the owner, in their own terminal, then try again",
        slug.split('/').next().unwrap_or_default()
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

/// Parses a TTL such as `30m`, `2h`, `7d` or `90s` to seconds. The range
/// is 1 minute to `MAX_TTL_SECS`.
pub fn parse_ttl(s: &str) -> Result<u64> {
    let bad = || {
        Error::Usage(format!(
            "--ttl takes a number with s, m, h or d, from 1m to {}d, such as 30m or 7d",
            MAX_TTL_SECS / DAY_SECS
        ))
    };
    let s = s.trim();
    let unit = match s.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 3600,
        Some('d') => DAY_SECS,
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
        assert_eq!(parse_ttl("9h").unwrap(), 9 * 3600);
        assert_eq!(parse_ttl("7d").unwrap(), 7 * 86_400);
        assert_eq!(parse_ttl("30d").unwrap(), MAX_TTL_SECS);
        assert_eq!(parse_ttl("720h").unwrap(), MAX_TTL_SECS);
        assert_eq!(parse_ttl("43200m").unwrap(), MAX_TTL_SECS);
        assert_eq!(MAX_TTL_SECS, 30 * 86_400);
        let msg = parse_ttl("31d").unwrap_err().to_string();
        assert!(msg.contains("from 1m to 30d"), "{msg}");
        for bad in [
            "",
            "m",
            "d",
            "30",
            "59s",
            "31d",
            "721h",
            "43201m",
            "0d",
            "1.5d",
            "99999999999999999999d",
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

    #[test]
    fn a_stored_grant_over_30_days_never_counts() {
        let r = repo("example-org/sample-repo");
        let now = 10_000;
        let day = 86_400;
        assert!(live(&grant(now - 10, now - 10 + 30 * day), &r, now).is_some());
        assert!(live(&grant(now - 10, now - 9 + 30 * day), &r, now).is_none());
        assert!(live(&grant(now - 10, now + 365 * day), &r, now).is_none());
        let mut owner = grant(now - 10, now - 9 + 30 * day);
        owner.grants[0].repo = "example-org".into();
        assert!(live(&owner, &r, now).is_none());
    }

    #[test]
    fn an_owner_grant_covers_only_its_own_repos() {
        let store = temp_store("owner");
        let g = add_owner(&store, "Example-Org", 1000, 1800).unwrap();
        assert_eq!(g.repo, "example-org");
        assert!(g.is_owner_grant());
        let all = load(&store).unwrap();
        assert_eq!(live(&all, &repo("example-org/sample-repo"), 1500), Some(&g));
        assert_eq!(live(&all, &repo("EXAMPLE-ORG/other-repo"), 1500), Some(&g));
        assert_eq!(live(&all, &repo("example-org2/sample-repo"), 1500), None);
        assert_eq!(live(&all, &repo("other-org/sample-repo"), 1500), None);
        assert_eq!(live(&all, &repo("example-org/sample-repo"), 2800), None);
        assert!(add_owner(&store, "bad owner", 1000, 1800).is_err());
        assert!(add_owner(&store, "a/b", 1000, 1800).is_err());
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn an_old_grants_file_still_reads_and_its_grant_counts() {
        let store = temp_store("old");
        let old = r#"{"version":1,"grants":[{"id":"00112233aabbccdd","repo":"example-org/sample-repo","created_at":1000,"expires_at":2800}]}"#;
        fs::write(path(&store), old).unwrap();
        let all = load(&store).unwrap();
        let g = live(&all, &repo("example-org/sample-repo"), 1500).unwrap();
        assert_eq!(g.id, "00112233aabbccdd");
        assert!(!g.is_owner_grant());
        assert_eq!(live(&all, &repo("example-org/other-repo"), 1500), None);
        let _ = fs::remove_dir_all(store.dir());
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
