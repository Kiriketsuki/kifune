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

/// Issue #10: a write run removes the legacy dir once it is empty.
#[test]
fn a_move_that_empties_the_legacy_dir_removes_it() {
    let rig = Rig::new("mig-empty");
    rig.legacy(CONFIG_FILE, V1_CONFIG);
    rig.legacy(STATE_FILE, STATE);
    let lines = migrate::migrate_legacy(&rig.dirs).unwrap();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[2], "kifune: removed the empty legacy dir ~/.kifune");
    assert!(!rig.dirs.legacy.clone().unwrap().exists());
    assert!(migrate::migrate_legacy(&rig.dirs).unwrap().is_empty());
}

/// Kifune 0.1.0 moved the files and left the empty dir. The next write run
/// removes it, though no file moves.
#[test]
fn an_empty_legacy_dir_from_an_earlier_move_goes() {
    let rig = Rig::new("mig-stray");
    rig.tmp.write("cfg/kifune/config.json", "{}");
    std::fs::create_dir_all(rig.dirs.legacy.clone().unwrap()).unwrap();
    assert_eq!(
        migrate::legacy_notes(&rig.dirs),
        [format!(
            "the empty legacy dir {} is still there",
            rig.dirs.legacy.clone().unwrap().display()
        )]
    );
    let lines = migrate::migrate_legacy(&rig.dirs).unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(!rig.dirs.legacy.clone().unwrap().exists());
    assert!(migrate::legacy_notes(&rig.dirs).is_empty());
}

#[test]
fn kifune_home_keeps_an_empty_legacy_dir() {
    let rig = Rig::new("mig-home-empty");
    let legacy = rig.dirs.legacy.clone().unwrap();
    std::fs::create_dir_all(&legacy).unwrap();
    let dirs = Dirs {
        overridden: true,
        ..rig.dirs.clone()
    };
    assert!(migrate::migrate_legacy(&dirs).unwrap().is_empty());
    assert!(migrate::legacy_notes(&dirs).is_empty());
    assert!(legacy.is_dir());
}

/// A read-only run reads each pending file in the legacy dir and lists it.
#[test]
fn read_only_view_points_at_the_pending_legacy_files() {
    let rig = Rig::new("mig-view");
    rig.legacy(CONFIG_FILE, V1_CONFIG);
    rig.legacy(STATE_FILE, STATE);
    let legacy = rig.dirs.legacy.clone().unwrap();
    let view = migrate::read_only_view(&rig.dirs);
    assert_eq!(view.config, legacy);
    assert_eq!(view.data, legacy);
    assert_eq!(view.legacy, rig.dirs.legacy);
    let notes = migrate::legacy_notes(&rig.dirs);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[1].starts_with("the config is still in the legacy dir "));

    // After the move, the view is the new dirs and no note is left.
    migrate::migrate_legacy(&rig.dirs).unwrap();
    assert_eq!(migrate::read_only_view(&rig.dirs), rig.dirs);
    assert!(migrate::legacy_notes(&rig.dirs).is_empty());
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

const V2_INIT: &str = r#"{"version": 2, "allowed_owners": ["octo-user"], "github_user": "octo-user", "idle_minutes": 20}"#;

fn fixed(id: &'static str) -> impl Fn() -> kifune::Result<String> {
    move || Ok(id.to_string())
}

fn file_id(dir: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(CONFIG_FILE)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v["install_id"].as_str().map(str::to_string)
}

#[test]
fn a_set_up_file_without_an_install_id_gets_one_once() {
    let tmp = TempDir::new("mig-id");
    tmp.write(CONFIG_FILE, V2_INIT);
    let got = config::ensure_install_id(tmp.path(), &fixed("0123456789abcdef")).unwrap();
    assert_eq!(got.as_deref(), Some("0123456789abcdef"));
    let text = std::fs::read_to_string(tmp.path().join(CONFIG_FILE)).unwrap();
    assert!(text.contains("\"idle_minutes\": 20"), "{text}");
    let again = config::ensure_install_id(tmp.path(), &fixed("fedcba9876543210")).unwrap();
    assert_eq!(again, None);
    assert_eq!(
        std::fs::read_to_string(tmp.path().join(CONFIG_FILE)).unwrap(),
        text
    );
    let r = config::resolve_in(tmp.path(), &|_| None, &[]).unwrap();
    assert_eq!(r.config.install_id, "0123456789abcdef");
}

