//! The one-time move from the v1 `~/.kifune` dir to the platform dirs.

mod config_support;

use config_support::TempDir;
use kifune::config::{self, CONFIG_FILE, migrate};
use kifune::paths::Dirs;
use kifune::state::STATE_FILE;

const V1_CONFIG: &str = r#"{"allowed_owners": ["octo-user"], "github_user": "octo-user"}"#;
const STATE: &str = r#"{"version": 1, "sandboxes": []}"#;
const KEY: &str = concat!("boat", "_legacykeyvalue1234");

struct Rig {
    tmp: TempDir,
    dirs: Dirs,
}

impl Rig {
    fn new(tag: &str) -> Rig {
        let tmp = TempDir::new(tag);
        let dirs = Dirs {
            config: tmp.path().join("cfg").join("kifune"),
            data: tmp.path().join("data").join("kifune"),
            legacy: Some(tmp.path().join(".kifune")),
            overridden: false,
        };
        Rig { tmp, dirs }
    }

    fn legacy(&self, file: &str, text: &str) {
        self.tmp.write(&format!(".kifune/{file}"), text);
    }
}

#[test]
fn moves_config_and_state_once_and_leaves_the_key() {
    let rig = Rig::new("mig-full");
    rig.legacy(CONFIG_FILE, V1_CONFIG);
    rig.legacy(STATE_FILE, STATE);
    rig.legacy("api-key", KEY);

    let lines = migrate::migrate_legacy(&rig.dirs).unwrap();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("kifune: moved config from ~/.kifune to "))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("kifune: moved state from ~/.kifune to "))
    );

    let new_config = rig.dirs.config.join(CONFIG_FILE);
    assert_eq!(std::fs::read_to_string(&new_config).unwrap(), V1_CONFIG);
    assert_eq!(
        std::fs::read_to_string(rig.dirs.data.join(STATE_FILE)).unwrap(),
        STATE
    );
    let legacy = rig.dirs.legacy.clone().unwrap();
    assert!(!legacy.join(CONFIG_FILE).exists());
    assert!(!legacy.join(STATE_FILE).exists());
    assert_eq!(
        rig.tmp.read(".kifune/api-key"),
        KEY,
        "the key stays for init"
    );

    // Idempotent: a second run moves nothing and prints nothing.
    assert!(migrate::migrate_legacy(&rig.dirs).unwrap().is_empty());

    // The moved v1 file then upgrades to v2 on load.
    let r = config::resolve_in(&rig.dirs.config, &|_| None, &[]).unwrap();
    assert!(r.initialised);
    assert!(r.config.gh_signin);
}

#[test]
fn state_only_legacy_dir_moves_state_and_then_stays_quiet() {
    let rig = Rig::new("mig-state");
    rig.legacy(STATE_FILE, STATE);
    rig.legacy("api-key", KEY);
    let lines = migrate::migrate_legacy(&rig.dirs).unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(rig.dirs.data.join(STATE_FILE).exists());
    assert!(!rig.dirs.config.join(CONFIG_FILE).exists());
    assert!(migrate::migrate_legacy(&rig.dirs).unwrap().is_empty());
}

#[test]
fn never_overwrites_a_file_in_the_new_dirs() {
    let rig = Rig::new("mig-keep");
    rig.legacy(STATE_FILE, STATE);
    rig.tmp.write("data/kifune/state.json", "new");
    rig.legacy(CONFIG_FILE, V1_CONFIG);
    let lines = migrate::migrate_legacy(&rig.dirs).unwrap();
    assert_eq!(lines.len(), 1, "only the config moves: {lines:?}");
    assert_eq!(rig.tmp.read("data/kifune/state.json"), "new");
    assert_eq!(rig.tmp.read(".kifune/state.json"), STATE);
}

#[test]
fn an_existing_new_config_stops_the_migration() {
    let rig = Rig::new("mig-done");
    rig.tmp.write("cfg/kifune/config.json", "{}");
    rig.legacy(CONFIG_FILE, V1_CONFIG);
    rig.legacy(STATE_FILE, STATE);
    assert!(migrate::migrate_legacy(&rig.dirs).unwrap().is_empty());
    assert_eq!(rig.tmp.read(".kifune/config.json"), V1_CONFIG);
}

#[test]
fn kifune_home_turns_the_migration_off() {
    let rig = Rig::new("mig-home");
    rig.legacy(CONFIG_FILE, V1_CONFIG);
    let dirs = Dirs {
        overridden: true,
        ..rig.dirs.clone()
    };
    assert!(migrate::migrate_legacy(&dirs).unwrap().is_empty());
    let dirs = Dirs {
        legacy: None,
        ..rig.dirs.clone()
    };
    assert!(migrate::migrate_legacy(&dirs).unwrap().is_empty());
    assert_eq!(rig.tmp.read(".kifune/config.json"), V1_CONFIG);
}

#[test]
fn missing_legacy_dir_does_nothing() {
    let rig = Rig::new("mig-none");
    assert!(migrate::migrate_legacy(&rig.dirs).unwrap().is_empty());
    assert!(!rig.dirs.config.exists());
}

#[test]
fn legacy_key_file_reads_trimmed_and_blank_is_none() {
    let tmp = TempDir::new("mig-key");
    assert_eq!(config::legacy_key_file(tmp.path()).unwrap(), None);
    tmp.write("api-key", &format!("  {KEY}\r\n"));
    assert_eq!(
        config::legacy_key_file(tmp.path()).unwrap().as_deref(),
        Some(KEY)
    );
    tmp.write("api-key", " \n");
    assert_eq!(config::legacy_key_file(tmp.path()).unwrap(), None);
}
