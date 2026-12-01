//! `kifune init` on fakes: idempotency, the gates, the key paths, the MCP
//! entries and `--print-plan`.

mod init_support;

use init_support::{FakeClient, World, install_id, scripted, secret};
use kifune::boatcli::BoatEnv;
use kifune::clients::Entry;
use kifune::commands::init::Options;

fn env_ok(name: &str) -> BoatEnv {
    BoatEnv {
        id: format!("env-{name}"),
        name: name.into(),
        pass_agents_credentials: true,
        inbound: Some("boat-only".into()),
        ..BoatEnv::default()
    }
}

#[test]
fn second_init_changes_nothing() {
    let w = World::new("idem");
    let first = w.run(&scripted(), &[]);
    assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
    let bytes = w.config_bytes().expect("config written");
    let second = w.run(&scripted(), &[]);
    assert_eq!(second.code, 0, "{}\n{}", second.out, second.err);
    assert_eq!(w.config_bytes().unwrap(), bytes, "config bytes differ");
    assert_eq!(w.ids_made.get(), 1, "one install id");
    assert_eq!(w.boat.mints.get(), 1, "one key mint");
    assert_eq!(w.boat.env_news.get(), 1, "one env create");
    assert_eq!(w.claude.adds.get(), 1);
    assert_eq!(w.codex.adds.get(), 1);
    assert_eq!(w.claude.removes.get() + w.codex.removes.get(), 0);
    assert_eq!(w.store.sets.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        second
            .out
            .contains("init: boat key: skipped (the stored key works)")
    );
    assert!(second.out.contains("init: config: skipped"));
    assert!(
        second
            .out
            .contains("init: mcp claude: skipped (same entry)")
    );
    assert!(!second.out.contains("changed"), "{}", second.out);
    assert!(second.out.contains("Next: kifune doctor"));
}

#[test]
fn config_has_schema_version_and_init_keys() {
    let w = World::new("cfg");
    let mut opts = scripted();
    opts.allow_owners = vec!["octo-org".into(), "octo-user".into(), "octo-org".into()];
    assert_eq!(w.run(&opts, &[]).code, 0);
    let text = String::from_utf8(w.config_bytes().unwrap()).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["$schema"], kifune::config::schema_url());
    assert_eq!(v["version"], 2);
    assert_eq!(v["github_user"], "octo-user");
    assert_eq!(
        v["allowed_owners"],
        serde_json::json!(["octo-org", "octo-user"])
    );
    assert_eq!(v["gh_signin"], false);
    assert_eq!(v["environment"], "kifune");
    assert!(text.starts_with("{\n  \"$schema\""), "{text}");
}

#[test]
fn non_interactive_without_accept_risks_exits_two_and_changes_nothing() {
    let w = World::new("risks");
    let opts = Options {
        accept_risks: false,
        ..scripted()
    };
    let r = w.run(&opts, &[]);
    assert_eq!(r.code, 2);
    assert!(r.err.contains("--accept-risks"), "{}", r.err);
    assert!(r.out.contains("public port"), "{}", r.out);
    assert!(r.out.contains("full-access"), "{}", r.out);
    assert!(r.out.contains("threat-model.md"), "{}", r.out);
    assert!(w.config_bytes().is_none());
    assert_eq!(w.boat.mints.get(), 0);
    assert_eq!(w.claude.adds.get(), 0);
}

#[test]
fn missing_github_user_exits_two_naming_the_flag() {
    let mut w = World::new("nouser");
    w.gh.0 = None;
    let opts = Options {
        github_user: None,
        ..scripted()
    };
    let r = w.run(&opts, &[]);
    assert_eq!(r.code, 2);
    assert!(r.err.contains("--github-user"), "{}", r.err);
    assert!(w.config_bytes().is_none());
    assert_eq!(w.boat.mints.get(), 0);
}

