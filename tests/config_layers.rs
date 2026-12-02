//! Layered config: precedence, source tracking, the init gate, the v1 to
//! v2 upgrade and `config show` output. Every test injects the env and
//! uses a temp dir, so no test reads the real home or environment.

mod config_support;

use config_support::{INIT_FILE, TempDir, env_of};
use kifune::Error;
use kifune::commands::config_show;
use kifune::config::{self, CONFIG_FILE, Layer, layers};
use serde_json::{Value, json};

fn flags(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// One row of the precedence outline: env pairs, flag items, the value and
/// the layer that `config show` reports.
type Row<'a> = (&'a [(&'a str, &'a str)], &'a [&'a str], u64, Layer);

/// The spec outline "precedence": file 10, env 20, flag 30.
#[test]
fn precedence_outline() {
    let dir = TempDir::new("cfg-prec");
    dir.write(CONFIG_FILE, INIT_FILE);
    let rows: [Row; 3] = [
        (&[], &[], 10, Layer::File),
        (&[("KIFUNE_IDLE_MINUTES", "20")], &[], 20, Layer::Env),
        (
            &[("KIFUNE_IDLE_MINUTES", "20")],
            &["idle_minutes=30"],
            30,
            Layer::Flag,
        ),
    ];
    for (env, flag, value, layer) in rows {
        let r = config::resolve_in(dir.path(), &env_of(env), &flags(flag)).unwrap();
        assert_eq!(r.config.idle_minutes, value);
        assert_eq!(r.sources["idle_minutes"], layer);
        let shown = config_show::to_json(&r).unwrap();
        let row = shown["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["key"] == "idle_minutes")
            .unwrap()
            .clone();
        assert_eq!(
            row,
            json!({"key": "idle_minutes", "value": value, "layer": layer.as_str()})
        );
    }
}

#[test]
fn every_key_reads_its_env_variable() {
    let dir = TempDir::new("cfg-env");
    let env = env_of(&[
        ("KIFUNE_ALLOWED_OWNERS", "octo-user, octo-org"),
        ("KIFUNE_EXPLICIT_OWNERS", "example-org:example-user"),
        ("KIFUNE_GITHUB_USER", "octo-user"),
        ("KIFUNE_GH_SIGNIN", "true"),
        ("KIFUNE_IDLE_MINUTES", "15"),
        ("KIFUNE_TTL_MINUTES", "90"),
        ("KIFUNE_SANDBOX_TYPE", "large"),
        ("KIFUNE_MAX_SANDBOX_TYPE", "large"),
        ("KIFUNE_ENVIRONMENT", "kifune-test"),
        ("KIFUNE_T3_ACCESS", "auto"),
        ("KIFUNE_BASE_SNAPSHOT", "snap-1"),
        ("KIFUNE_API_BASE", "http://127.0.0.1:9"),
        ("KIFUNE_INSTALL_ID", "0123456789abcdef"),
        ("KIFUNE_PEERS", "kiwork, other-box.example.ts.net"),
        ("KIFUNE_STATS_GIST_ID", "0123456789abcdef0123456789abcdef"),
    ]);
    let r = config::resolve_in(dir.path(), &env, &[]).unwrap();
    let c = &r.config;
    assert_eq!(c.allowed_owners, vec!["octo-user", "octo-org"]);
    let explicit = config::ExplicitOwner {
        owner: "example-org".into(),
        github_user: "example-user".into(),
    };
    assert_eq!(c.explicit_owners, vec![explicit]);
    assert_eq!(c.github_user, "octo-user");
    assert!(c.gh_signin);
    assert_eq!((c.idle_minutes, c.ttl_minutes), (15, 90));
    assert_eq!(c.sandbox_type, "large");
    assert_eq!(c.max_sandbox_type, "large");
    assert_eq!(c.environment, "kifune-test");
    assert_eq!(c.t3_access, "auto");
    assert_eq!(c.base_snapshot.as_deref(), Some("snap-1"));
    assert_eq!(c.api_base, "http://127.0.0.1:9");
    assert_eq!(c.install_id, "0123456789abcdef");
    assert_eq!(c.peers, vec!["kiwork", "other-box.example.ts.net"]);
    assert_eq!(
        c.stats_gist_id.as_deref(),
        Some("0123456789abcdef0123456789abcdef")
    );
    assert!(r.sources.values().all(|l| *l == Layer::Env), "{r:?}");
}

#[test]
fn missing_file_gives_defaults_and_is_not_set_up() {
    let dir = TempDir::new("cfg-none");
    let r = config::resolve_in(dir.path(), &env_of(&[]), &[]).unwrap();
    assert_eq!(r.config, config::Config::default());
    assert!(r.sources.values().all(|l| *l == Layer::Default));
    assert!(!r.initialised);
    let e = config::require_initialised(&r).unwrap_err();
    assert!(config::is_not_set_up(&e));
    assert_eq!(e.exit_code(), 2);
}

#[test]
fn init_file_is_set_up() {
    let dir = TempDir::new("cfg-init");
    dir.write(CONFIG_FILE, INIT_FILE);
    let r = config::resolve_in(dir.path(), &env_of(&[]), &[]).unwrap();
    assert!(r.initialised);
    config::require_initialised(&r).unwrap();
}

#[test]
fn identity_from_env_alone_is_not_set_up() {
    let dir = TempDir::new("cfg-envid");
    dir.write(CONFIG_FILE, r#"{"version": 2}"#);
    let env = env_of(&[
        ("KIFUNE_ALLOWED_OWNERS", "octo-user"),
        ("KIFUNE_GITHUB_USER", "octo-user"),
    ]);
    let r = config::resolve_in(dir.path(), &env, &[]).unwrap();
    assert_eq!(r.config.github_user, "octo-user");
    assert!(!r.initialised);
}

#[test]
fn a_flag_that_clears_the_identity_is_not_set_up() {
    let dir = TempDir::new("cfg-clear");
    dir.write(CONFIG_FILE, INIT_FILE);
    let r = config::resolve_in(dir.path(), &env_of(&[]), &flags(&["allowed_owners="])).unwrap();
    assert!(r.config.allowed_owners.is_empty());
    assert!(!r.initialised);
}

#[test]
fn bad_env_and_flag_values_name_the_source() {
    let dir = TempDir::new("cfg-bad");
    let e = config::resolve_in(dir.path(), &env_of(&[("KIFUNE_IDLE_MINUTES", "ten")]), &[])
        .unwrap_err();
    assert!(e.to_string().contains("KIFUNE_IDLE_MINUTES"), "{e}");

    let e = config::resolve_in(dir.path(), &env_of(&[]), &flags(&["nope=1"])).unwrap_err();
    assert!(matches!(e, Error::Usage(_)), "{e}");
    assert!(e.to_string().contains("nope"), "{e}");

    let e = config::resolve_in(dir.path(), &env_of(&[]), &flags(&["idle_minutes"])).unwrap_err();
    assert!(matches!(e, Error::Usage(_)), "{e}");

    // Validation runs on the merged config, so a flag cannot set a bad value.
    let e = config::resolve_in(dir.path(), &env_of(&[]), &flags(&["idle_minutes=0"])).unwrap_err();
    assert!(e.to_string().contains("idle_minutes"), "{e}");
}

#[test]
fn blank_env_value_counts_as_unset() {
    let dir = TempDir::new("cfg-blank");
    dir.write(CONFIG_FILE, INIT_FILE);
    let r = config::resolve_in(dir.path(), &env_of(&[("KIFUNE_IDLE_MINUTES", " ")]), &[]).unwrap();
    assert_eq!(r.sources["idle_minutes"], Layer::File);
}

#[test]
fn v1_file_upgrades_to_v2_and_keeps_its_values() {
    let dir = TempDir::new("cfg-v1");
    dir.write(
        CONFIG_FILE,
        r#"{"allowed_owners": ["octo-user"], "github_user": "octo-user", "sandbox_type": "large"}"#,
    );
    let r = config::resolve_in(dir.path(), &env_of(&[]), &[]).unwrap();
    assert!(r.initialised);
    assert!(r.config.gh_signin, "a v1 user keeps the gh sign-in");
    assert_eq!(r.config.sandbox_type, "large");

    let written: Value = serde_json::from_str(&dir.read(CONFIG_FILE)).unwrap();
    assert_eq!(written["version"], 2);
    assert_eq!(written["gh_signin"], true);
    assert_eq!(written["$schema"], config::schema_url());
    assert_eq!(written["allowed_owners"], json!(["octo-user"]));
    assert!(
        written.get("idle_minutes").is_none(),
        "only set keys are written"
    );

    // A second load finds version 2 and leaves the bytes alone.
    let before = dir.read(CONFIG_FILE);
    config::resolve_in(dir.path(), &env_of(&[]), &[]).unwrap();
    assert_eq!(dir.read(CONFIG_FILE), before);
}

#[test]
fn v1_file_with_gh_signin_false_keeps_it() {
    let dir = TempDir::new("cfg-v1-gh");
    dir.write(CONFIG_FILE, r#"{"gh_signin": false}"#);
    let r = config::resolve_in(dir.path(), &env_of(&[]), &[]).unwrap();
    assert!(!r.config.gh_signin);
    assert!(
        !r.initialised,
        "a v1 file with no identity needs kifune init"
    );
}

#[test]
fn unsupported_version_is_an_error() {
    let dir = TempDir::new("cfg-v3");
    dir.write(CONFIG_FILE, r#"{"version": 3}"#);
    let e = config::resolve_in(dir.path(), &env_of(&[]), &[]).unwrap_err();
    assert!(e.to_string().contains("version 3"), "{e}");
}

#[test]
fn render_file_is_stable_and_round_trips() {
    let file = layers::parse_file(INIT_FILE, std::path::Path::new(CONFIG_FILE)).unwrap();
    let a = layers::render_file(&file.values, config::schema_url()).unwrap();
    let b = layers::render_file(&file.values, config::schema_url()).unwrap();
    assert_eq!(a, b);
    let again = layers::parse_file(&a, std::path::Path::new(CONFIG_FILE)).unwrap();
    assert_eq!(again.values, file.values);
    assert_eq!(again.version, Some(2));
    assert!(a.starts_with("{\n  \"$schema\": "), "{a}");
}

#[test]
fn table_shows_every_key_and_the_setup_state() {
    let dir = TempDir::new("cfg-table");
    let r = config::resolve_in(dir.path(), &env_of(&[]), &flags(&["sandbox_type=small"])).unwrap();
    let table = config_show::render_table(&r).unwrap();
    assert!(table.contains(config::NOT_SET_UP), "{table}");
    for key in config::keys::KEYS {
        assert!(table.contains(key.name), "{table}");
    }
    let line = table
        .lines()
        .find(|l| l.starts_with("sandbox_type"))
        .unwrap();
    assert!(
        line.contains("\"small\"") && line.ends_with("flag"),
        "{line}"
    );
}

/// `merge` runs `validate` on the merged layers, so an owner that a flag or
/// an env variable puts in both owner lists is an error.
#[test]
fn flag_and_env_cannot_put_an_owner_in_both_lists() {
    let dir = TempDir::new("cfg-explicit-both");
    let flags = vec![
        "allowed_owners=octo-user,example-org".to_string(),
        "explicit_owners=Example-Org:example-user".to_string(),
    ];
    let err = config::resolve_in(dir.path(), &env_of(&[]), &flags).unwrap_err();
    assert!(err.to_string().contains("explicit_owners"), "{err}");
    let env = env_of(&[
        ("KIFUNE_ALLOWED_OWNERS", "example-org"),
        ("KIFUNE_EXPLICIT_OWNERS", "example-org:example-user"),
    ]);
    let err = config::resolve_in(dir.path(), &env, &[]).unwrap_err();
    assert!(err.to_string().contains("explicit_owners"), "{err}");
}

/// Writes a version 2 file with the init identity and `extra` keys, and
/// resolves it with `env` and `flag` items.
fn resolve_cap(
    extra: &str,
    env: &[(&str, &str)],
    flag: &[&str],
) -> kifune::Result<layers::Resolved> {
    let dir = TempDir::new("cfg-cap");
    dir.write(
        CONFIG_FILE,
        &format!(
            r#"{{"version": 2, "allowed_owners": ["octo-user"], "github_user": "octo-user"{extra}}}"#
        ),
    );
    config::resolve_in(dir.path(), &env_of(env), &flags(flag))
}

/// One cap case: the extra file keys, env pairs, flag items, the cap and
/// its layer.
type CapRow<'a> = (
    &'a str,
    &'a [(&'a str, &'a str)],
    &'a [&'a str],
    &'a str,
    Layer,
);

#[test]
fn env_and_flags_cannot_raise_the_sandbox_type_cap() {
    let cases: [CapRow; 3] = [
        (
            "",
            &[("KIFUNE_MAX_SANDBOX_TYPE", "xlarge")],
            &[],
            "large",
            Layer::Default,
        ),
        (
            "",
            &[],
            &["max_sandbox_type=xlarge"],
            "large",
            Layer::Default,
        ),
        (
            r#", "max_sandbox_type": "default""#,
            &[("KIFUNE_MAX_SANDBOX_TYPE", "large")],
            &["max_sandbox_type=xlarge"],
            "default",
            Layer::File,
        ),
    ];
    for (extra, env, flag, want, layer) in cases {
        let r = resolve_cap(extra, env, flag).unwrap();
        assert_eq!(r.config.max_sandbox_type, want, "{env:?} {flag:?}");
        assert_eq!(r.sources["max_sandbox_type"], layer, "{env:?} {flag:?}");
        assert_eq!(r.notes.len(), 1, "{:?}", r.notes);
        assert!(
            r.notes[0].contains("Only the user can raise max_sandbox_type in the config file"),
            "{:?}",
            r.notes
        );
    }
}

#[test]
fn env_and_flags_can_lower_the_sandbox_type_cap() {
    let r = resolve_cap(
        r#", "sandbox_type": "small""#,
        &[("KIFUNE_MAX_SANDBOX_TYPE", "default")],
        &[],
    )
    .unwrap();
    assert_eq!(r.config.max_sandbox_type, "default");
    assert_eq!(r.sources["max_sandbox_type"], Layer::Env);
    assert!(r.notes.is_empty(), "{:?}", r.notes);
    let r = resolve_cap(
        r#", "sandbox_type": "small""#,
        &[("KIFUNE_MAX_SANDBOX_TYPE", "default")],
        &["max_sandbox_type=small"],
    )
    .unwrap();
    assert_eq!(r.config.max_sandbox_type, "small");
    assert_eq!(r.sources["max_sandbox_type"], Layer::Flag);
}

/// A file from before the cap keeps working: with no `max_sandbox_type`,
/// the cap is the larger of `large` and the file `sandbox_type`.
#[test]
fn a_file_without_a_cap_keeps_its_sandbox_type() {
    let r = resolve_cap(r#", "sandbox_type": "xlarge""#, &[], &[]).unwrap();
    assert_eq!(r.config.sandbox_type, "xlarge");
    assert_eq!(r.config.max_sandbox_type, "xlarge");
    let r = resolve_cap(r#", "sandbox_type": "small""#, &[], &[]).unwrap();
    assert_eq!(r.config.max_sandbox_type, "large");
}

#[test]
fn env_cannot_pick_a_sandbox_type_above_the_file_cap() {
    let err = resolve_cap("", &[("KIFUNE_SANDBOX_TYPE", "xlarge")], &[]).unwrap_err();
    let m = err.to_string();
    assert!(
        m.contains(r#""xlarge" is above max_sandbox_type "large". Only the user can raise max_sandbox_type in the config file"#),
        "{m}"
    );
}
