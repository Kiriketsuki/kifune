//! Tests for `redact`, the error text and the exit codes.

use super::*;

/// The test key is built from parts, so the spec grep
/// `boat_[A-Za-z0-9]{8,}` finds no key-shaped literal in the source. The
/// tail has 32 characters, like the spec scenario.
const FAKE_KEY: &str = concat!("boat", "_", "secretvalue0123456789", "ABCDEFGHIJK");
const FAKE_TAIL: &str = concat!("secretvalue0123456789", "ABCDEFGHIJK");

#[test]
fn fake_key_has_a_32_char_tail() {
    assert_eq!(FAKE_TAIL.len(), 32);
    assert!(FAKE_KEY.ends_with(FAKE_TAIL));
}

#[test]
fn masks_boat_key() {
    let s = format!("auth failed for {FAKE_KEY} now");
    assert_eq!(redact(&s), "auth failed for *** now");
}

#[test]
fn masks_key_after_escaped_newline() {
    let s = format!(r"line one\n{FAKE_KEY}");
    assert_eq!(redact(&s), r"line one\n***");
}

#[test]
fn masks_key_after_percent_encoding() {
    let s = format!("q=a%20{FAKE_KEY}&b=1");
    assert_eq!(redact(&s), "q=a%20***&b=1");
}

#[test]
fn masks_key_after_ansi_colour() {
    let s = format!("\u{1b}[31m{FAKE_KEY}\u{1b}[0m");
    assert_eq!(redact(&s), "\u{1b}[31m***\u{1b}[0m");
}

#[test]
fn masks_box_key_inside_other_words() {
    let s = format!("inbox_{FAKE_TAIL}");
    assert_eq!(redact(&s), "in***");
}

#[test]
fn masks_box_key_with_dash_and_underscore() {
    let s = concat!("key=box", "_ab-C_9", "0123456789abcdef end");
    assert_eq!(redact(s), "key=*** end");
}

#[test]
fn masks_bearer_header() {
    let header = format!("Authorization: Bearer {FAKE_KEY}");
    let out = redact(&header);
    assert_eq!(out, "Authorization: Bearer ***");
    assert!(!out.contains(FAKE_TAIL));
}

#[test]
fn keeps_words_that_contain_a_prefix() {
    let s = "sandbox_id sandbox_starting inbox_x";
    assert_eq!(redact(s), s);
}

#[test]
fn keeps_long_sandbox_word() {
    let s = "sandbox_this_is_a_long_identifier_name";
    assert_eq!(redact(s), s);
}

#[test]
fn keeps_bare_prefix_with_no_token() {
    assert_eq!(redact("boat_ alone"), "boat_ alone");
}

/// The literals are built from parts, so the spec key grep stays clean.
#[test]
fn keeps_tool_names_and_error_codes() {
    let words = [
        concat!("boat", "_up"),
        concat!("boat", "_list"),
        concat!("boat", "_down"),
        concat!("boat", "_exec"),
        concat!("boat", "_starting"),
        "sandbox_starting",
    ];
    for w in words {
        let s = format!("tool {w} failed");
        assert_eq!(redact(&s), s);
    }
}

#[test]
fn tail_of_19_stays_and_tail_of_20_is_masked() {
    let short = concat!("boat", "_", "0123456789", "012345678");
    assert_eq!(redact(short), short);
    let long = concat!("boat", "_", "0123456789", "0123456789");
    assert_eq!(redact(long), "***");
}

#[test]
fn masks_query_token() {
    let s = "https://x.boat.dev/?_token=abc.def-123&x=1";
    assert_eq!(redact(s), "https://x.boat.dev/?_token=***&x=1");
}

#[test]
fn masks_query_token_at_end() {
    assert_eq!(redact("url ?_token=zzz"), "url ?_token=***");
}

#[test]
fn masks_pairing_code_flag_with_space() {
    let s = "t3 environment link u --pairing-code ABCD-1234 --access x";
    let want = "t3 environment link u --pairing-code *** --access x";
    assert_eq!(redact(s), want);
}

#[test]
fn masks_pairing_code_flag_with_equals() {
    assert_eq!(redact("--pairing-code=ABCD"), "--pairing-code=***");
}

