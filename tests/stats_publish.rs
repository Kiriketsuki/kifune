//! Tests of `kifune stats --publish` with a fake `gh`: create, update, a
//! token of the wrong account, no token, and the `--yes` gate.

mod card_support;

use std::path::Path;

use card_support::*;
use kifune::Error;
use kifune::commands::stats::card::publish_with;
use kifune::commands::stats::publish::CANNOT_RUN;
use kifune::config::{self, Config, layers};
use kifune::stats::card::CardData;
use serde_json::json;

const USER: &str = "octo-user";
const GIST: &str = "fedcba9876543210fedcba9876543210";

fn card() -> CardData {
    CardData {
        generated_at: NOW,
        tz_offset_min: 480,
        runs: 3,
        ..CardData::default()
    }
}

/// Writes a set-up config file in `dir`, with `gist` when it is set.
fn config_in(dir: &Path, gist: Option<&str>) -> Config {
    let mut values = layers::Values::new();
    values.insert("allowed_owners".into(), json!([USER]));
    values.insert("github_user".into(), json!(USER));
    if let Some(id) = gist {
        values.insert("stats_gist_id".into(), json!(id));
    }
    let path = dir.join(config::CONFIG_FILE);
    std::fs::write(&path, config::render_config(&path, &values).unwrap()).unwrap();
    read_back(dir)
}

fn read_back(dir: &Path) -> Config {
    let file = config::read_file_layer(dir).unwrap();
    let none = layers::Values::new();
    layers::merge(&file, &none, &none).unwrap().config
}

/// Every call names github.com, and no call holds the token in argv.
fn assert_calls_are_safe(gh: &FakeGh) {
    for c in gh.calls.borrow().iter() {
        let joined = c.args.join(" ");
        assert!(joined.contains("--hostname github.com"), "{joined}");
        assert!(!joined.contains(TOKEN), "{joined}");
    }
}

#[test]
fn the_first_publish_creates_one_secret_gist_and_saves_its_id() {
    let dir = temp_dir("publish-create");
    let cfg = config_in(&dir, None);
    let gh = FakeGh::new(USER);
    let url = publish_with(&gh, &card(), &cfg, true, &dir).unwrap();
    assert_eq!(
        url,
        format!(
            "https://gist.githubusercontent.com/{USER}/{}/raw/kifune-stats.svg",
            gh.new_id
        )
    );
    let writes = gh.writes();
    assert_eq!(writes.len(), 1);
    assert!(writes[0].args.contains(&"POST".to_string()));
    assert_eq!(writes[0].token.as_deref(), Some(TOKEN));
    let body: serde_json::Value = serde_json::from_str(&gh.bodies.borrow()[0]).unwrap();
    assert_eq!(body["public"], json!(false));
    assert!(body["files"]["kifune-stats.svg"]["content"].is_string());
    assert_eq!(
        read_back(&dir).stats_gist_id.as_deref(),
        Some(gh.new_id.as_str())
    );
    assert_calls_are_safe(&gh);
}

#[test]
fn a_stored_gist_is_updated_in_place() {
    let dir = temp_dir("publish-update");
    let cfg = config_in(&dir, Some(GIST));
    let mut gh = FakeGh::new(USER);
    gh.gists = vec![(GIST.into(), USER.into())];
    let url = publish_with(&gh, &card(), &cfg, false, &dir).unwrap();
    assert!(
        url.ends_with(&format!("/{GIST}/raw/kifune-stats.svg")),
        "{url}"
    );
    let writes = gh.writes();
    assert_eq!(writes.len(), 1);
    assert!(writes[0].args.contains(&"PATCH".to_string()));
    assert!(writes[0].args.contains(&format!("gists/{GIST}")));
    let body: serde_json::Value = serde_json::from_str(&gh.bodies.borrow()[0]).unwrap();
    assert!(
        body.get("public").is_none(),
        "an update keeps the gist secret"
    );
    assert_calls_are_safe(&gh);
}

#[test]
fn a_token_of_another_account_writes_nothing() {
    let dir = temp_dir("publish-wrong");
    let cfg = config_in(&dir, None);
    let mut gh = FakeGh::new(USER);
    gh.login = "work-account".into();
    let err = publish_with(&gh, &card(), &cfg, true, &dir).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("publishes only to octo-user"), "{msg}");
    assert!(!msg.contains(TOKEN), "{msg}");
    assert!(gh.writes().is_empty());
    assert_eq!(read_back(&dir).stats_gist_id, None);
}