#[test]
fn github_user_falls_back_to_gh_and_owners_to_the_user() {
    let mut w = World::new("ghuser");
    w.gh.0 = Some("octo-gh".into());
    let opts = Options {
        github_user: None,
        ..scripted()
    };
    let r = w.run(&opts, &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    let v: serde_json::Value = serde_json::from_slice(&w.config_bytes().unwrap()).unwrap();
    assert_eq!(v["github_user"], "octo-gh");
    assert_eq!(v["allowed_owners"], serde_json::json!(["octo-gh"]));
    assert!(r.out.contains("from gh"), "{}", r.out);
}

#[test]
fn legacy_key_is_imported_and_the_file_stays() {
    let mut w = World::new("legacy");
    let legacy = w.dir.path().join("legacy");
    std::fs::create_dir_all(&legacy).unwrap();
    let key = w.boat.seed_key(7);
    std::fs::write(legacy.join("api-key"), format!("{key}\n")).unwrap();
    w.legacy_dir = Some(legacy.clone());
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(w.store.key().as_deref(), Some(key.as_str()));
    assert!(legacy.join("api-key").exists(), "init must not delete it");
    assert!(
        r.out.contains("init: legacy key: changed (imported"),
        "{}",
        r.out
    );
    assert!(r.out.contains("You can delete that file now"), "{}", r.out);
    assert!(
        r.out
            .contains("init: boat key: skipped (the stored key works)")
    );
    assert_eq!(w.boat.mints.get(), 0);
    assert!(
        !r.out.contains(&key) && !r.err.contains(&key),
        "key printed"
    );
}

#[test]
fn legacy_key_is_left_when_the_store_has_one() {
    let mut w = World::new("legacy2");
    let legacy = w.dir.path().join("legacy");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("api-key"), secret(9)).unwrap();
    w.legacy_dir = Some(legacy);
    let stored = w.boat.seed_key(1);
    w.store.put(&stored);
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(w.store.key().as_deref(), Some(stored.as_str()));
    assert!(
        r.out
            .contains("init: legacy key: skipped (the store already holds a key")
    );
}

#[test]
fn differing_mcp_entry_is_replaced() {
    let w = World::new("mcp");
    *w.claude.entry.borrow_mut() = Some(Entry {
        command: "/old/kifune".into(),
        args: vec!["mcp".into()],
    });
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(w.claude.removes.get(), 1);
    assert_eq!(w.claude.adds.get(), 1);
    let entry = w.claude.entry.borrow().clone().unwrap();
    assert_eq!(entry.command, w.exe.display().to_string());
    assert!(
        r.out.contains("init: mcp claude: changed (replaced"),
        "{}",
        r.out
    );
}

#[test]
fn missing_client_is_skipped() {
    let mut w = World::new("noclient");
    w.codex = FakeClient {
        present: false,
        ..FakeClient::new("codex")
    };
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert!(r.out.contains("init: mcp codex: skipped (not found)"));
    assert_eq!(w.codex.adds.get(), 0);
}

#[test]
fn no_mcp_skips_every_client() {
    let w = World::new("nomcp");
    let opts = Options {
        no_mcp: true,
        ..scripted()
    };
    let r = w.run(&opts, &[]);
    assert_eq!(r.code, 0);
    assert!(r.out.contains("init: mcp: skipped (--no-mcp)"));
    assert_eq!(w.claude.adds.get() + w.codex.adds.get(), 0);
}

#[test]
fn print_plan_changes_nothing() {
    let mut w = World::new("plan");
    let legacy = w.dir.path().join("legacy");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("api-key"), secret(3)).unwrap();
    w.legacy_dir = Some(legacy);
    w.boat.signed_in.set(true);
    let opts = Options {
        print_plan: true,
        accept_risks: false,
        ..scripted()
    };
    let r = w.run(&opts, &[]);
    assert_eq!(r.code, 0, "{}\n{}", r.out, r.err);
    assert!(!w.config_dir().exists(), "plan created the config dir");
    assert_eq!(w.store.sets.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(
        w.boat.mints.get() + w.boat.env_news.get() + w.boat.env_sets.get(),
        0
    );
    assert_eq!(w.boat.logins.get(), 0);
    assert_eq!(w.claude.adds.get() + w.codex.adds.get(), 0);
    for want in [
        "init: legacy key: would import",
        "init: boat key: would mint kifune-test-host",
        "init: boat environment: would create kifune",
        "init: config: would write",
        "init: mcp claude: would add",
        "init: risks: would ask",
    ] {
        assert!(r.out.contains(want), "missing {want:?} in\n{}", r.out);
    }
    assert!(r.asked.is_empty());
}

