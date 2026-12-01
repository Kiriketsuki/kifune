//! Fakes for the `kifune init` tests: a memory secret store, a boat CLI, a
//! gh login, a T3 CLI, MCP clients and a scripted prompter. Nothing here
//! touches the network, the OS store or a real client.

#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use kifune::boatcli::{BoatCli, BoatEnv, KeyInfo, MintedKey};
use kifune::clients::{Entry, McpClient};
use kifune::commands::init::{Deps, GhLogin, Options, Prompter, T3Found, run_with};
use kifune::error::{Error, Result};
use kifune::secrets::{BOAT_API_KEY, SecretStore};
use kifune::t3::{LinkedEnv, T3Cli};

/// A unique temp directory that removes itself on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> TempDir {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let name = format!("kifune-init-{tag}-{}-{nanos}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A secret store in memory. It counts the writes.
#[derive(Default)]
pub struct MemStore {
    pub values: Mutex<HashMap<String, String>>,
    pub sets: AtomicU64,
}

impl MemStore {
    pub fn key(&self) -> Option<String> {
        self.values.lock().unwrap().get(BOAT_API_KEY).cloned()
    }

    pub fn put(&self, value: &str) {
        let mut v = self.values.lock().unwrap();
        v.insert(BOAT_API_KEY.to_string(), value.to_string());
    }
}

