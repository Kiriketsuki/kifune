//! In-memory fakes for the reaper and MCP tests. The boat fake and the T3
//! fake write to one shared call log, so a test can check the call order.
//! Each test file uses part of this module, so dead code is allowed.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use kifune::boat::{BoatApi, CreateSandbox, ExecRequest, ExecResult, HostedPort, Sandbox};
use kifune::error::{Error, Result};
use kifune::state::{Entry, Store};
use kifune::t3::{LinkedEnv, T3Cli};

pub type Log = Arc<Mutex<Vec<String>>>;

/// The install id of the test configs. `with_sandbox` labels each sandbox
/// with it.
pub const INSTALL_ID: &str = "0123456789abcdef";

/// The boat fake. Each exec reply is keyed by sandbox id. A missing reply
/// gives an exec error.
#[derive(Default)]
pub struct FakeBoat {
    pub log: Log,
    pub sandboxes: Mutex<Vec<Sandbox>>,
    pub exec_replies: Mutex<HashMap<String, std::result::Result<ExecResult, String>>>,
    pub exec_requests: Mutex<Vec<ExecRequest>>,
    pub fail_list: bool,
    pub fail_delete: Vec<String>,
    /// The error text of a failed delete. `None` gives `delete failed`.
    pub delete_message: Option<String>,
    /// Runs on each exec, before the reply. A test uses it to write state
    /// while a reaper pass runs.
    pub on_exec: Option<Box<dyn Fn() + Send + Sync>>,
}

impl FakeBoat {
    pub fn new(log: &Log) -> FakeBoat {
        FakeBoat {
            log: log.clone(),
            ..FakeBoat::default()
        }
    }

    pub fn with_sandbox(self, id: &str, created_at: &str) -> FakeBoat {
        self.with_install(id, created_at, Some(INSTALL_ID))
    }

    /// Adds a `kifune=1` sandbox with the given `kifune-install` label, or
    /// with none for a sandbox of an older kifune.
    pub fn with_install(self, id: &str, created_at: &str, install: Option<&str>) -> FakeBoat {
        let mut labels = BTreeMap::from([("kifune".to_string(), "1".to_string())]);
        if let Some(i) = install {
            labels.insert(kifune::install::INSTALL_LABEL.into(), i.into());
        }
        self.sandboxes.lock().unwrap().push(Sandbox {
            id: id.into(),
            state: "idle".into(),
            created_at: Some(created_at.into()),
            labels,
            ..Sandbox::default()
        });
        self
    }

    /// Scripts a successful exec on `id` that prints `stdout`.
    pub fn with_exec(self, id: &str, stdout: &str) -> FakeBoat {
        let reply = ExecResult {
            exit_code: Some(0),
            stdout: stdout.into(),
            ..ExecResult::default()
        };
        self.exec_replies
            .lock()
            .unwrap()
            .insert(id.into(), Ok(reply));
        self
    }

    pub fn with_exec_hook(mut self, hook: impl Fn() + Send + Sync + 'static) -> FakeBoat {
        self.on_exec = Some(Box::new(hook));
        self
    }

    pub fn with_exec_result(self, id: &str, reply: ExecResult) -> FakeBoat {
        self.exec_replies
            .lock()
            .unwrap()
            .insert(id.into(), Ok(reply));
        self
    }

    fn record(&self, call: String) {
        self.log.lock().unwrap().push(call);
    }
}

impl BoatApi for FakeBoat {
    fn create(&self, req: &CreateSandbox) -> Result<Sandbox> {
        self.record(format!("boat.create {}", req.sandbox_type));
        Err(Error::Http("the fake does not create".into()))
    }

    fn get(&self, id: &str) -> Result<Sandbox> {
        self.record(format!("boat.get {id}"));
        let found = self
            .sandboxes
            .lock()
            .unwrap()
            .iter()
            .find(|s| s.id == id)
            .cloned();
        found.ok_or_else(|| Error::Boat {
            status: 404,
            code: "not_found".into(),
            message: "no sandbox".into(),
        })
    }

    fn list_labelled(&self, label: &str) -> Result<Vec<Sandbox>> {
        self.record(format!("boat.list {label}"));
        if self.fail_list {
            return Err(Error::Http("list failed".into()));
        }
        Ok(self.sandboxes.lock().unwrap().clone())
    }

    /// An unknown id counts as success, like the real client on a 404.
    fn delete(&self, id: &str) -> Result<()> {
        self.record(format!("boat.delete {id}"));
        if self.fail_delete.iter().any(|f| f == id) {
            let message = self.delete_message.as_deref().unwrap_or("delete failed");
            return Err(Error::Http(message.into()));
        }
        self.sandboxes.lock().unwrap().retain(|s| s.id != id);
        Ok(())
    }

    fn exec(&self, id: &str, req: &ExecRequest) -> Result<ExecResult> {
        self.record(format!("boat.exec {id}"));
        self.exec_requests.lock().unwrap().push(req.clone());
        if let Some(hook) = &self.on_exec {
            hook();
        }
        match self.exec_replies.lock().unwrap().get(id) {
            Some(Ok(r)) => Ok(r.clone()),
            Some(Err(m)) => Err(Error::Http(m.clone())),
            None => Err(Error::Http("no exec reply scripted".into())),
        }
    }

    fn write_file(&self, id: &str, _path: &str, _content: &str) -> Result<()> {
        self.record(format!("boat.write_file {id}"));
        Ok(())
    }

    fn host(&self, id: &str, _port: u16, _public: bool, _localhost: bool) -> Result<HostedPort> {
        self.record(format!("boat.host {id}"));
        Err(Error::Http("the fake does not host".into()))
    }
}

/// The T3 fake. It records unlink calls in the shared log.
pub struct FakeT3 {
    pub log: Log,
}

impl T3Cli for FakeT3 {
    fn version(&self) -> Result<String> {
        self.log.lock().unwrap().push("t3.version".into());
        Ok("0.1.13".into())
    }

    fn linked_environments_enabled(&self) -> Result<bool> {
        Ok(true)
    }

    fn link(&self, _url: &str, _code: &str, _access: &str) -> Result<LinkedEnv> {
        self.log.lock().unwrap().push("t3.link".into());
        Err(Error::T3("the fake does not link".into()))
    }

    fn list(&self) -> Result<Vec<LinkedEnv>> {
        Ok(Vec::new())
    }

    fn unlink(&self, environment_id: &str) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(format!("t3.unlink {environment_id}"));
        Ok(())
    }
}

/// A temp directory that removes itself on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> TempDir {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let name = format!("kifune-{tag}-{}-{nanos}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    pub fn store(&self) -> Store {
        Store::open(&self.0)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn entry(id: &str, created_at: u64, last_busy_at: Option<u64>, ever_busy: bool) -> Entry {
    Entry {
        sandbox_id: id.into(),
        environment_id: Some(format!("env-{id}")),
        repo: "octo-user/sample-repo".into(),
        url: None,
        created_at,
        last_busy_at,
        ever_busy,
        first_busy_at: None,
        ..Default::default()
    }
}

pub fn calls(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}