#[test]
fn install_id_migration_skips_missing_and_v1_files() {
    let none = TempDir::new("mig-id-none");
    assert_eq!(
        config::ensure_install_id(none.path(), &fixed("0123456789abcdef")).unwrap(),
        None
    );
    assert!(!none.path().join(CONFIG_FILE).exists());
    let v1 = TempDir::new("mig-id-v1");
    v1.write(CONFIG_FILE, V1_CONFIG);
    assert_eq!(
        config::ensure_install_id(v1.path(), &fixed("0123456789abcdef")).unwrap(),
        None
    );
    assert_eq!(
        std::fs::read_to_string(v1.path().join(CONFIG_FILE)).unwrap(),
        V1_CONFIG
    );
}

#[test]
fn install_id_migration_keeps_an_existing_id() {
    let tmp = TempDir::new("mig-id-keep");
    let text = r#"{"version": 2, "install_id": "abcdef0123456789"}"#;
    tmp.write(CONFIG_FILE, text);
    let got = config::ensure_install_id(tmp.path(), &fixed("0123456789abcdef")).unwrap();
    assert_eq!(got, None);
    assert_eq!(file_id(tmp.path()).as_deref(), Some("abcdef0123456789"));
}

#[test]
fn racing_processes_agree_on_one_install_id() {
    let tmp = TempDir::new("mig-id-race");
    tmp.write(CONFIG_FILE, V2_INIT);
    let dir = tmp.path().to_path_buf();
    let handles: Vec<_> = (0..8u64)
        .map(|n| {
            let dir = dir.clone();
            std::thread::spawn(move || {
                let make = move || Ok(format!("{n:016x}"));
                config::ensure_install_id(&dir, &make).unwrap()
            })
        })
        .collect();
    let written: Vec<String> = handles
        .into_iter()
        .filter_map(|h| h.join().unwrap())
        .collect();
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(file_id(&dir), Some(written[0].clone()));
}

#[test]
fn add_install_id_is_pure_and_keeps_other_keys() {
    let path = std::path::Path::new(CONFIG_FILE);
    let file = config::layers::parse_file(V2_INIT, path).unwrap();
    let (layer, text) = migrate::add_install_id(&file, "0123456789abcdef", "https://x/s.json")
        .unwrap()
        .unwrap();
    assert_eq!(layer.values["install_id"], "0123456789abcdef");
    assert_eq!(layer.values["idle_minutes"], 20);
    assert!(
        text.ends_with("\"install_id\": \"0123456789abcdef\"\n}\n"),
        "{text}"
    );
}

#[test]
fn a_bad_install_id_names_the_key() {
    let path = std::path::Path::new(CONFIG_FILE);
    let file = config::layers::parse_file(r#"{"version": 2, "install_id": "NOPE"}"#, path).unwrap();
    let none = config::layers::Values::new();
    let err = config::layers::merge(&file, &none, &none).unwrap_err();
    assert!(err.to_string().contains("install_id"), "{err}");
}

#[test]
fn plan_lists_the_moves_and_changes_no_file() {
    let rig = Rig::new("plan");
    rig.legacy(CONFIG_FILE, V1_CONFIG);
    rig.legacy(STATE_FILE, STATE);
    let lines = migrate::plan_legacy(&rig.dirs);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[0].starts_with("kifune: would move state from ~/.kifune to "));
    assert!(lines[1].starts_with("kifune: would move config from ~/.kifune to "));
    assert_eq!(
        lines[2],
        "kifune: would remove the empty legacy dir ~/.kifune"
    );
    let legacy = rig.dirs.legacy.clone().unwrap();
    assert!(legacy.join(CONFIG_FILE).is_file());
    assert!(legacy.join(STATE_FILE).is_file());
    assert!(!rig.dirs.config.join(CONFIG_FILE).exists());
    assert!(!rig.dirs.data.join(STATE_FILE).exists());
    // The real run then moves exactly what the plan listed.
    let moved = migrate::migrate_legacy(&rig.dirs).unwrap();
    let planned: Vec<String> = lines
        .iter()
        .map(|l| {
            l.replace("would move", "moved")
                .replace("would remove", "removed")
        })
        .collect();
    assert_eq!(moved, planned);
}

#[test]
fn plan_is_empty_when_nothing_would_move() {
    let rig = Rig::new("plan-empty");
    assert!(migrate::plan_legacy(&rig.dirs).is_empty());
}