impl SecretStore for MemStore {
    fn get(&self, key: &str) -> Result<Option<String>> {
        Ok(self.values.lock().unwrap().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.sets.fetch_add(1, Ordering::SeqCst);
        let mut v = self.values.lock().unwrap();
        v.insert(key.to_string(), value.trim().to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<()> {
        self.values.lock().unwrap().remove(key);
        Ok(())
    }

    fn kind(&self) -> &'static str {
        "memory"
    }
}

/// A boat CLI over memory. Minted keys become valid for `verify`.
pub struct FakeBoat {
    pub signed_in: Cell<bool>,
    pub logins: Cell<u32>,
    pub envs: RefCell<Vec<BoatEnv>>,
    pub keys: RefCell<Vec<(KeyInfo, String)>>,
    pub mints: Cell<u32>,
    pub revoked: RefCell<Vec<String>>,
    pub env_news: Cell<u32>,
    pub env_sets: Cell<u32>,
    /// Keys that boat accepts, minted or seeded.
    pub valid: RefCell<Vec<String>>,
    pub verifies: Cell<u32>,
}

impl Default for FakeBoat {
    fn default() -> Self {
        FakeBoat {
            signed_in: Cell::new(true),
            logins: Cell::new(0),
            envs: RefCell::new(Vec::new()),
            keys: RefCell::new(Vec::new()),
            mints: Cell::new(0),
            revoked: RefCell::new(Vec::new()),
            env_news: Cell::new(0),
            env_sets: Cell::new(0),
            valid: RefCell::new(Vec::new()),
            verifies: Cell::new(0),
        }
    }
}

/// A key secret in boat form: prefix, 52 filler characters, last four.
pub fn secret(n: u32) -> String {
    format!("boat_K{n:06}{}{n:04}", "x".repeat(46))
}

impl FakeBoat {
    /// The `verify_key` check: a valid key passes, any other gets 401.
    pub fn verify(&self, key: &str) -> Result<()> {
        self.verifies.set(self.verifies.get() + 1);
        if self.valid.borrow().iter().any(|k| k == key) {
            return Ok(());
        }
        Err(Error::Boat {
            status: 401,
            code: "unauthorized".into(),
            message: "bad key".into(),
        })
    }

    /// Adds a key that boat knows and accepts.
    pub fn seed_key(&self, n: u32) -> String {
        let s = secret(n);
        self.keys.borrow_mut().push((info(n, &s), s.clone()));
        self.valid.borrow_mut().push(s.clone());
        s
    }

    pub fn env(&self, name: &str) -> Option<BoatEnv> {
        self.envs.borrow().iter().find(|e| e.name == name).cloned()
    }
}

fn info(n: u32, secret: &str) -> KeyInfo {
    KeyInfo {
        id: format!("key-{n}"),
        name: format!("kifune-{n}"),
        prefix: secret[..12].to_string(),
        last_four: secret[secret.len() - 4..].to_string(),
    }
}

impl BoatCli for FakeBoat {
    fn signed_in(&self) -> Result<bool> {
        Ok(self.signed_in.get())
    }

    fn login(&self) -> Result<()> {
        self.logins.set(self.logins.get() + 1);
        self.signed_in.set(true);
        Ok(())
    }

    fn environments(&self) -> Result<Vec<BoatEnv>> {
        Ok(self.envs.borrow().clone())
    }

    fn create_environment(&self, name: &str) -> Result<()> {
        self.env_news.set(self.env_news.get() + 1);
        self.envs.borrow_mut().push(BoatEnv {
            id: format!("env-{name}"),
            name: name.to_string(),
            safe_for_third_parties: true,
            ..BoatEnv::default()
        });
        Ok(())
    }

    fn configure_environment(&self, name: &str) -> Result<()> {
        self.env_sets.set(self.env_sets.get() + 1);
        for e in self.envs.borrow_mut().iter_mut().filter(|e| e.name == name) {
            e.safe_for_third_parties = false;
            e.pass_github = false;
            e.pass_agents_credentials = true;
            e.pass_secrets = false;
            e.pass_sandbox_credentials = false;
            e.inbound = Some("boat-only".into());
        }
        Ok(())
    }

    fn create_key(&self, _name: &str, env_id: &str) -> Result<MintedKey> {
        assert!(env_id.starts_with("env-"), "minted with {env_id:?}");
        let n = 100 + self.mints.get();
        self.mints.set(self.mints.get() + 1);
        let s = self.seed_key(n);
        Ok(MintedKey {
            id: Some(format!("key-{n}")),
            secret: s,
        })
    }

    fn list_keys(&self) -> Result<Vec<KeyInfo>> {
        Ok(self.keys.borrow().iter().map(|(k, _)| k.clone()).collect())
    }

    fn revoke_key(&self, id: &str) -> Result<()> {
        self.revoked.borrow_mut().push(id.to_string());
        let mut keys = self.keys.borrow_mut();
        let gone: Vec<String> = keys
            .iter()
            .filter(|(k, _)| k.id == id)
            .map(|(_, s)| s.clone())
            .collect();
        keys.retain(|(k, _)| k.id != id);
        self.valid.borrow_mut().retain(|s| !gone.contains(s));
        Ok(())
    }
}

pub struct FakeGh(pub Option<String>);

impl GhLogin for FakeGh {
    fn login(&self) -> Option<String> {
        self.0.clone()
    }
}

pub struct FakeT3 {
    pub version: String,
    pub enabled: bool,
}

impl T3Cli for FakeT3 {
    fn version(&self) -> Result<String> {
        Ok(self.version.clone())
    }

    fn linked_environments_enabled(&self) -> Result<bool> {
        Ok(self.enabled)
    }

    fn link(&self, _url: &str, _code: &str, _access: &str) -> Result<LinkedEnv> {
        Err(Error::NotImplemented("init never links"))
    }

    fn list(&self) -> Result<Vec<LinkedEnv>> {
        Err(Error::NotImplemented("init never lists"))
    }

    fn unlink(&self, _id: &str) -> Result<()> {
        Err(Error::NotImplemented("init never unlinks"))
    }
}

/// An MCP client in memory.
pub struct FakeClient {
    pub name: &'static str,
    pub present: bool,
    pub entry: RefCell<Option<Entry>>,
    pub adds: Cell<u32>,
    pub removes: Cell<u32>,
}

impl FakeClient {
    pub fn new(name: &'static str) -> FakeClient {
        FakeClient {
            name,
            present: true,
            entry: RefCell::new(None),
            adds: Cell::new(0),
            removes: Cell::new(0),
        }
    }
}

impl McpClient for FakeClient {
    fn name(&self) -> &'static str {
        self.name
    }

    fn detect(&self) -> bool {
        self.present
    }

    fn get(&self) -> Result<Option<Entry>> {
        Ok(self.entry.borrow().clone())
    }

    fn add(&self, entry: &Entry) -> Result<()> {
        assert!(self.entry.borrow().is_none(), "add over an existing entry");
        self.adds.set(self.adds.get() + 1);
        *self.entry.borrow_mut() = Some(entry.clone());
        Ok(())
    }

    fn remove(&self) -> Result<()> {
        self.removes.set(self.removes.get() + 1);
        *self.entry.borrow_mut() = None;
        Ok(())
    }
}

/// Answers questions from a script. It panics on an unplanned question.
#[derive(Default)]
pub struct Script {
    pub answers: VecDeque<String>,
    pub asked: Vec<String>,
}

impl Script {
    pub fn new(answers: &[&str]) -> Script {
        Script {
            answers: answers.iter().map(|a| a.to_string()).collect(),
            asked: Vec::new(),
        }
    }

