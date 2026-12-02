//! The remote steps of `up` and `down`, run through `BoatApi`, `T3Cli` and
//! `GitHubToken`.
//!
//! `up` checks everything it can before `create`, so a refusal costs no
//! sandbox. After `create`, any failed step rolls back: unlink if linked,
//! then delete, then forget the state entry.

use std::cell::RefCell;
use std::io::Write;
use std::time::{Instant, UNIX_EPOCH};

use crate::boat::BoatApi;
use crate::config::Config;
use crate::error::{Error, Result};
use crate::events::{self, Body, Event, Job, Machine, Up};
use crate::github::GitHubToken;
use crate::guard::{self, RepoRef};
use crate::state::Store;
use crate::t3::T3Cli;

mod provision;
pub mod remote;
mod step;
mod teardown;
mod timing;

use step::{Secrets, wrap};
use timing::StepTimer;

pub use events::DownReason;
pub use step::MAX_DETAIL_CHARS;
pub use teardown::Why;

/// The longest git ref that `up` accepts.
const MAX_REF_LEN: usize = 200;

/// The JSON object that `kifune up` prints on success.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpOutcome {
    pub sandbox_id: String,
    pub environment_id: String,
    pub project_id: String,
    pub project_path: String,
    pub url: String,
}

/// The services that `up` calls.
pub struct Deps<'a> {
    pub boat: &'a dyn BoatApi,
    pub t3: &'a dyn T3Cli,
    pub gh: &'a dyn GitHubToken,
    pub store: &'a Store,
}

/// The refusal of `up` when the config holds no install id.
pub const NO_INSTALL_ID: &str = "install_id is not set in the config. Run: kifune init";

/// Runs `up` and prints one progress line per step on stderr. Each line
/// carries the seconds since the start, so a reader can time each step.
/// `explicit` is the reason for an owner in `explicit_owners`. `job` is
/// the work that the caller plans to run, for the stats log only.
pub fn up(
    deps: &Deps<'_>,
    cfg: &Config,
    repo: &RepoRef,
    git_ref: Option<&str>,
    explicit: Option<&str>,
    job: Option<&str>,
) -> Result<UpOutcome> {
    up_logged(
        deps,
        cfg,
        repo,
        git_ref,
        explicit,
        job,
        &mut std::io::stderr(),
    )
}

/// Writes `outcome` to `out` as one JSON line. When the write fails, the
/// caller never learns the sandbox id, so nobody can use or delete the
/// sandbox. This function then deletes the sandbox as a rollback and
/// returns the write error.
pub fn print_outcome(
    deps: &Deps<'_>,
    cfg: &Config,
    outcome: &UpOutcome,
    out: &mut dyn Write,
) -> Result<()> {
    let line = serde_json::to_string(outcome)?;
    let Err(e) = writeln!(out, "{line}").and_then(|()| out.flush()) else {
        return Ok(());
    };
    let why = Why {
        reason: DownReason::Rollback,
        install_id: &cfg.install_id,
        outcome: None,
    };
    if let Err(down) = down(deps.boat, deps.t3, deps.store, &outcome.sandbox_id, &why) {
        crate::stderr_line!(
            "kifune: cannot delete {} after the failed write: {}",
            outcome.sandbox_id,
            events::clean_text(&down.to_string())
        );
    }
    Err(Error::Io(e))
}

/// Runs `up` and writes the progress lines to `log`. A failed write does
/// not stop the run. A closed stderr, such as after `kifune up | head -3`,
/// must not skip the rollback of a failed step or end a good run.
pub fn up_logged(
    deps: &Deps<'_>,
    cfg: &Config,
    repo: &RepoRef,
    git_ref: Option<&str>,
    explicit: Option<&str>,
    job: Option<&str>,
    log: &mut dyn Write,
) -> Result<UpOutcome> {
    let start = Instant::now();
    let log = RefCell::new(log);
    let line = |what: &str| {
        let secs = start.elapsed().as_secs_f64();
        let _ = writeln!(log.borrow_mut(), "kifune: {what} ({secs:.1} s)");
    };
    let progress = |step: &str| line(&format!("{step}..."));
    let outcome = up_with_progress(deps, cfg, repo, git_ref, explicit, job, &progress)?;
    line("up done");
    Ok(outcome)
}

