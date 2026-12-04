//! Local pairing state and the bundled stats-only transport.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::peers::{Fetch, PEER_MAX_BYTES, PEER_TIMEOUT, PeerSource, Ssh};
use crate::config;
use crate::error::{Error, Result};
use crate::stats::peers::NoteCode;
use crate::t3::{hide_window, run_captured_tree_capped, run_captured_tree_capped_input};

#[path = "paired_login.rs"]
mod login;

pub const DIR: &str = "stats-peer";
const BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/kifune-peer"));
const IDENTITY: &str = "identity.json";
const PEERS: &str = "pairs.json";
const ACTIVE_HELPER: &str = "active-helper.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Invite,
    Pair(String),
    Revoke(String),
    Refresh,
    Notices,
}

#[derive(Deserialize)]
struct Invitation {
    address: String,
    key: String,
}

#[derive(Deserialize, Serialize)]
struct Peer {
    name: String,
    address: String,
    key: String,
}

pub struct Source {
    root: PathBuf,
    peers: BTreeMap<String, Peer>,
    ssh: Ssh,
}

impl Source {
    pub fn new(root: PathBuf, ssh_peers: &[String]) -> Self {
        let mut seen: std::collections::BTreeSet<_> = ssh_peers
            .iter()
            .map(|name| name.trim().to_ascii_lowercase())
            .collect();
        let peers = load(&root)
            .unwrap_or_default()
            .into_iter()
            .filter(|peer| config::is_valid_peer(&peer.name) && valid_key(&peer.key))
            .map(|mut peer| {
                while !seen.insert(peer.name.to_ascii_lowercase()) {
                    peer.name.push_str("-paired");
                }
                (peer.name.to_ascii_lowercase(), peer)
            })
            .collect();
        Self {
            root,
            peers,
            ssh: Ssh::default(),
        }
    }

    pub fn names(&self) -> impl Iterator<Item = String> + '_ {
        self.peers.values().map(|peer| peer.name.clone())
    }
}

impl PeerSource for Source {
    fn cache_path(&self, cache: &Path, name: &str) -> PathBuf {
        self.peers.get(&name.to_ascii_lowercase()).map_or_else(
            || super::peers::cache_file(cache, name),
            |peer| super::peers::cache_file(&cache.join("paired"), &peer.key["nodekey:".len()..]),
        )
    }

    fn fetch(&self, name: &str) -> Fetch {
        let Some(peer) = self.peers.get(&name.to_ascii_lowercase()) else {
            return self.ssh.fetch(name);
        };
        let exe = self.root.join(bundle_name());
        let cmd = command(&exe, "fetch", &self.root);
        let Ok(input) = serde_json::to_vec(&peer.address) else {
            return Fetch::Failed(NoteCode::PeerFailed);
        };
        match run_captured_tree_capped_input(cmd, PEER_TIMEOUT, PEER_MAX_BYTES, input) {
            Ok(Some((_, true))) => Fetch::Failed(NoteCode::TooLarge),
            Ok(Some((out, false))) if out.status.success() && !out.stdout.trim().is_empty() => {
                Fetch::Lines(out.stdout)
            }
            Ok(None) => Fetch::Failed(NoteCode::Timeout),
            _ => Fetch::Failed(NoteCode::PeerFailed),
        }
    }
}

pub fn run(action: Action) -> Result<i32> {
    if matches!(action, Action::Notices) {
        print!(
            "{}\n{}",
            include_str!("../../../peer-helper/TAILCAT-LICENSE"),
            include_str!("../../../peer-helper/TAILSCALE-LICENSE")
        );
        return Ok(0);
    }
    let root = std::path::absolute(config::data_dir()?.join(DIR))?;
    match action {
        Action::Invite => {
            let helper = install_helper(&root)?;
            let invite = read_identity(&root, &helper)?;
            println!("{}", invite.address);
        }
        Action::Pair(name) => pair(&root, name)?,
        Action::Revoke(name) => revoke(&root, &name)?,
        Action::Refresh => refresh(&root)?,
        Action::Notices => unreachable!(),
    }
    Ok(0)
}

fn pair(root: &Path, name: String) -> Result<()> {
    if !config::is_valid_peer(&name)
        || super::settings::load()
            .peers
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&name))
    {
        return Err(Error::Usage(
            "use a peer name that does not match an SSH peer".into(),
        ));
    }
    let address = read_invitation()?;
    let helper = install_helper(root)?;
    let own = read_identity(root, &helper)?;
    let cmd = command(&helper, "peer-key", root);
    let key =
        run_captured_tree_capped_input(cmd, PEER_TIMEOUT, 1024, serde_json::to_vec(&address)?)?
            .filter(|(out, over)| !over && out.status.success())
            .map(|(out, _)| out.stdout.trim().to_string())
            .filter(|key| valid_key(key) && key != &own.key)
            .ok_or_else(|| {
                Error::Usage("invalid invitation or invitation from this profile".into())
            })?;

    crate::state::with_lock(&root.join("pairs.lock"), || {
        let mut peers = load(root)?;
        if peers
            .iter()
            .any(|p| p.key == key || p.name.eq_ignore_ascii_case(&name))
        {
            return Err(Error::Usage(
                "this peer identity or name is already paired".into(),
            ));
        }
        // Install with the previous allowlist first. A failed installation
        // leaves the new identity unauthorized.
        activate(root, &helper)?;
        peers.push(Peer { name, address, key });
        save(root, &peers)
    })?;
    println!("Peer paired. Stats sharing starts at login.");
    Ok(())
}

