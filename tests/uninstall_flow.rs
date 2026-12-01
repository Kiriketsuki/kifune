//! `kifune uninstall` on fakes. Each test runs `init` on a fake machine
//! first, so uninstall meets the state that init leaves.

mod init_support;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use init_support::{World, scripted};
use kifune::boatcli::{BoatCli, BoatEnv, KeyInfo, MintedKey};
use kifune::clients::{Entry, McpClient};
use kifune::commands::uninstall::{Deps, Options, run_with};
use kifune::error::{Error, Result};
use kifune::paths::Dirs;
use kifune::secrets::{BOAT_API_KEY, SecretStore};

/// A boat CLI that wraps the fake and can refuse the revoke.
struct Wrapped<'a> {
    inner: &'a dyn BoatCli,
    signed_in: bool,
    revoke_fails: bool,
}

impl BoatCli for Wrapped<'_> {
    fn signed_in(&self) -> Result<bool> {
        Ok(self.signed_in)
    }
    fn login(&self) -> Result<()> {
        panic!("uninstall never signs in")
    }
    fn environments(&self) -> Result<Vec<BoatEnv>> {
        self.inner.environments()
    }
    fn create_environment(&self, _: &str) -> Result<()> {
        panic!("uninstall never creates an environment")
    }
    fn configure_environment(&self, _: &str) -> Result<()> {
        panic!("uninstall never sets an environment")
    }
    fn create_key(&self, _: &str, _: &str) -> Result<MintedKey> {
        panic!("uninstall never mints")
    }
    fn list_keys(&self) -> Result<Vec<KeyInfo>> {
        self.inner.list_keys()
    }
    fn revoke_key(&self, id: &str) -> Result<()> {
        if self.revoke_fails {
            return Err(Error::Config(
                "boat api-key revoke exited with 1: denied".into(),
            ));
        }
        self.inner.revoke_key(id)
    }
}

/// How the boat CLI looks to one uninstall run.
#[derive(Clone, Copy)]
enum Boat {
    SignedIn,
    SignedOut,
    Missing,
    RevokeFails,
}

struct Ran {
    code: i32,
    out: String,
    asked: u32,
}

/// The kifune dirs of the fake machine. The data and legacy dirs exist
/// with a file each.
fn dirs(w: &World) -> Dirs {
    let data = w.dir.path().join("data").join("kifune");
    let legacy = w.dir.path().join("home").join(".kifune");
    for d in [&data, &legacy] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("state.json"), b"{}").unwrap();
    }
    Dirs {
        config: w.config_dir(),
        data,
        legacy: Some(legacy),
        overridden: false,
    }
}

fn uninstall(w: &World, d: Dirs, opts: Options, boat: Boat, answer: bool) -> Ran {
    let wrapped = Wrapped {
        inner: &w.boat,
        signed_in: !matches!(boat, Boat::SignedOut),
        revoke_fails: matches!(boat, Boat::RevokeFails),
    };
    let mut asked = 0;
    let mut confirm = |_: &str| -> Result<bool> {
        asked += 1;
        Ok(answer)
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = {
        let mut deps = Deps {
            dirs: d,
            store: &w.store,
            boat_cli: (!matches!(boat, Boat::Missing)).then_some(&wrapped as &dyn BoatCli),
            clients: vec![&w.claude as &dyn McpClient, &w.codex],
            exe: w.exe.clone(),
            confirm: &mut confirm,
            out: &mut out,
            err: &mut err,
        };
        run_with(opts, &mut deps)
    };
    let mut out = String::from_utf8(out).unwrap();
    out.push_str(&String::from_utf8(err).unwrap());
    Ran { code, out, asked }
}

fn yes() -> Options {
    Options {
        yes: true,
        print_plan: false,
    }
}

fn set_up(tag: &str) -> World {
    let w = World::new(tag);
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 0, "{}\n{}", r.out, r.err);
    assert!(w.claude.get().unwrap().is_some());
    w
}

