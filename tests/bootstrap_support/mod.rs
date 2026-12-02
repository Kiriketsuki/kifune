//! Fakes for the bootstrap tests: `FakeBoat`, `FakeT3` and `FakeGitHub`.
//! Both fakes write to one shared event log, so a test can check the order
//! of calls across boat and T3. `Rig` wires the fakes into `up`.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use kifune::boat::{BoatApi, CreateSandbox, ExecRequest, ExecResult, HostedPort, Sandbox};
use kifune::bootstrap::{self, Deps, UpOutcome};
use kifune::config::Config;
use kifune::github::GitHubToken;
use kifune::guard;
use kifune::install::INSTALL_LABEL;
use kifune::state::Store;
use kifune::t3::{LinkedEnv, T3Cli};
use kifune::{Error, Result};

pub const SANDBOX_ID: &str = "bx_test0001";
/// The install id of the test config.
pub const INSTALL_ID: &str = "0123456789abcdef";
pub const HOST_URL: &str = "https://box-node-abc-3773.on.boat.dev";
pub const ENV_ID: &str = "env-1";
pub const PROJECT_ID: &str = "00000000-0000-4000-8000-000000000004";
pub const GH_TOKEN: &str = "ghs_FAKETOKEN_abcdef123456";
pub const CREDENTIAL: &str = "PAIRCRED-XYZ-987";
/// The marker line that the fake `gh api user` prints on the sandbox.
pub const GH_USER_LINE: &str = "kifune-gh-user octo-user 12345";

pub type Events = Arc<Mutex<Vec<String>>>;

/// One recorded boat call.
#[derive(Debug, Clone)]
pub enum Call {
    Create(CreateSandbox),
    Get(String),
    List(String),
    Delete(String),
    Exec {
        id: String,
        req: ExecRequest,
    },
    WriteFile {
        id: String,
        path: String,
        content: String,
    },
    Host {
        id: String,
        port: u16,
        public: bool,
        localhost: bool,
    },
}

pub fn ok(stdout: &str) -> ExecResult {
    ExecResult {
        exit_code: Some(0),
        stdout: stdout.to_string(),
        ..ExecResult::default()
    }
}

pub fn failed(code: i32, stdout: &str, stderr: &str) -> ExecResult {
    ExecResult {
        exit_code: Some(code),
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
        ..ExecResult::default()
    }
}

/// The error that a failing fake boat call returns.
#[derive(Debug, Clone)]
pub enum FakeError {
    /// A JSON boat error with a code and a message.
    Boat { code: String, message: String },
    /// A body that is not JSON.
    Http(String),
}

/// Replies to each exec by the first script entry whose substring the
/// command holds. A command with no match succeeds with empty output.
pub struct FakeBoat {
    pub events: Events,
    pub calls: Mutex<Vec<Call>>,
    pub script: Mutex<Vec<(String, ExecResult)>>,
    pub fail_method: Mutex<Option<String>>,
    /// The error that the failing method returns. `None` gives the default
    /// JSON boat error with the code `internal`.
    pub fail_error: Mutex<Option<FakeError>>,
    /// Makes an exec whose command holds this text fail with a boat error.
    pub fail_exec_on: Mutex<Option<String>>,
    /// The `kifune=1` sandboxes that `list_labelled` returns: the id and
    /// the `kifune-install` label, if any.
    pub labelled: Mutex<Vec<(String, Option<String>)>>,
    /// The cost value that `listed_with_cost` reports. `None` means boat
    /// does not list the sandbox. The call never enters `events`, so the
    /// call-order tests stay as they are.
    pub listed_cost: Mutex<Option<serde_json::Value>>,
    /// Makes `listed_with_cost` fail.
    pub fail_cost: Mutex<bool>,
    /// The value that `usage` returns. `None` means no usage.
    pub usage: Mutex<Option<serde_json::Value>>,
    /// How many times teardown read the list cost.
    pub list_cost_reads: AtomicUsize,
}