    fn next(&mut self, q: &str) -> String {
        self.asked.push(q.to_string());
        self.answers
            .pop_front()
            .unwrap_or_else(|| panic!("unplanned question: {q}"))
    }
}

impl Prompter for Script {
    fn yes_no(&mut self, question: &str, _default: bool) -> Result<bool> {
        Ok(self.next(question) == "y")
    }

    fn text(&mut self, question: &str) -> Result<String> {
        Ok(self.next(question))
    }

    fn secret(&mut self, question: &str) -> Result<String> {
        Ok(self.next(question))
    }
}

/// One fake machine. Each `run` builds fresh `Deps` over the same state.
pub struct World {
    pub dir: TempDir,
    pub store: MemStore,
    pub boat: FakeBoat,
    pub boat_on_path: bool,
    pub gh: FakeGh,
    pub t3_version: Option<String>,
    pub t3_enabled: bool,
    pub claude: FakeClient,
    pub codex: FakeClient,
    pub env_key: Option<String>,
    pub legacy_dir: Option<PathBuf>,
    pub exe: PathBuf,
    /// The secret store note that `init` prints.
    pub store_note: Option<String>,
    /// How many install ids `init` asked for. Each new id differs.
    pub ids_made: Cell<u64>,
}

/// The install id of the n-th request: 16 hex characters.
pub fn install_id(n: u64) -> String {
    format!("{n:016x}")
}

/// The result of one run.
pub struct Run {
    pub code: i32,
    pub out: String,
    pub err: String,
    pub asked: Vec<String>,
}

impl World {
    pub fn new(tag: &str) -> World {
        World {
            dir: TempDir::new(tag),
            store: MemStore::default(),
            boat: FakeBoat::default(),
            boat_on_path: true,
            gh: FakeGh(Some("octo-user".into())),
            t3_version: Some("0.1.13".into()),
            t3_enabled: true,
            claude: FakeClient::new("claude"),
            codex: FakeClient::new("codex"),
            env_key: None,
            legacy_dir: None,
            exe: PathBuf::from("/opt/kifune/bin/kifune"),
            store_note: None,
            ids_made: Cell::new(0),
        }
    }

    pub fn config_dir(&self) -> PathBuf {
        self.dir.path().join("config")
    }

    pub fn config_path(&self) -> PathBuf {
        self.config_dir().join("config.json")
    }

    pub fn config_bytes(&self) -> Option<Vec<u8>> {
        std::fs::read(self.config_path()).ok()
    }

    pub fn run(&self, opts: &Options, answers: &[&str]) -> Run {
        let mut script = Script::new(answers);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let verify = |_base: &str, key: &str| self.boat.verify(key);
        let new_id = || -> Result<String> {
            self.ids_made.set(self.ids_made.get() + 1);
            Ok(install_id(self.ids_made.get()))
        };
        let t3 = match &self.t3_version {
            Some(v) => Ok(T3Found {
                cli: Box::new(FakeT3 {
                    version: v.clone(),
                    enabled: self.t3_enabled,
                }),
                settings: self.dir.path().join("t3/userdata/settings.json"),
            }),
            None => Err(Error::Config("t3 CLI not found".into())),
        };
        let code = {
            let mut deps = Deps {
                config_dir: self.config_dir(),
                legacy_dir: self.legacy_dir.clone(),
                env_key: self.env_key.clone(),
                env_key_source: "KIFUNE_BOAT_API_KEY",
                store: &self.store,
                store_note: self.store_note.clone(),
                new_install_id: &new_id,
                verify_key: &verify,
                boat_cli: self.boat_on_path.then_some(&self.boat as &dyn BoatCli),
                gh: &self.gh,
                t3,
                clients: vec![&self.claude as &dyn McpClient, &self.codex],
                exe: self.exe.clone(),
                hostname: "Test Host".into(),
                prompt: &mut script,
                out: &mut out,
                err: &mut err,
            };
            run_with(opts, &mut deps)
        };
        Run {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
            asked: script.asked,
        }
    }
}

/// The flags of a scripted run that accepts the risks.
pub fn scripted() -> Options {
    Options {
        non_interactive: true,
        accept_risks: true,
        github_user: Some("octo-user".into()),
        ..Options::default()
    }
}