#[test]
fn env_key_is_verified_and_stored_once() {
    let mut w = World::new("envkey");
    let key = w.boat.seed_key(5);
    w.env_key = Some(key.clone());
    let first = w.run(&scripted(), &[]);
    assert_eq!(first.code, 0, "{}", first.err);
    assert_eq!(w.store.key().as_deref(), Some(key.as_str()));
    assert!(
        first
            .out
            .contains("init: boat key: changed (stored the key from KIFUNE_BOAT_API_KEY")
    );
    let second = w.run(&scripted(), &[]);
    assert_eq!(second.code, 0);
    assert!(
        second
            .out
            .contains("init: boat key: skipped (the memory store holds the key")
    );
    assert_eq!(w.store.sets.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(w.boat.mints.get(), 0);
}

#[test]
fn refused_env_key_exits_one_and_never_mints() {
    let mut w = World::new("badenv");
    w.env_key = Some(secret(42));
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 1);
    assert!(
        r.err
            .contains("boat refused the key from KIFUNE_BOAT_API_KEY"),
        "{}",
        r.err
    );
    assert_eq!(w.boat.mints.get(), 0);
    assert!(w.store.key().is_none());
    assert!(!r.err.contains(&secret(42)), "key printed");
}

#[test]
fn refused_stored_key_mints_a_new_one() {
    let w = World::new("stale");
    w.store.put(&secret(77));
    w.boat.envs.borrow_mut().push(env_ok("kifune"));
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(w.boat.mints.get(), 1);
    assert_eq!(w.boat.env_sets.get(), 0, "a matching env needs no env set");
    assert!(r.err.contains("boat refused the stored key"));
    assert_ne!(w.store.key().as_deref(), Some(secret(77).as_str()));
}

#[test]
fn force_new_key_mints_and_revokes_the_old_one() {
    let w = World::new("force");
    let old = w.boat.seed_key(1);
    w.store.put(&old);
    w.boat.envs.borrow_mut().push(env_ok("kifune"));
    let opts = Options {
        force_new_key: true,
        ..scripted()
    };
    let r = w.run(&opts, &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(w.boat.mints.get(), 1);
    assert_eq!(w.boat.revoked.borrow().as_slice(), ["key-1"]);
    assert!(
        r.out
            .contains("init: old boat key: changed (revoked key-1)")
    );
    assert_ne!(w.store.key().as_deref(), Some(old.as_str()));
}

#[test]
fn existing_env_with_other_settings_is_set() {
    let w = World::new("envset");
    let mut env = env_ok("kifune");
    env.pass_github = true;
    w.boat.envs.borrow_mut().push(env);
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 0, "{}", r.err);
    assert_eq!(w.boat.env_sets.get(), 1);
    assert_eq!(w.boat.env_news.get(), 0);
    assert!(
        r.out
            .contains("init: boat environment: changed (set kifune")
    );
}

#[test]
fn missing_boat_cli_prints_the_install_line() {
    let mut w = World::new("noboat");
    w.boat_on_path = false;
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("boat.dev/install"), "{}", r.err);
    assert!(w.config_bytes().is_none());
}