#[test]
fn a_stored_gist_of_another_account_writes_nothing() {
    let dir = temp_dir("publish-owner");
    let cfg = config_in(&dir, Some(GIST));
    let mut gh = FakeGh::new(USER);
    gh.gists = vec![(GIST.into(), "someone-else".into())];
    let err = publish_with(&gh, &card(), &cfg, false, &dir).unwrap_err();
    assert!(
        err.to_string().contains("does not belong to octo-user"),
        "{err}"
    );
    assert!(gh.writes().is_empty());
}

#[test]
fn a_missing_stored_gist_is_not_replaced() {
    let dir = temp_dir("publish-gone");
    let cfg = config_in(&dir, Some(GIST));
    let gh = FakeGh::new(USER);
    let err = publish_with(&gh, &card(), &cfg, true, &dir).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("HTTP 404") && msg.contains("remove stats_gist_id"),
        "{msg}"
    );
    assert!(gh.writes().is_empty());
}

#[test]
fn no_token_gives_a_fix_line_and_writes_nothing() {
    let dir = temp_dir("publish-notoken");
    let cfg = config_in(&dir, None);
    let mut gh = FakeGh::new(USER);
    gh.signed_in = vec!["work-account".into()];
    let err = publish_with(&gh, &card(), &cfg, true, &dir).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains(
            "gh has no token for octo-user on github.com. Fix: gh auth login --hostname github.com"
        ),
        "{msg}"
    );
    assert_eq!(gh.calls.borrow().len(), 1, "only the token read ran");
    assert!(
        gh.calls.borrow()[0]
            .args
            .ends_with(&["--user".into(), USER.into()])
    );
}

#[test]
fn a_new_gist_needs_yes() {
    let dir = temp_dir("publish-yes");
    let cfg = config_in(&dir, None);
    let gh = FakeGh::new(USER);
    let err = publish_with(&gh, &card(), &cfg, false, &dir).unwrap_err();
    assert!(matches!(err, Error::Usage(_)), "{err}");
    assert!(err.to_string().contains("--yes"));
    assert!(gh.calls.borrow().is_empty());
}

#[test]
fn no_github_user_refuses_before_gh() {
    let dir = temp_dir("publish-nouser");
    let gh = FakeGh::new(USER);
    let err = publish_with(&gh, &card(), &Config::default(), true, &dir).unwrap_err();
    assert!(err.to_string().contains("github_user is not set"), "{err}");
    assert!(gh.calls.borrow().is_empty());
}

#[test]
fn a_failed_id_save_names_the_id_and_the_fix() {
    let dir = temp_dir("publish-nosave");
    // No config file in `dir`, so the save fails after the create.
    let cfg = Config {
        github_user: USER.into(),
        ..Config::default()
    };
    let gh = FakeGh::new(USER);
    let err = publish_with(&gh, &card(), &cfg, true, &dir).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains(&gh.new_id) && msg.contains("stats_gist_id"),
        "{msg}"
    );
    assert!(msg.contains("second gist"), "{msg}");
}

#[test]
fn the_body_goes_on_stdin_and_no_temp_file_exists() {
    let dir = temp_dir("publish-stdin");
    let cfg = config_in(&dir, None);
    let gh = FakeGh::new(USER);
    publish_with(&gh, &card(), &cfg, true, &dir).unwrap();
    let writes = gh.writes();
    let args = &writes[0].args;
    let i = args.iter().position(|a| a == "--input").unwrap();
    assert_eq!(args[i + 1], "-");
    assert_eq!(gh.bodies.borrow().len(), 1);
    let left: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("gist"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_gh_that_does_not_start_says_so() {
    let dir = temp_dir("publish-spawn");
    let cfg = config_in(&dir, None);
    let mut gh = FakeGh::new(USER);
    gh.spawn_fails = true;
    let msg = publish_with(&gh, &card(), &cfg, true, &dir)
        .unwrap_err()
        .to_string();
    assert!(msg.contains("cannot run gh"), "{msg}");
    assert!(!msg.contains("no token"), "{msg}");
}

#[test]
fn a_gh_that_stops_after_the_token_read_says_so() {
    let dir = temp_dir("publish-api-spawn");
    let cfg = config_in(&dir, Some(GIST));
    let mut gh = FakeGh::new(USER);
    gh.gists = vec![(GIST.into(), USER.into())];
    gh.api_spawn_fails = true;
    let err = publish_with(&gh, &card(), &cfg, false, &dir).unwrap_err();
    assert!(matches!(&err, Error::Config(m) if m == CANNOT_RUN), "{err}");
    let msg = err.to_string();
    assert!(!msg.contains(TOKEN), "{msg}");
    assert!(!msg.contains("spawn failed"), "{msg}");
    assert!(gh.writes().is_empty());
}
