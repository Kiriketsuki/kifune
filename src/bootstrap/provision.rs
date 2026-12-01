//! The `up` steps after the guard. Each step has a name that appears in
//! progress lines, in errors and in the rollback.

use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use super::remote;
use super::step::{self, Exec, Secrets, Show, fail, wrap};
use super::teardown::teardown;
use super::{Deps, UpOutcome};
use crate::boat::{self, CreateSandbox};
use crate::config::Config;
use crate::error::{Error, Result};
use crate::guard::RepoRef;
use crate::state::{self, Entry, State};

const READY_TIMEOUT: Duration = Duration::from_secs(180);
const READY_POLL: Duration = Duration::from_secs(2);
const LONG_EXEC: u32 = 600;
const SHORT_EXEC: u32 = 60;
const SERVE_START_EXEC: u32 = 30;
const SERVE_WAIT_EXEC: u32 = 120;

/// Builds the create request. The idempotency key is unique per `up` run,
/// and the client reuses it when it retries the same request.
pub fn create_request(cfg: &Config, repo: &RepoRef) -> CreateSandbox {
    let nanos = UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let labels = BTreeMap::from([
        ("kifune".to_string(), "1".to_string()),
        (
            "kifune.repo".to_string(),
            format!("{}.{}", repo.owner, repo.name),
        ),
    ]);
    CreateSandbox {
        sandbox_type: cfg.sandbox_type.clone(),
        ttl_seconds: cfg.ttl_minutes * 60,
        labels,
        environment: Some(cfg.environment.clone()),
        from: cfg.base_snapshot.clone(),
        idempotency_key: format!("kifune-{nanos}-{}", std::process::id()),
    }
}

/// The state of one `up` run after the sandbox exists.
pub struct Run<'a> {
    pub deps: &'a Deps<'a>,
    pub cfg: &'a Config,
    pub repo: &'a RepoRef,
    pub id: String,
    pub created_at: u64,
    pub secrets: Secrets,
    pub env_id: Option<String>,
    pub progress: &'a dyn Fn(&str),
}

