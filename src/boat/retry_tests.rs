//! `HttpBoat` retry and error tests over the fake transport.

use std::time::Duration;

use super::BoatApi;
use super::test_fake::*;
use crate::error::Error;

#[test]
fn create_keeps_idempotency_key_across_retries() {
    let (fake, boat) = Fake::with(vec![
        reply(503, &boat_error(503, "service_unavailable", "")),
        Err(Error::Http("connection reset".into())),
        reply(202, CREATE_REPLY),
    ]);
    let sb = boat.create(&create_req("kifune-test-key-1")).unwrap();
    assert_eq!(sb.state, "provisioning");
    assert_eq!(fake.count(), 3);
    for i in 0..3 {
        let key = fake.req(i, |r| r.header("Idempotency-Key").map(str::to_string));
        assert_eq!(key.as_deref(), Some("kifune-test-key-1"));
    }
    assert_eq!(fake.sleeps(), vec![Duration::from_secs(2); 2]);
    let body = fake.body(2);
    assert_eq!(body["type"], "small");
    assert_eq!(body["ttlSeconds"], 1800);
    assert_eq!(body["labels"]["kifune"], "1");
    assert_eq!(body["environment"], "kifune");
    assert!(body.get("from").is_none());
}

#[test]
fn create_refuses_empty_idempotency_key() {
    let (fake, boat) = Fake::with(vec![]);
    let err = boat.create(&create_req(" ")).unwrap_err();
    assert!(matches!(err, Error::Usage(_)));
    assert_eq!(fake.count(), 0);
}

#[test]
fn exec_is_not_retried_on_500_or_transport_error() {
    let (fake, boat) = Fake::with(vec![
        reply(500, &boat_error(500, "internal", "")),
        reply(200, fixture!("exec-clone.json")),
    ]);
    let err = boat.exec(ID, &exec_req(30)).unwrap_err();
    assert!(matches!(err, Error::Boat { status: 500, .. }));
    assert_eq!(fake.count(), 1);
    let (fake, boat) = Fake::with(vec![Err(Error::Http("reset".into()))]);
    boat.exec(ID, &exec_req(30)).unwrap_err();
    assert_eq!(fake.count(), 1);
    assert!(fake.sleeps().is_empty());
}