impl FakeBoat {
    pub fn new(events: &Events) -> Self {
        let script = vec![
            ("gh api user".to_string(), ok(&format!("{GH_USER_LINE}\n"))),
            (
                "t3.codes/install.sh".to_string(),
                ok("Installed\nt3 v0.1.13\n"),
            ),
            ("auth pairing create".to_string(), ok(&pairing_json())),
            (
                "project add".to_string(),
                ok(&format!(
                    "Added project {PROJECT_ID} (sample-repo) at /home/user/work/sample-repo.\n"
                )),
            ),
        ];
        FakeBoat {
            events: events.clone(),
            calls: Mutex::new(Vec::new()),
            script: Mutex::new(script),
            fail_method: Mutex::new(None),
            fail_error: Mutex::new(None),
            fail_exec_on: Mutex::new(None),
            labelled: Mutex::new(Vec::new()),
            listed_cost: Mutex::new(None),
            fail_cost: Mutex::new(false),
            usage: Mutex::new(None),
            list_cost_reads: AtomicUsize::new(0),
        }
    }

    /// Makes the first exec whose command holds `needle` return `result`.
    pub fn on_exec(&self, needle: &str, result: ExecResult) {
        self.script
            .lock()
            .unwrap()
            .insert(0, (needle.to_string(), result));
    }

    pub fn fail(&self, method: &str) {
        *self.fail_method.lock().unwrap() = Some(method.to_string());
    }

    /// Makes `method` fail with `err`.
    pub fn fail_with(&self, method: &str, err: FakeError) {
        self.fail(method);
        *self.fail_error.lock().unwrap() = Some(err);
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    pub fn exec_commands(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Exec { req, .. } => Some(req.command),
                _ => None,
            })
            .collect()
    }

    fn record(&self, name: &str, call: Call) -> Result<()> {
        self.events.lock().unwrap().push(format!("boat.{name}"));
        self.calls.lock().unwrap().push(call);
        if self.fail_method.lock().unwrap().as_deref() == Some(name) {
            return Err(match self.fail_error.lock().unwrap().clone() {
                Some(FakeError::Boat { code, message }) => Error::Boat {
                    status: 500,
                    code,
                    message,
                },
                Some(FakeError::Http(body)) => Error::Http(body),
                None => Error::Boat {
                    status: 500,
                    code: "internal".into(),
                    message: format!("fake {name} failure"),
                },
            });
        }
        Ok(())
    }
}

pub fn pairing_json() -> String {
    format!(
        r#"{{"id":"p1","credential":"{CREDENTIAL}","label":"kifune","scopes":[],"expiresAt":"2026-12-01T00:05:00Z"}}"#
    )
}

fn sandbox(state: &str) -> Sandbox {
    Sandbox {
        id: SANDBOX_ID.into(),
        state: state.into(),
        ..Sandbox::default()
    }
}

impl BoatApi for FakeBoat {
    fn create(&self, req: &CreateSandbox) -> Result<Sandbox> {
        self.record("create", Call::Create(req.clone()))?;
        Ok(sandbox("provisioning"))
    }

    fn get(&self, id: &str) -> Result<Sandbox> {
        self.record("get", Call::Get(id.into()))?;
        Ok(sandbox("idle"))
    }

    fn list_labelled(&self, label: &str) -> Result<Vec<Sandbox>> {
        self.record("list", Call::List(label.into()))?;
        let ids = self.labelled.lock().unwrap().clone();
        Ok(ids
            .into_iter()
            .map(|(id, install)| Sandbox {
                id,
                labels: install
                    .map(|i| BTreeMap::from([(INSTALL_LABEL.to_string(), i)]))
                    .unwrap_or_default(),
                ..sandbox("idle")
            })
            .collect())
    }

    fn delete(&self, id: &str) -> Result<()> {
        self.record("delete", Call::Delete(id.into()))
    }

    fn usage(&self, _id: &str) -> Result<Option<serde_json::Value>> {
        Ok(self.usage.lock().unwrap().clone())
    }

    fn listed_with_cost(&self, id: &str) -> Result<Option<Sandbox>> {
        self.list_cost_reads.fetch_add(1, Ordering::SeqCst);
        if *self.fail_cost.lock().unwrap() {
            return Err(Error::Http("fake cost failure".into()));
        }
        let cost = self.listed_cost.lock().unwrap().clone();
        Ok(cost.map(|c| Sandbox {
            id: id.into(),
            cost: Some(c),
            created_at: Some("2026-12-01T00:00:00Z".into()),
            labels: BTreeMap::from([(
                "kifune.repo".to_string(),
                "octo-user.label-repo".to_string(),
            )]),
            ..sandbox("idle")
        }))
    }