/// Spec scenario "uninstall".
#[test]
fn uninstall_yes_removes_entries_revokes_the_key_and_deletes_the_dirs() {
    let w = set_up("spec");
    let d = dirs(&w);
    let (data, legacy) = (d.data.clone(), d.legacy.clone().unwrap());
    let minted = w.store.key().unwrap();
    let r = uninstall(&w, d, yes(), Boat::SignedIn, false);
    assert_eq!(r.code, 0, "{}", r.out);
    assert_eq!(r.asked, 0, "--yes asks nothing");
    assert!(
        w.claude.get().unwrap().is_none(),
        "claude mcp get kifune fails"
    );
    assert!(w.codex.get().unwrap().is_none());
    assert_eq!(*w.boat.revoked.borrow(), vec!["key-100".to_string()]);
    assert!(
        w.boat.verify(&minted).is_err(),
        "boat no longer accepts the key"
    );
    assert_eq!(w.store.get(BOAT_API_KEY).unwrap(), None);
    assert!(!w.config_dir().exists(), "{}", r.out);
    assert!(!data.exists() && !legacy.exists(), "{}", r.out);
    for want in [
        "uninstall: mcp claude: changed (removed the kifune entry)",
        "uninstall: boat key: changed (revoked key-100 (kifune-100))",
        "uninstall: secret store: changed (deleted boat-api-key from the memory store)",
        "uninstall: data dir: changed (deleted ",
        "uninstall: binary: kept (",
        "uninstall: done.",
    ] {
        assert!(r.out.contains(want), "missing {want:?} in\n{}", r.out);
    }
    assert!(!r.out.contains(&minted), "the key never prints");
}

#[test]
fn a_foreign_entry_stays_and_is_named() {
    let w = set_up("foreign");
    let other = Entry {
        command: "/usr/local/bin/other-kifune".into(),
        args: vec!["mcp".into()],
    };
    *w.claude.entry.borrow_mut() = Some(other.clone());
    let r = uninstall(&w, dirs(&w), yes(), Boat::SignedIn, false);
    assert_eq!(r.code, 0, "{}", r.out);
    assert_eq!(w.claude.get().unwrap(), Some(other));
    assert_eq!(w.claude.removes.get(), 0);
    assert!(
        r.out.contains("uninstall: mcp claude: skipped (the kifune entry starts /usr/local/bin/other-kifune mcp, not this kifune."),
        "{}",
        r.out
    );
    assert!(w.codex.get().unwrap().is_none());
}

#[test]
fn without_a_signed_in_boat_cli_it_prints_the_manual_command() {
    for boat in [Boat::Missing, Boat::SignedOut] {
        let w = set_up("manual");
        let minted = w.store.key().unwrap();
        let r = uninstall(&w, dirs(&w), yes(), boat, false);
        assert_eq!(r.code, 0, "{}", r.out);
        assert!(w.boat.revoked.borrow().is_empty());
        let last_four = &minted[minted.len() - 4..];
        let manual = format!("boat api-key revoke <id> for the key that ends in {last_four}");
        assert!(r.out.contains(&manual), "{}", r.out);
        assert_eq!(w.store.key(), None, "the stored key still goes");
        assert!(!w.config_dir().exists());
    }
}

/// A v1 machine: the key lives only in `~/.kifune/api-key`. The dir step
/// deletes that file, so uninstall must revoke its key first.
#[test]
fn a_legacy_key_file_is_revoked_before_its_dir_goes() {
    let w = set_up("legacy");
    let minted = w.store.key().unwrap();
    w.store.delete(BOAT_API_KEY).unwrap();
    let d = dirs(&w);
    let legacy = d.legacy.clone().unwrap();
    std::fs::write(
        legacy.join("api-key"),
        format!(
            "{minted}
"
        ),
    )
    .unwrap();
    let r = uninstall(&w, d, yes(), Boat::SignedIn, false);
    assert_eq!(r.code, 0, "{}", r.out);
    assert_eq!(*w.boat.revoked.borrow(), vec!["key-100".to_string()]);
    assert!(!legacy.exists(), "{}", r.out);
    assert!(!r.out.contains(&minted));
}