/// Issue #12: plain init on a machine with no boat CLI asks for the key
/// with a hidden prompt, then verifies and stores it.
#[test]
fn interactive_run_without_boat_cli_asks_for_the_key() {
    let mut w = World::new("askkey");
    w.boat_on_path = false;
    let key = w.boat.seed_key(7);
    let opts = Options {
        github_user: Some("octo-user".into()),
        ..Options::default()
    };
    let r = w.run(&opts, &["n", "y", &key]);
    assert_eq!(
        r.code, 0,
        "{}
{}",
        r.out, r.err
    );
    assert_eq!(r.asked[2], "Paste the boat API key and press Enter: ");
    assert_eq!(w.store.key().as_deref(), Some(key.as_str()));
    assert!(
        r.out
            .contains("init: boat key: changed (stored the key from the prompt"),
        "{}",
        r.out
    );
    assert!(
        !r.out.contains(&key) && !r.err.contains(&key),
        "key printed"
    );
    assert_eq!(w.boat.mints.get(), 0);
}

/// An empty or refused key from the prompt stops with one line and exit
/// code 1. The prompt does not ask again.
#[test]
fn a_bad_prompt_key_exits_one_without_a_second_ask() {
    let opts = Options {
        github_user: Some("octo-user".into()),
        ..Options::default()
    };
    for (tag, answer, want) in [
        ("emptykey", "   ", "the prompt read an empty key"),
        (
            "badkey",
            "boat_notvalid1234",
            "boat refused the key from the prompt",
        ),
    ] {
        let mut w = World::new(tag);
        w.boat_on_path = false;
        let r = w.run(&opts, &["n", "y", answer]);
        assert_eq!(r.code, 1, "{tag}: {}", r.err);
        assert!(r.err.contains(want), "{tag}: {}", r.err);
        assert_eq!(r.asked.len(), 3, "{tag}: {:?}", r.asked);
        assert!(w.store.key().is_none());
        assert!(w.config_bytes().is_none());
    }
}

#[test]
fn signed_out_boat_in_a_script_exits_one_with_the_command() {
    let w = World::new("signedout");
    w.boat.signed_in.set(false);
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("boat login"), "{}", r.err);
    assert_eq!(w.boat.logins.get(), 0);
}

#[test]
fn linked_environments_off_names_the_setting_and_exits_one() {
    let mut w = World::new("linked");
    w.t3_enabled = false;
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 1);
    assert!(
        r.err.contains("Settings > Labs > Linked environments"),
        "{}",
        r.err
    );
    assert!(r.err.contains("settings.json"), "{}", r.err);
    assert!(w.config_bytes().is_none());
}

#[test]
fn unsupported_t3_version_exits_one() {
    let mut w = World::new("t3old");
    w.t3_version = Some("0.1.2".into());
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("not supported"), "{}", r.err);
}

#[test]
fn scripted_run_without_t3_fails() {
    let mut w = World::new("not3");
    w.t3_version = None;
    let r = w.run(&scripted(), &[]);
    assert_eq!(r.code, 1);
    assert!(r.err.contains("T3 Code not found"), "{}", r.err);
}

#[test]
fn interactive_run_asks_gh_signin_then_risks() {
    let w = World::new("ask");
    let opts = Options {
        github_user: Some("octo-user".into()),
        ..Options::default()
    };
    let r = w.run(&opts, &["y", "y"]);
    assert_eq!(r.code, 0, "{}\n{}", r.out, r.err);
    assert_eq!(r.asked.len(), 2);
    assert!(r.asked[0].contains("Sign gh in"));
    assert!(r.asked[1].contains("Continue"));
    let v: serde_json::Value = serde_json::from_slice(&w.config_bytes().unwrap()).unwrap();
    assert_eq!(v["gh_signin"], true);
    assert!(r.out.contains("gh sign-in is on"), "{}", r.out);
}

#[test]
fn interactive_decline_changes_nothing() {
    let w = World::new("decline");
    let opts = Options {
        github_user: Some("octo-user".into()),
        ..Options::default()
    };
    let r = w.run(&opts, &["n", "n"]);
    assert_eq!(r.code, 2);
    assert!(w.config_bytes().is_none());
    assert_eq!(w.boat.mints.get(), 0);
}