/// Runs `up` and calls `progress` with each step name as the step starts.
/// When the run ends, it appends one `up` line to the stats log with the
/// time of each step, or the step that failed. `explicit` is the reason
/// for an owner in `explicit_owners`. See `guard::authorize`.
///
/// The line also holds the job kind, the fixed-vocabulary job label and the
/// local machine state at the start. kifune never stores the raw `job`,
/// and it goes nowhere else: not into an error, a progress line or the
/// outcome.
pub fn up_with_progress(
    deps: &Deps<'_>,
    cfg: &Config,
    repo: &RepoRef,
    git_ref: Option<&str>,
    explicit: Option<&str>,
    job: Option<&str>,
    progress: &dyn Fn(&str),
) -> Result<UpOutcome> {
    let machine = Machine::sample();
    let job = job.and_then(Job::new);
    let timer = StepTimer::new(progress);
    let mark = |s: &str| timer.mark(s);
    let seen = Seen::default();
    let result = up_steps(deps, cfg, repo, git_ref, explicit, &mark, &seen);
    let failed_step = result
        .as_ref()
        .err()
        .map(|_| timer.last_step().unwrap_or_else(|| "guard".to_string()));
    let up = Up {
        sandbox_id: seen.sandbox_id.into_inner(),
        repo: repo.slug(),
        // A refused ref can hold any text, so the log keeps only a valid one.
        git_ref: git_ref
            .filter(|r| check_git_ref(r).is_ok())
            .map(str::to_string),
        sandbox_type: cfg.sandbox_type.clone(),
        steps: timer.steps(),
        total_ms: timing::millis(timer.total()),
        failed_step,
        job_kind: None,
        job_label: None,
        load_1m_x100: None,
        free_ram_mib: None,
        governor_busy: None,
        governor_slots: None,
        error_code: None,
        error_message: None,
    }
    .with_job(job.as_ref())
    .with_machine(machine)
    .with_boat_error(seen.create_error.into_inner());
    events::record(deps.store, &Event::now(&cfg.install_id, Body::Up(up)));
    result
}

/// What `up_steps` saw, for the stats line: the sandbox id once boat
/// creates it, and the boat error code and message of a failed `create`.
#[derive(Default)]
struct Seen {
    sandbox_id: RefCell<Option<String>>,
    create_error: RefCell<Option<(String, String)>>,
}

/// The steps of `up`. `seen` receives the sandbox id and the `create`
/// error.
fn up_steps(
    deps: &Deps<'_>,
    cfg: &Config,
    repo: &RepoRef,
    git_ref: Option<&str>,
    explicit: Option<&str>,
    progress: &dyn Fn(&str),
    seen: &Seen,
) -> Result<UpOutcome> {
    progress("guard");
    // An explicit owner also needs a live grant from `kifune approve`.
    let now = crate::grant::now()?;
    let (access, grant) = crate::grant::authorize(repo, cfg, explicit, deps.store, now)?;
    // Every later step reads the token account and `gh_signin` from this
    // config, so an explicit owner never uses `github_user` or gh sign-in.
    let cfg = &access.effective(cfg);
    // A sandbox without this install's label is one that no reaper of this
    // install deletes, so `up` refuses before it creates one.
    if !crate::install::is_valid(&cfg.install_id) {
        return Err(crate::error::Error::Config(NO_INSTALL_ID.to_string()));
    }
    if let Some(r) = git_ref {
        check_git_ref(r)?;
    }
    if let Some(reason) = access.reason() {
        let grant_id = grant.as_ref().map(|g| g.id.clone());
        log_explicit(deps.store, cfg, repo, reason, grant_id)?;
    }
    progress("t3-version");
    let version = local_version(deps.t3)?;
    let mut secrets = Secrets::default();
    // With gh sign-in on, every repo needs the token, so `up` reads it
    // before `create` and a missing login costs no sandbox. With it off,
    // the `clone` step reads the token only for a private repo.
    let token = if cfg.gh_signin {
        progress("gh-token");
        let t = read_token(deps.gh, cfg, &secrets)?;
        secrets.add(&t);
        Some(t)
    } else {
        None
    };
    progress("create");
    let sandbox = deps
        .boat
        .create(&provision::create_request(cfg, repo))
        .map_err(|e| {
            // Only a JSON boat error has a code and a message. A body that
            // is not JSON is an `Http` error, and the stats line skips it.
            // `prepare` cuts and cleans each text before the scrub, so a
            // huge message costs little and a hidden character cannot
            // split a secret.
            if let Error::Boat { code, message, .. } = &e {
                let clean = |t: &str| secrets.scrub(&events::prepare(t));
                let pair = (clean(code), clean(message));
                seen.create_error.replace(Some(pair));
            }
            wrap("create", e, &secrets)
        })?;
    seen.sandbox_id.replace(Some(sandbox.id.clone()));
    let mut run = provision::Run {
        deps,
        cfg,
        repo,
        id: sandbox.id,
        created_at: UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs()),
        secrets,
        env_id: None,
        progress,
    };
    run.provision(git_ref, &version, token.as_deref())
        .map_err(|e| run.rollback(e))
}

/// Appends the `explicit` line to the event log before any network call.
/// It uses `events::append`, not `events::record`, so a failed write
/// refuses the `up` and no explicit use goes unlogged. `grant` is the id
/// of the grant that allowed the use, so the log ties each use to it.
fn log_explicit(
    store: &Store,
    cfg: &Config,
    repo: &RepoRef,
    reason: &str,
    grant: Option<String>,
) -> Result<()> {
    let body = Body::Explicit(events::Explicit {
        repo: repo.slug(),
        github_user: cfg.github_user.clone(),
        reason: log_safe_reason(reason),
        grant,
    });
    events::append(store, &Event::now(&cfg.install_id, body)).map_err(|e| {
        Error::Config(format!(
            "cannot write the explicit request to the event log {}: {e}. kifune up refuses an explicit owner without it",
            events::path(store).display()
        ))
    })
}