impl Run<'_> {
    /// Runs every step after `create`. The caller rolls back on an error.
    pub fn provision(
        &mut self,
        git_ref: Option<&str>,
        version: &str,
        token: &str,
    ) -> Result<UpOutcome> {
        self.save_entry(None, None)
            .map_err(|e| wrap("create", e, &self.secrets))?;
        self.wait_ready()?;
        self.install(version)?;
        self.settings()?;
        self.serve()?;
        let url = self.host()?;
        let credential = self.pair()?;
        let environment_id = self.link(&url, &credential)?;
        self.gh_login(token)?;
        self.clone_repo(git_ref)?;
        let (project_id, project_path) = self.project()?;
        Ok(UpOutcome {
            sandbox_id: self.id.clone(),
            environment_id,
            project_id,
            project_path,
            url,
        })
    }

    /// Tears down after a failed step. A rollback failure goes after the
    /// first error, so it never hides the cause.
    pub fn rollback(&self, err: Error) -> Error {
        (self.progress)("rollback");
        let d = self.deps;
        let Err(rb) = teardown(d.boat, d.t3, d.store, &self.id, self.env_id.as_deref()) else {
            return err;
        };
        let rb_text = self.secrets.scrub(&rb.to_string());
        match err {
            Error::Step { step, detail } => Error::Step {
                step,
                detail: format!("{detail}. Rollback failed: {rb_text}"),
            },
            other => fail(
                "rollback",
                &format!("{other}. Rollback failed: {rb_text}"),
                &self.secrets,
            ),
        }
    }

    fn exec(&self, e: Exec<'_>) -> Result<crate::boat::ExecResult> {
        (self.progress)(e.step);
        step::run(self.deps.boat, &self.id, e, &self.secrets)
    }

    fn wait_ready(&self) -> Result<()> {
        (self.progress)("wait-ready");
        boat::wait_ready(
            self.deps.boat,
            &self.id,
            READY_TIMEOUT,
            READY_POLL,
            &std::thread::sleep,
        )
        .map(|_| ())
        .map_err(|e| wrap("wait-ready", e, &self.secrets))
    }

    fn install(&self, version: &str) -> Result<()> {
        let out = self.exec(Exec::new(
            "install-t3",
            remote::install_cmd(version),
            LONG_EXEC,
        ))?;
        if remote::installed_version_matches(&out.stdout, version) {
            return Ok(());
        }
        let detail = format!(
            "the sandbox t3 does not report version {version}. stdout: {}",
            step::tail(&out.stdout, 20)
        );
        Err(fail("install-t3", &detail, &self.secrets))
    }

    fn settings(&self) -> Result<()> {
        (self.progress)("settings");
        self.deps
            .boat
            .write_file(&self.id, remote::SETTINGS_PATH, remote::SETTINGS_JSON)
            .map_err(|e| wrap("settings", e, &self.secrets))
    }

    fn serve(&self) -> Result<()> {
        self.exec(Exec::new(
            "serve",
            remote::serve_start_cmd(),
            SERVE_START_EXEC,
        ))?;
        let wait = Exec::new("serve", remote::serve_wait_cmd(), SERVE_WAIT_EXEC);
        step::run(self.deps.boat, &self.id, wait, &self.secrets).map(|_| ())
    }

    /// Hosts the T3 port in public mode. The probe showed that T3 cannot
    /// link through the token-gated URL. T3 pairing auth guards the server.
    fn host(&self) -> Result<String> {
        (self.progress)("host");
        let hosted = self
            .deps
            .boat
            .host(&self.id, remote::T3_PORT, true, true)
            .map_err(|e| wrap("host", e, &self.secrets))?;
        let url = hosted.url.split('?').next().unwrap_or_default().to_string();
        if url.is_empty() {
            return Err(fail(
                "host",
                "boat returned an empty host URL",
                &self.secrets,
            ));
        }
        Ok(url)
    }

    fn pair(&mut self) -> Result<String> {
        let mut e = Exec::new("pair", remote::pair_cmd(), SHORT_EXEC);
        e.show = Show::StderrOnly;
        let out = self.exec(e)?;
        let credential = remote::parse_credential(&out.stdout).ok_or_else(|| {
            fail(
                "pair",
                "the pairing output has no credential field",
                &self.secrets,
            )
        })?;
        self.secrets.add(&credential);
        Ok(credential)
    }

    /// Links the environment and saves its id at once, so a crash after
    /// this point still lets `down` and the reaper unlink it.
    fn link(&mut self, url: &str, credential: &str) -> Result<String> {
        (self.progress)("link");
        let env = self
            .deps
            .t3
            .link(url, credential, &self.cfg.t3_access)
            .map_err(|e| wrap("link", e, &self.secrets))?;
        self.env_id = Some(env.environment_id.clone());
        self.save_entry(Some(&env.environment_id), Some(url))
            .map_err(|e| wrap("link", e, &self.secrets))?;
        Ok(env.environment_id)
    }

    /// Signs `gh` in as `github_user` and sets the git identity. The token
    /// travels only in the env of the first exec. A login that differs from
    /// `github_user` fails the step, so the caller rolls back.
    fn gh_login(&self, token: &str) -> Result<()> {
        let mut login = Exec::new("gh-login", remote::gh_login_cmd(), SHORT_EXEC);
        login
            .env
            .insert(remote::TOKEN_ENV.to_string(), token.to_string());
        self.exec(login)?;
        let query = Exec::new("gh-login", remote::gh_user_cmd(), SHORT_EXEC);
        let out = step::run(self.deps.boat, &self.id, query, &self.secrets)?;
        let (user, id) = remote::parse_gh_user(&out.stdout).ok_or_else(|| {
            let detail = format!(
                "gh api user gave no login line. stdout: {}",
                step::tail(&out.stdout, 20)
            );
            fail("gh-login", &detail, &self.secrets)
        })?;
        let want = &self.cfg.github_user;
        if !user.eq_ignore_ascii_case(want) {
            let detail = format!("gh on the sandbox is signed in as {user}, not {want}");
            return Err(fail("gh-login", &detail, &self.secrets));
        }
        let identity = remote::git_identity_cmd(want, &user, id);
        let e = Exec::new("gh-login", identity, SHORT_EXEC);
        step::run(self.deps.boat, &self.id, e, &self.secrets).map(|_| ())
    }

    fn clone_repo(&self, git_ref: Option<&str>) -> Result<()> {
        let e = Exec::new("clone", remote::clone_cmd(self.repo, git_ref), LONG_EXEC);
        self.exec(e).map(|_| ())
    }

    fn project(&self) -> Result<(String, String)> {
        let cmd = remote::project_cmd(&self.repo.name);
        let out = self.exec(Exec::new("project", cmd, SHORT_EXEC))?;
        remote::parse_project(&out.stdout).ok_or_else(|| {
            let detail = format!("unexpected output: {}", step::tail(&out.stdout, 20));
            fail("project", &detail, &self.secrets)
        })
    }

    /// Writes this sandbox into state. It keeps the busy fields of an
    /// existing entry and replaces the rest.
    fn save_entry(&self, env_id: Option<&str>, url: Option<&str>) -> Result<State> {
        let fresh = Entry {
            sandbox_id: self.id.clone(),
            environment_id: env_id.map(str::to_string),
            repo: self.repo.slug(),
            url: url.map(str::to_string),
            created_at: self.created_at,
            last_busy_at: None,
            ever_busy: false,
        };
        self.deps.store.update(|s| {
            let old = s.sandboxes.iter().find(|e| e.sandbox_id == self.id);
            let entry = match old {
                Some(o) => Entry {
                    last_busy_at: o.last_busy_at,
                    ever_busy: o.ever_busy,
                    ..fresh
                },
                None => fresh,
            };
            state::with_entry(&s, entry)
        })
    }
}
