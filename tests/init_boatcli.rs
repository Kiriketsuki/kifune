//! The boat CLI output parsers that `kifune init` reads. The JSON shapes
//! come from boat 1.0.112, with neutral ids.

use kifune::boatcli::{key_name_for, parse_envs, parse_keys, parse_minted, parse_signed_in};

const STATUS: &str = r#"{"account":{"identifier":"octo@example.com","loginState":"active","signedIn":true},"api":{"healthy":true}}"#;

const ENVS: &str = r#"{"environments":[
 {"effective":{"passAgentsCredentials":true,"passGithub":true,"passSandboxCredentials":true,"passSecrets":true},
  "id":"env-base","name":"base","network":null,"passGithub":true,"safeForThirdParties":false},
 {"effective":{"passAgentsCredentials":true,"passGithub":false,"passSandboxCredentials":false,"passSecrets":false},
  "id":"env-kf","name":"kifune","network":{"allow":[],"inbound":"boat-only","mode":"open"},
  "passGithub":true,"safeForThirdParties":false}
]}"#;

const KEYS: &str = r#"{"apiKeys":[{"id":"key-1","name":"kifune","keyPrefix":"boat_AbCdEfG","keyLastFour":"WXYZ","expired":false}]}"#;

#[test]
fn status_reads_signed_in() {
    assert!(parse_signed_in(STATUS));
    assert!(!parse_signed_in(
        &STATUS
            .replace("true,\"api", "false,\"api")
            .replace("\"signedIn\":true", "\"signedIn\":false")
    ));
    assert!(!parse_signed_in("not json"));
}

#[test]
fn envs_use_the_effective_toggles() {
    let envs = parse_envs(ENVS).unwrap();
    assert_eq!(envs.len(), 2);
    assert!(!envs[0].matches_wanted());
    let kf = &envs[1];
    assert_eq!((kf.id.as_str(), kf.name.as_str()), ("env-kf", "kifune"));
    assert!(!kf.pass_github, "effective wins over the top level");
    assert_eq!(kf.inbound.as_deref(), Some("boat-only"));
    assert!(kf.matches_wanted());
    assert!(parse_envs("{}").is_err());
}

#[test]
fn keys_match_a_secret_by_prefix_and_last_four() {
    let keys = parse_keys(KEYS).unwrap();
    let k = &keys[0];
    assert_eq!(k.id, "key-1");
    let secret = format!("boat_AbCdEfG{}WXYZ", "q".repeat(48));
    assert!(k.matches_secret(&secret));
    assert!(!k.matches_secret(&format!("boat_AbCdEfG{}WXYA", "q".repeat(48))));
    assert!(!k.matches_secret("boat_AbCdEfGWXYZ"));
}

#[test]
fn minted_key_reads_both_shapes_and_hides_the_secret() {
    let secret = format!("boat_{}", "s".repeat(64));
    let flat = format!(r#"{{"id":"key-9","secret":"{secret}"}}"#);
    let nested = format!(r#"{{"apiKey":{{"id":"key-9","secret":"{secret}"}}}}"#);
    for text in [flat, nested] {
        let m = parse_minted(&text).unwrap();
        assert_eq!(m.id.as_deref(), Some("key-9"));
        assert_eq!(m.secret, secret);
        assert!(!format!("{m:?}").contains(&secret));
    }
}

#[test]
fn minted_key_errors_never_hold_the_output() {
    let secret = format!("boat_{}", "s".repeat(64));
    let broken = format!("{{\"secret\":\"{secret}\"");
    let e = parse_minted(&broken).unwrap_err().to_string();
    assert!(!e.contains(&secret), "{e}");
    let e = parse_minted(r#"{"id":"key-9"}"#).unwrap_err().to_string();
    assert!(e.contains("no secret"), "{e}");
}

#[test]
fn key_names_are_plain() {
    assert_eq!(key_name_for("DESKTOP-AB12"), "kifune-desktop-ab12");
    assert_eq!(key_name_for(" My Mac.local\n"), "kifune-my-mac-local");
    assert_eq!(key_name_for("--"), "kifune-host");
}