    fn exec(&self, id: &str, req: &ExecRequest) -> Result<ExecResult> {
        let call = Call::Exec {
            id: id.into(),
            req: req.clone(),
        };
        self.record("exec", call)?;
        let fail_on = self.fail_exec_on.lock().unwrap().clone();
        if fail_on.is_some_and(|n| req.command.contains(n.as_str())) {
            return Err(Error::Boat {
                status: 502,
                code: "bad_gateway".into(),
                message: "fake exec transport failure".into(),
            });
        }
        let script = self.script.lock().unwrap();
        let hit = script
            .iter()
            .find(|(n, _)| req.command.contains(n.as_str()));
        Ok(hit.map_or_else(|| ok(""), |(_, r)| r.clone()))
    }

    fn write_file(&self, id: &str, path: &str, content: &str) -> Result<()> {
        let call = Call::WriteFile {
            id: id.into(),
            path: path.into(),
            content: content.into(),
        };
        self.record("write_file", call)
    }

    fn host(&self, id: &str, port: u16, public: bool, localhost: bool) -> Result<HostedPort> {
        let call = Call::Host {
            id: id.into(),
            port,
            public,
            localhost,
        };
        self.record("host", call)?;
        Ok(HostedPort {
            url: HOST_URL.into(),
            is_protected: !public,
        })
    }
}

/// A T3 fake that records link and unlink in the shared log.
pub struct FakeT3 {
    pub events: Events,
    pub enabled: bool,
    pub link_error: Option<String>,
    pub unlink_error: Option<String>,
}

impl FakeT3 {
    pub fn new(events: &Events) -> Self {
        FakeT3 {
            events: events.clone(),
            enabled: true,
            link_error: None,
            unlink_error: None,
        }
    }

    fn log(&self, what: String) {
        self.events.lock().unwrap().push(what);
    }
}

impl T3Cli for FakeT3 {
    fn version(&self) -> Result<String> {
        self.log("t3.version".into());
        Ok("0.1.13".into())
    }

    fn linked_environments_enabled(&self) -> Result<bool> {
        Ok(self.enabled)
    }

    fn link(&self, url: &str, pairing_code: &str, access: &str) -> Result<LinkedEnv> {
        self.log(format!("t3.link:{url}:{access}"));
        if let Some(msg) = &self.link_error {
            // The message echoes the code, like a careless CLI might.
            return Err(Error::T3(format!("{msg} (code {pairing_code})")));
        }
        Ok(LinkedEnv {
            environment_id: ENV_ID.into(),
            label: None,
            urls: vec![url.into()],
            access: Some(access.into()),
            status: None,
        })
    }

    fn list(&self) -> Result<Vec<LinkedEnv>> {
        Ok(Vec::new())
    }

    fn unlink(&self, environment_id: &str) -> Result<()> {
        self.log(format!("t3.unlink:{environment_id}"));
        match &self.unlink_error {
            Some(msg) => Err(Error::T3(msg.clone())),
            None => Ok(()),
        }
    }
}

/// Hands out `GH_TOKEN` for any user and records each user it was asked
/// for. With `fail` set, it refuses like `gh` with no login. With `token`
/// set, it hands out that token in place of `GH_TOKEN`.
#[derive(Default)]
pub struct FakeGitHub {
    pub asked: Mutex<Vec<String>>,
    pub fail: bool,
    pub token: Option<String>,
}

impl FakeGitHub {
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl GitHubToken for FakeGitHub {
    fn token(&self, user: &str) -> Result<String> {
        self.asked.lock().unwrap().push(user.to_string());
        if self.fail {
            return Err(Error::Config(format!(
                "gh has no token for {user}: run gh auth login"
            )));
        }
        Ok(self.token.clone().unwrap_or_else(|| GH_TOKEN.into()))
    }
}

/// A store in a fresh temp directory. The directory goes away on drop.
pub struct TempStore {
    pub dir: PathBuf,
    pub store: Store,
}

impl TempStore {
    pub fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "kifune-bootstrap-{}-{nanos}-{n}",
            std::process::id()
        ));
        TempStore {
            store: Store::open(&dir),
            dir,
        }
    }
}