/// Masks any key or token in the reason, removes control characters and
/// ANSI escapes, then cuts it to `MAX_REASON_CHARS`. The mask runs before
/// the cut, so a cut cannot leave part of a token unmasked.
fn log_safe_reason(reason: &str) -> String {
    // The clean step runs first, so an invisible character inside a token
    // cannot hide it from `redact`.
    crate::error::redact(&guard::clean_reason(reason))
        .chars()
        .take(events::MAX_REASON_CHARS)
        .collect()
}

/// Reads the token of `github_user`, never of the repo owner. An empty
/// `github_user` fails with the config key name, not a gh error.
fn read_token(gh: &dyn GitHubToken, cfg: &Config, secrets: &Secrets) -> Result<String> {
    if cfg.github_user.is_empty() {
        let detail =
            "github_user is empty. Set it with kifune init or --config-set github_user=<login>";
        return Err(step::fail("gh-token", detail, secrets));
    }
    gh.token(&cfg.github_user)
        .map_err(|e| wrap("gh-token", e, secrets))
}

/// Unlinks the T3 environment that state holds for `sandbox_id`, deletes
/// the sandbox, and removes the state entry. Running it twice is safe.
/// `why` names the reason for the stats log.
pub fn down(
    boat: &dyn BoatApi,
    t3: &dyn T3Cli,
    store: &Store,
    sandbox_id: &str,
    why: &Why,
) -> Result<()> {
    check_sandbox_id(sandbox_id)?;
    let env_id = teardown::tracked_env_id(store, sandbox_id)?;
    teardown::teardown(boat, t3, store, sandbox_id, env_id.as_deref(), why)
}

/// Returns the local T3 version. It requires a version in the supported
/// range and linked environments on.
fn local_version(t3: &dyn T3Cli) -> Result<String> {
    let none = Secrets::default();
    let version = t3.version().map_err(|e| wrap("t3-version", e, &none))?;
    crate::t3::version::check(&version).map_err(|e| wrap("t3-version", e, &none))?;
    let enabled = t3
        .linked_environments_enabled()
        .map_err(|e| wrap("t3-version", e, &none))?;
    if !enabled {
        return Err(Error::Config(
            "linked environments are off in local T3 Code. Turn on Settings > Labs > Linked environments, then run kifune up again".to_string(),
        ));
    }
    Ok(version)
}

/// Accepts a git ref of `[A-Za-z0-9._/-]`, at most 200 characters, with no
/// leading `-` and no `..`. The ref goes into a remote shell string and a
/// git argument, so the rule is strict even after quoting.
pub fn check_git_ref(r: &str) -> Result<()> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-');
    let ok = !r.is_empty()
        && r.len() <= MAX_REF_LEN
        && !r.starts_with('-')
        && !r.contains("..")
        && r.chars().all(allowed);
    if ok {
        return Ok(());
    }
    Err(Error::Usage(format!(
        "invalid git ref {r:?}: use letters, digits, '.', '_', '/' and '-', no leading '-', no '..', at most {MAX_REF_LEN} characters"
    )))
}

/// Accepts `bx_` plus 8 lowercase letters or digits, the boat id form.
pub fn check_sandbox_id(id: &str) -> Result<()> {
    let ok = id.strip_prefix("bx_").is_some_and(|t| {
        t.len() == 8
            && t.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    });
    if ok {
        return Ok(());
    }
    Err(Error::Usage(format!(
        "invalid sandbox id {id:?}: expected bx_ and 8 lowercase letters or digits"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clean step must run before `redact`, so a split token is still
    /// a token when the mask looks at it.
    #[test]
    fn a_split_token_in_the_reason_is_masked() {
        let token = format!("ghp_{}", "a".repeat(36));
        let reason = format!("run {}\u{200B}{} now", &token[..10], &token[10..]);
        assert_eq!(log_safe_reason(&reason), "run *** now");
    }

    #[test]
    fn git_ref_rule() {
        for ok in ["main", "feature/1-kifune-v1", "v1.2.3", "a_b"] {
            assert!(check_git_ref(ok).is_ok(), "{ok}");
        }
        let long = "a".repeat(201);
        for bad in [
            "",
            "-x",
            "a..b",
            "a b",
            "a;b",
            "$(id)",
            "a\nb",
            "a'b",
            long.as_str(),
        ] {
            assert!(
                matches!(check_git_ref(bad), Err(Error::Usage(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn sandbox_id_rule() {
        assert!(check_sandbox_id("bx_example1").is_ok());
        for bad in [
            "",
            "bx_",
            "bx_ABCDEFGH",
            "bx_1234567",
            "x_12345678",
            "bx_1234567;",
        ] {
            assert!(check_sandbox_id(bad).is_err(), "{bad:?}");
        }
    }
}
