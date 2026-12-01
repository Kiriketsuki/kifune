//! Runs every T3 output parser over the fixtures of each supported version.
//!
//! Each folder under `tests/fixtures/t3/` holds the output of one T3 build,
//! and its name is the exact version. A new folder adds coverage with no
//! code change. T6 captured 0.1.13 and 0.1.14-nightly.20261201.5530 on a
//! boat sandbox. The pairing credential in each folder reads "REDACTED".

use std::fs;
use std::path::{Path, PathBuf};

use kifune::bootstrap::remote::{installed_version_matches, parse_credential, parse_project};
use kifune::reaper::parse_probe;
use kifune::t3::version;
use kifune::t3::{parse_env_list, parse_version};

/// The files that every version folder must hold.
const REQUIRED: [&str; 6] = [
    "version.txt",
    "environment-list.json",
    "auth-pairing-create.json",
    "project-add.txt",
    "thread-list-empty-by-id.json",
    "thread-list-empty-by-path.json",
];

/// The help texts and the flags in them that kifune command lines use.
const HELP_FLAGS: [(&str, &[&str]); 6] = [
    (
        "help-environment-link.txt",
        &["t3 environment link", "--pairing-code", "--access"],
    ),
    ("help-environment-list.txt", &["--json"]),
    ("help-environment-unlink.txt", &["t3 environment unlink"]),
    (
        "help-auth-pairing-create.txt",
        &["t3 auth pairing create", "--json", "--ttl", "--label"],
    ),
    ("help-project-add.txt", &["t3 project add", "--title"]),
    ("help-thread-list.txt", &["--project", "--json"]),
];

/// The access modes that config accepts for `t3_access`. Each must stay a
/// choice of `--access`.
const ACCESS_MODES: [&str; 5] = [
    "read-only",
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];

fn version_dirs() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/t3");
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(
        dirs.len() >= 2,
        "want at least two version folders: {dirs:?}"
    );
    dirs
}

fn read(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn name_of(dir: &Path) -> String {
    dir.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn every_folder_holds_the_required_files() {
    for dir in version_dirs() {
        for file in REQUIRED.iter().chain(HELP_FLAGS.iter().map(|(f, _)| f)) {
            assert!(dir.join(file).is_file(), "{} lacks {file}", dir.display());
        }
    }
}

#[test]
fn version_txt_matches_the_folder_and_is_supported() {
    for dir in version_dirs() {
        let name = name_of(&dir);
        let text = read(&dir, "version.txt");
        let parsed = parse_version(&text).unwrap();
        assert_eq!(parsed, name);
        assert!(installed_version_matches(&text, &name), "{name}");
        assert!(
            version::check(&parsed).is_ok(),
            "{name} is outside the range"
        );
    }
}

#[test]
fn environment_list_parses() {
    for dir in version_dirs() {
        let envs = parse_env_list(&read(&dir, "environment-list.json"));
        assert!(envs.is_ok(), "{}: {envs:?}", name_of(&dir));
    }
}

#[test]
fn pairing_json_gives_the_redacted_credential() {
    for dir in version_dirs() {
        let out = read(&dir, "auth-pairing-create.json");
        assert_eq!(
            parse_credential(&out).as_deref(),
            Some("REDACTED"),
            "{}",
            name_of(&dir)
        );
    }
}

#[test]
fn project_add_line_parses() {
    for dir in version_dirs() {
        let (id, path) = parse_project(&read(&dir, "project-add.txt"))
            .unwrap_or_else(|| panic!("{}: no project line", name_of(&dir)));
        assert_eq!(id.len(), 36, "{id}");
        assert_eq!(path, "/home/user/work/sample-repo");
    }
}

/// Runs the reaper parser over every `thread-list-*.json` in the folder.
/// An empty list gives no threads. A non-empty list must parse.
#[test]
fn every_thread_list_parses() {
    for dir in version_dirs() {
        let lists: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                let n = p.file_name().unwrap().to_string_lossy();
                n.starts_with("thread-list-") && n.ends_with(".json")
            })
            .collect();
        assert!(lists.len() >= 2, "{}", dir.display());
        for path in lists {
            let text = fs::read_to_string(&path).unwrap();
            let probe = parse_probe(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            if text.trim() == "[]" {
                assert_eq!(probe.threads, 0, "{}", path.display());
            }
        }
    }
}

#[test]
fn help_texts_still_offer_the_flags_kifune_uses() {
    for dir in version_dirs() {
        for (file, flags) in HELP_FLAGS {
            let text = read(&dir, file);
            for flag in flags {
                assert!(text.contains(flag), "{}/{file} lacks {flag}", name_of(&dir));
            }
        }
        let link = read(&dir, "help-environment-link.txt");
        for mode in ACCESS_MODES {
            assert!(
                link.contains(mode),
                "{}: --access lacks {mode}",
                name_of(&dir)
            );
        }
    }
}