#[test]
fn masks_pairing_code_json() {
    let s = r#"{"pairingCode":"XYZ-99","ok":true}"#;
    assert_eq!(redact(s), r#"{"pairingCode":"***","ok":true}"#);
}

#[test]
fn masks_pairing_code_json_with_space() {
    let s = r#"{"pairingCode": "XYZ"}"#;
    assert_eq!(redact(s), r#"{"pairingCode": "***"}"#);
}

#[test]
fn masks_pairing_code_snake_case() {
    assert_eq!(redact("pairing_code=QQ&a=b"), "pairing_code=***&a=b");
}

#[test]
fn keeps_pairing_code_word_without_separator() {
    let s = "pairing-codes are short-lived";
    assert_eq!(redact(s), s);
}

#[test]
fn handles_non_ascii() {
    let s = format!("erreur 日本語 {FAKE_KEY} ü _token=é");
    assert_eq!(redact(&s), "erreur 日本語 *** ü _token=***");
}

#[test]
fn is_idempotent() {
    let inputs = [
        concat!("boat", "_abc _token=x pairingCode: y"),
        concat!(r#"{"pairing_code":"z"} box"#, "_q0123456789abcdefghij"),
        "plain text",
        "",
    ];
    for s in inputs {
        let once = redact(s);
        assert_eq!(redact(&once), once, "input: {s}");
    }
}

#[test]
fn redacts_display_of_boat_error() {
    let e = Error::Boat {
        status: 401,
        code: "unauthorized".into(),
        message: format!("bad key {FAKE_KEY}"),
    };
    let out = redact(&e.to_string());
    assert!(!out.contains(FAKE_KEY));
}

#[test]
fn exit_codes() {
    assert_eq!(Error::Usage("x".into()).exit_code(), 2);
    assert_eq!(Error::Guard("x".into()).exit_code(), 2);
    assert_eq!(Error::Http("x".into()).exit_code(), 1);
    assert_eq!(Error::NotImplemented("up").exit_code(), 1);
}

#[test]
fn json_error_converts_to_io() {
    let e: Error = serde_json::from_str::<u32>("nope").unwrap_err().into();
    assert!(matches!(e, Error::Io(_)));
}

/// GitHub token tails, built from parts so the finish grep finds no token.
const GH_TAIL: &str = concat!("AbCdEf0123", "456789_xyzQ");

#[test]
fn masks_every_github_token_prefix() {
    for prefix in ["gho_", "ghp_", "ghu_", "ghs_", "ghr_", "github_pat_"] {
        let s = format!("token {prefix}{GH_TAIL} end");
        assert_eq!(redact(&s), "token *** end", "{prefix}");
    }
}

#[test]
fn masks_github_token_in_url_and_json() {
    let url = format!("https://x-access-token:gho_{GH_TAIL}@github.com/o/r");
    assert_eq!(redact(&url), "https://x-access-token:***@github.com/o/r");
    let json = format!(r#"{{"token":"ghp_{GH_TAIL}"}}"#);
    assert_eq!(redact(&json), r#"{"token":"***"}"#);
}

#[test]
fn github_token_stops_at_a_dash() {
    let s = format!("gho_{GH_TAIL}-rest");
    assert_eq!(redact(&s), "***-rest");
}

#[test]
fn github_tail_of_19_stays_and_tail_of_20_is_masked() {
    let short = concat!("gh", "o_", "0123456789", "012345678");
    assert_eq!(redact(short), short);
    let long = concat!("gh", "o_", "0123456789", "0123456789");
    assert_eq!(redact(long), "***");
}

#[test]
fn keeps_short_github_words() {
    let s = "ghs_ gho_short github_pat_x ghost_word";
    assert_eq!(redact(s), s);
}

#[test]
fn github_redaction_is_idempotent() {
    let s = format!("a gho_{GH_TAIL} b github_pat_{GH_TAIL}");
    let once = redact(&s);
    assert_eq!(once, "a *** b ***");
    assert_eq!(redact(&once), once);
}

/// A backslash is part of a value, so no tail of it leaks (#78 review).
#[test]
fn a_backslash_inside_a_value_does_not_end_it() {
    assert_eq!(redact(r"pairing_code=AB\CD12"), "pairing_code=***");
}

/// A key at the end of a line masks the value on the next line.
#[test]
fn a_value_on_the_next_line_is_masked() {
    assert_eq!(
        redact("pairing_code:\nAB12CD34\nnext"),
        "pairing_code:\n***\nnext"
    );
    assert_eq!(
        redact("pairing_code:\r\nAB12\r\n"),
        "pairing_code:\r\n***\r\n"
    );
}