#[test]
fn a_failed_revoke_goes_on_and_exits_one() {
    let w = set_up("revoke");
    let r = uninstall(&w, dirs(&w), yes(), Boat::RevokeFails, false);
    assert_eq!(r.code, 1, "{}", r.out);
    assert!(
        r.out
            .contains("Revoke it by hand: boat api-key revoke key-100"),
        "{}",
        r.out
    );
    assert!(!w.config_dir().exists(), "later steps still run");
    assert!(r.out.contains("uninstall: done with errors."), "{}", r.out);
}

#[test]
fn print_plan_changes_nothing() {
    let w = set_up("plan");
    let d = dirs(&w);
    let data = d.data.clone();
    let opts = Options {
        yes: false,
        print_plan: true,
    };
    let r = uninstall(&w, d, opts, Boat::SignedIn, false);
    assert_eq!(r.code, 0, "{}", r.out);
    assert_eq!(r.asked, 0);
    assert!(r.out.contains("uninstall: plan only."), "{}", r.out);
    assert!(
        r.out
            .contains("uninstall: mcp claude: would remove the kifune entry")
    );
    assert!(r.out.contains("uninstall: boat key: would revoke key-100"));
    assert!(
        r.out
            .contains("would delete boat-api-key from the memory store")
    );
    assert!(w.claude.get().unwrap().is_some());
    assert!(w.boat.revoked.borrow().is_empty());
    assert!(w.store.key().is_some());
    assert!(w.config_dir().exists() && data.exists());
}

#[test]
fn a_no_at_the_prompt_changes_nothing() {
    let w = set_up("declined");
    let r = uninstall(&w, dirs(&w), Options::default(), Boat::SignedIn, false);
    assert_eq!(r.code, 2, "{}", r.out);
    assert_eq!(r.asked, 1);
    assert!(w.store.key().is_some() && w.config_dir().exists());
    let r = uninstall(&w, dirs(&w), Options::default(), Boat::SignedIn, true);
    assert_eq!(r.code, 0, "{}", r.out);
    assert!(!w.config_dir().exists());
}

#[test]
fn a_kifune_home_dir_loses_only_the_kifune_files() {
    let w = set_up("home");
    let home = w.dir.path().join("my-home");
    std::fs::create_dir_all(home.join("secrets")).unwrap();
    for f in ["config.json", "state.json", "state.lock", "notes.txt"] {
        std::fs::write(home.join(f), b"x").unwrap();
    }
    std::fs::write(home.join("secrets").join(BOAT_API_KEY), b"x").unwrap();
    // The peer cache of kifune stats goes too.
    std::fs::create_dir_all(home.join("peers")).unwrap();
    std::fs::write(home.join("peers").join("kiwork.jsonl"), b"x").unwrap();
    let d = Dirs {
        config: home.clone(),
        data: home.clone(),
        legacy: None,
        overridden: true,
    };
    let r = uninstall(&w, d, yes(), Boat::SignedIn, false);
    assert_eq!(r.code, 0, "{}", r.out);
    let left: Vec<String> = std::fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, vec!["notes.txt".to_string()], "{}", r.out);
    assert!(r.out.contains("Other files stay"), "{}", r.out);
}

fn exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_kifune"))
}

/// The live binary refuses without a terminal and without `--yes`, before
/// it reads any store or runs any client.
#[test]
fn no_terminal_without_yes_exits_two() {
    let home = std::env::temp_dir().join(format!("kifune-uninstall-tty-{}", std::process::id()));
    let out = Command::new(exe())
        .arg("uninstall")
        .env("KIFUNE_HOME", &home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("Use --yes in scripts"), "{err}");
    assert!(!Path::new(&home).exists());
}