/// Update the listener for a paired profile after replacing the main exe.
/// Existing identities, allowlists and caches stay in the same directory.
pub fn refresh(root: &Path) -> Result<()> {
    if BUNDLE.is_empty() || !root.is_dir() {
        return Ok(());
    }
    let root = std::path::absolute(root)?;
    // The common stats path can skip the lock and login manager.
    if load(&root)?.is_empty()
        || (login::registered(&root)
            && registered_helper(&root)?.as_deref() == Some(bundle_name())
            && root.join(bundle_name()).is_file())
    {
        return Ok(());
    }
    crate::state::with_lock(&root.join("pairs.lock"), || {
        if !load(&root)?.is_empty() {
            let helper = install_helper(&root)?;
            activate(&root, &helper)?;
        }
        Ok(())
    })
}

fn registered_helper(root: &Path) -> Result<Option<String>> {
    match fs::read(root.join(ACTIVE_HELPER)) {
        Ok(data) => Ok(Some(serde_json::from_slice(&data)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn activate(root: &Path, helper: &Path) -> Result<()> {
    let active = registered_helper(root)?;
    if login::registered(root) && active.as_deref() == Some(bundle_name()) {
        return Ok(());
    }
    let old = if login::registered(root) {
        let name = active.as_deref().unwrap_or(legacy_name());
        // Only a file directly inside this profile can be a previous helper.
        if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name) {
            return Err(Error::Config(
                "invalid registered stats helper filename".into(),
            ));
        }
        login::remove(root)?;
        Some(root.join(name))
    } else {
        None
    };
    if let Err(error) = login::install(root, helper).and_then(|()| {
        crate::state::write_atomic_private(&root.join(ACTIVE_HELPER), &bundle_name())
    }) {
        let _ = login::remove(root);
        if let Some(old) = &old {
            let _ = login::install(root, old);
        }
        return Err(error);
    }
    if let Some(old) = old.filter(|old| old != helper) {
        // An old process may still have its image open on Windows. Leaving
        // the old file for uninstall does not block activating the new one.
        let _ = fs::remove_file(old);
    }
    Ok(())
}

fn revoke(root: &Path, name: &str) -> Result<()> {
    crate::state::with_lock(&root.join("pairs.lock"), || {
        let mut peers = load(root)?;
        let index = peers
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| Error::Usage("no paired peer with that name".into()))?;
        let peer = peers.remove(index);
        save(root, &peers)?;
        if peers.is_empty() {
            login::remove(root)?;
        }
        let cache = root
            .parent()
            .expect("stats peer dir has parent")
            .join(super::peers::CACHE_DIR)
            .join("paired");
        if let Some(key) = peer
            .key
            .strip_prefix("nodekey:")
            .filter(|_| valid_key(&peer.key))
        {
            let file = super::peers::cache_file(&cache, key);
            match fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    })?;
    println!("Peer revoked.");
    Ok(())
}

pub fn uninstall(root: &Path) -> Result<()> {
    let root = std::path::absolute(root)?;
    if root.is_dir() {
        save(&root, &[])?;
        login::remove(&root)?;
        remove_profile(&root)?;
    }
    Ok(())
}

fn remove_profile(root: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Task Scheduler can report a stopped task while Windows is
        // still releasing its executable image.
        for _ in 0..30 {
            match fs::remove_dir_all(root) {
                Ok(()) => return Ok(()),
                Err(e)
                    if e.kind() == io::ErrorKind::PermissionDenied
                        || e.raw_os_error() == Some(32) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(e) => return Err(e),
            }
        }
    }
    fs::remove_dir_all(root)
}

fn read_invitation() -> Result<String> {
    if io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password("Peer invitation: ")?
            .trim()
            .to_string());
    }
    use io::Read;
    let mut invitation = String::new();
    io::stdin().lock().take(8192).read_line(&mut invitation)?;
    Ok(invitation.trim().to_string())
}

fn read_identity(root: &Path, helper: &Path) -> Result<Invitation> {
    let cmd = command(helper, "identity", root);
    let (out, _) = run_captured_tree_capped(cmd, PEER_TIMEOUT, 8192)?
        .filter(|(out, over)| !over && out.status.success())
        .ok_or_else(|| Error::Config("could not initialize the stats peer identity".into()))?;
    Ok(serde_json::from_str(&out.stdout)?)
}

fn command(helper: &Path, action: &str, root: &Path) -> Command {
    let mut command = Command::new(helper);
    command
        .arg(action)
        .arg(root.join(IDENTITY))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut command);
    command
}

fn load(root: &Path) -> Result<Vec<Peer>> {
    match fs::read(root.join(PEERS)) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn save(root: &Path, peers: &[Peer]) -> Result<()> {
    crate::state::write_atomic_private(&root.join(PEERS), &peers)
}

fn valid_key(key: &str) -> bool {
    key.strip_prefix("nodekey:")
        .is_some_and(|value| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn legacy_name() -> &'static str {
    if cfg!(windows) {
        "kifune-peer.exe"
    } else {
        "kifune-peer"
    }
}

fn bundle_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let digest = ring::digest::digest(&ring::digest::SHA256, BUNDLE);
        let id: String = digest
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let suffix = if cfg!(windows) { ".exe" } else { "" };
        format!("kifune-peer-{id}{suffix}")
    })
}

fn install_helper(root: &Path) -> Result<PathBuf> {
    if BUNDLE.is_empty() {
        return Err(Error::Config(
            "this build has no bundled stats peer helper".into(),
        ));
    }
    if let Some(parent) = root.parent() {
        fs::create_dir_all(parent)?;
    }
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    match builder.create(root) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && root.is_dir() => {}
        Err(e) => return Err(e.into()),
    }
    let path = root.join(bundle_name());
    if path.is_file() {
        return Ok(path);
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o700);
    }
    let result = (|| -> io::Result<()> {
        options.open(&tmp)?.write_all(BUNDLE)?;
        fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result?;
    Ok(path)
}