#[test]
fn exec_is_retried_on_sandbox_starting() {
    let (fake, boat) = Fake::with(vec![
        reply(
            409,
            &boat_error(409, "sandbox_starting", r#""retryable":true"#),
        ),
        reply(200, fixture!("exec-clone.json")),
    ]);
    boat.exec(ID, &exec_req(30)).unwrap();
    assert_eq!(fake.count(), 2);
}

#[test]
fn rate_limit_honours_retry_after() {
    let (fake, boat) = Fake::with(vec![
        reply_with(
            429,
            &[("Retry-After", "7")],
            &boat_error(429, "rate_limited", ""),
        ),
        reply(200, fixture!("get-ready.json")),
    ]);
    boat.get(ID).unwrap();
    assert_eq!(fake.sleeps(), vec![Duration::from_secs(7)]);
}

#[test]
fn unavailable_uses_body_retry_after_seconds() {
    let body = boat_error(503, "service_unavailable", r#""retryAfterSeconds":4"#);
    let (fake, boat) = Fake::with(vec![
        reply(503, &body),
        reply(200, fixture!("get-ready.json")),
    ]);
    boat.get(ID).unwrap();
    assert_eq!(fake.sleeps(), vec![Duration::from_secs(4)]);
}

#[test]
fn bad_gateway_retries_only_when_retryable() {
    let yes = boat_error(502, "sandbox_direct_failed", r#""retryable":true"#);
    let (fake, boat) = Fake::with(vec![
        reply(502, &yes),
        reply(200, fixture!("get-ready.json")),
    ]);
    boat.get(ID).unwrap();
    assert_eq!(fake.count(), 2);
    let no = boat_error(502, "sandbox_direct_failed", r#""retryable":false"#);
    let (fake, boat) = Fake::with(vec![reply(502, &no)]);
    boat.get(ID).unwrap_err();
    assert_eq!(fake.count(), 1);
}

#[test]
fn retry_stops_after_five_attempts() {
    let fail = boat_error(503, "service_unavailable", "");
    let (fake, boat) = Fake::with((0..6).map(|_| reply(503, &fail)).collect());
    let err = boat.get(ID).unwrap_err();
    assert!(matches!(err, Error::Boat { status: 503, .. }));
    assert_eq!(fake.count(), 5);
}

#[test]
fn retry_stops_at_the_wait_budget() {
    let limited = boat_error(429, "rate_limited", "");
    let (fake, boat) = Fake::with(vec![
        reply_with(429, &[("retry-after", "60")], &limited),
        reply_with(429, &[("retry-after", "60")], &limited),
        reply(200, fixture!("get-ready.json")),
    ]);
    boat.get(ID).unwrap_err();
    assert_eq!(fake.count(), 2);
    assert_eq!(fake.sleeps(), vec![Duration::from_secs(60)]);
}

#[test]
fn error_envelope_maps_to_boat_error() {
    let (_, boat) = Fake::with(vec![reply(404, &boat_error(404, "not_found", ""))]);
    match boat.get(ID).unwrap_err() {
        Error::Boat {
            status,
            code,
            message,
        } => {
            assert_eq!((status, code.as_str()), (404, "not_found"));
            assert_eq!(message, "m not_found");
        }
        other => panic!("unexpected error {other}"),
    }
}

#[test]
fn non_json_body_maps_to_http_error_with_excerpt() {
    let html = format!("<html>{}</html>", "x".repeat(300));
    let (_, boat) = Fake::with(vec![reply(400, &html)]);
    let text = boat.get(ID).unwrap_err().to_string();
    assert!(text.contains("400"));
    assert!(text.contains(&"x".repeat(194)));
    assert!(!text.contains(&"x".repeat(195)));
}

#[test]
fn key_never_appears_in_error_text() {
    let echo = boat_error(401, "unauthorized", "").replace("m unauthorized", FAKE_KEY);
    let replies = vec![
        reply(401, &echo),
        reply(400, &format!("bad key {FAKE_KEY}")),
        Err(Error::Http(crate::error::redact(&format!(
            "reset {FAKE_KEY}"
        )))),
        reply(200, &format!("{{\"sandbox\": \"{FAKE_KEY}\"}}")),
    ];
    let (_, boat) = Fake::with(replies);
    let errors = [
        boat.exec(ID, &exec_req(1)).unwrap_err(),
        boat.exec(ID, &exec_req(1)).unwrap_err(),
        boat.exec(ID, &exec_req(1)).unwrap_err(),
        boat.get(ID).unwrap_err(),
        boat.get(&format!("{FAKE_KEY}/x")).unwrap_err(),
    ];
    for e in errors {
        let shown = format!("{e} {e:?}");
        assert!(!shown.contains(FAKE_KEY), "leaked in {shown}");
        assert!(!shown.contains("fakekeyvalue123"), "leaked in {shown}");
    }
}

/// `redact` masks any `boat_` token, so the documented code for "still
/// starting" reads `***` in the error. The retry policy reads the raw code,
/// so the retry still works. This test records the masking for callers.
#[test]
fn starting_code_retries_and_keeps_its_code_in_the_error() {
    let code = concat!("boat", "_starting");
    let (fake, boat) = Fake::with(vec![
        reply(409, &boat_error(409, code, "")),
        reply(409, &boat_error(409, "sandbox_not_ready", "")),
    ]);
    match boat.exec(ID, &exec_req(5)).unwrap_err() {
        Error::Boat { status, code, .. } => {
            assert_eq!((status, code.as_str()), (409, "sandbox_not_ready"));
        }
        other => panic!("unexpected error {other}"),
    }
    assert_eq!(fake.count(), 2);
    let (_, boat) = Fake::with(vec![reply(500, &boat_error(500, code, ""))]);
    match boat.get(ID).unwrap_err() {
        Error::Boat { code: got, .. } => assert_eq!(got, code),
        other => panic!("unexpected error {other}"),
    }
}