#[test]
fn gh_signin_flag_wins_over_the_file() {
    let w = World::new("signin");
    let on = Options {
        gh_signin: Some(true),
        ..scripted()
    };
    assert_eq!(w.run(&on, &[]).code, 0);
    let read =
        || -> serde_json::Value { serde_json::from_slice(&w.config_bytes().unwrap()).unwrap() };
    assert_eq!(read()["gh_signin"], true);
    assert_eq!(w.run(&scripted(), &[]).code, 0);
    assert_eq!(read()["gh_signin"], true, "the file value stays");
    let off = Options {
        gh_signin: Some(false),
        ..scripted()
    };
    assert_eq!(w.run(&off, &[]).code, 0);
    assert_eq!(read()["gh_signin"], false);
}

#[test]
fn other_file_keys_are_kept() {
    let w = World::new("keep");
    std::fs::create_dir_all(w.config_dir()).unwrap();
    std::fs::write(
        w.config_path(),
        "{\"version\": 2, \"idle_minutes\": 20, \"sandbox_type\": \"large\", \"explicit_owners\": [{\"owner\": \"example-org\", \"github_user\": \"example-user\"}]}",
    )
    .unwrap();
    assert_eq!(w.run(&scripted(), &[]).code, 0);
    let v: serde_json::Value = serde_json::from_slice(&w.config_bytes().unwrap()).unwrap();
    assert_eq!(v["idle_minutes"], 20);
    assert_eq!(v["sandbox_type"], "large");
    assert_eq!(v["github_user"], "octo-user");
    let entry = serde_json::json!([{"owner": "example-org", "github_user": "example-user"}]);
    assert_eq!(v["explicit_owners"], entry);
}

#[test]
fn bad_boat_environment_name_exits_two() {
    let w = World::new("badenvname");
    let opts = Options {
        boat_environment: Some("a;b".into()),
        ..scripted()
    };
    let r = w.run(&opts, &[]);
    assert_eq!(r.code, 2);
    assert!(w.config_bytes().is_none());
}

#[test]
fn init_writes_an_install_id_once() {
    let w = World::new("installid");
    assert_eq!(w.run(&scripted(), &[]).code, 0);
    let read =
        || -> serde_json::Value { serde_json::from_slice(&w.config_bytes().unwrap()).unwrap() };
    assert_eq!(read()["install_id"], install_id(1));
    let mut other = scripted();
    other.allow_owners = vec!["octo-org".into()];
    assert_eq!(w.run(&other, &[]).code, 0);
    assert_eq!(read()["install_id"], install_id(1), "the id never changes");
    assert_eq!(w.ids_made.get(), 1);
}

#[test]
fn init_keeps_an_existing_install_id() {
    let w = World::new("keepid");
    std::fs::create_dir_all(w.config_dir()).unwrap();
    std::fs::write(
        w.config_path(),
        "{\"version\": 2, \"install_id\": \"abcdef0123456789\"}",
    )
    .unwrap();
    assert_eq!(w.run(&scripted(), &[]).code, 0);
    let v: serde_json::Value = serde_json::from_slice(&w.config_bytes().unwrap()).unwrap();
    assert_eq!(v["install_id"], "abcdef0123456789");
    assert_eq!(w.ids_made.get(), 0);
}

#[test]
fn init_prints_the_secret_store_note() {
    let mut w = World::new("storenote");
    w.store_note = Some("kifune: OS credential store unavailable (x), using /s (mode 600)".into());
    let r = w.run(&scripted(), &[]);
    assert_eq!(
        r.code, 0,
        "{}
{}",
        r.out, r.err
    );
    assert!(
        r.err.contains("OS credential store unavailable"),
        "{}",
        r.err
    );
    let quiet = World::new("nonote").run(&scripted(), &[]);
    assert!(!quiet.err.contains("OS credential store"), "{}", quiet.err);
}