impl Drop for TempStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn events() -> Events {
    Arc::new(Mutex::new(Vec::new()))
}

pub fn exec_env(call: &Call) -> Option<BTreeMap<String, String>> {
    match call {
        Call::Exec { req, .. } => Some(req.env.clone()),
        _ => None,
    }
}

/// The sample owner and GitHub user with every other field at its default,
/// so `gh_signin` is false. The tests set both fields, so they do not
/// depend on the production defaults.
pub fn signin_off_config() -> Config {
    Config {
        allowed_owners: vec!["octo-user".into()],
        github_user: "octo-user".into(),
        install_id: INSTALL_ID.into(),
        ..Config::default()
    }
}

/// The fakes, a temp store, the config, and the progress steps of one `up`.
pub struct Rig {
    pub events: Events,
    pub boat: FakeBoat,
    pub t3: FakeT3,
    pub tmp: TempStore,
    pub gh: FakeGitHub,
    pub cfg: Config,
    pub steps: RefCell<Vec<String>>,
}

impl Rig {
    pub fn new(cfg: Config) -> Self {
        let events = events();
        Rig {
            boat: FakeBoat::new(&events),
            t3: FakeT3::new(&events),
            events,
            tmp: TempStore::new(),
            gh: FakeGitHub::default(),
            cfg,
            steps: RefCell::new(Vec::new()),
        }
    }

    pub fn up(&self, repo: &str, git_ref: Option<&str>) -> Result<UpOutcome> {
        self.up_with(&self.cfg, repo, git_ref)
    }

    pub fn up_with(&self, cfg: &Config, repo: &str, git_ref: Option<&str>) -> Result<UpOutcome> {
        self.up_explicit(cfg, repo, git_ref, None)
    }

    /// Runs `bootstrap::up_logged`, which writes the progress lines to
    /// `log` as `kifune up` writes them to stderr.
    pub fn up_logged(&self, repo: &str, log: &mut dyn std::io::Write) -> Result<UpOutcome> {
        let deps = Deps {
            boat: &self.boat,
            t3: &self.t3,
            gh: &self.gh,
            store: &self.tmp.store,
        };
        let repo = guard::parse(repo)?;
        bootstrap::up_logged(&deps, &self.cfg, &repo, None, None, None, log)
    }

    /// Runs `up` with a job text, as `--job` passes it.
    pub fn up_job(&self, repo: &str, job: &str) -> Result<UpOutcome> {
        self.run_up(&self.cfg, repo, None, None, Some(job))
    }

    /// Runs `up` with an explicit reason, as `--explicit` passes it.
    pub fn up_explicit(
        &self,
        cfg: &Config,
        repo: &str,
        git_ref: Option<&str>,
        explicit: Option<&str>,
    ) -> Result<UpOutcome> {
        self.run_up(cfg, repo, git_ref, explicit, None)
    }

    fn run_up(
        &self,
        cfg: &Config,
        repo: &str,
        git_ref: Option<&str>,
        explicit: Option<&str>,
        job: Option<&str>,
    ) -> Result<UpOutcome> {
        let deps = Deps {
            boat: &self.boat,
            t3: &self.t3,
            gh: &self.gh,
            store: &self.tmp.store,
        };
        let repo = guard::parse(repo)?;
        let progress = |s: &str| self.steps.borrow_mut().push(s.to_string());
        bootstrap::up_with_progress(&deps, cfg, &repo, git_ref, explicit, job, &progress)
    }

    pub fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }

    pub fn deletes(&self) -> Vec<String> {
        self.boat
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Delete(id) => Some(id),
                _ => None,
            })
            .collect()
    }

    pub fn state_ids(&self) -> Vec<String> {
        let st = self.tmp.store.load().unwrap();
        st.sandboxes.into_iter().map(|e| e.sandbox_id).collect()
    }

    /// Every exec request, in call order.
    pub fn execs(&self) -> Vec<ExecRequest> {
        self.boat
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Exec { req, .. } => Some(req),
                _ => None,
            })
            .collect()
    }
}

pub fn step_error(err: Error) -> (String, String) {
    match err {
        Error::Step { step, detail } => (step, detail),
        other => panic!("want a step error, got {other}"),
    }
}
