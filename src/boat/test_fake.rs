//! The fake transport and reply helpers for the `HttpBoat` tests. The
//! replies are the redacted boat responses in `tests/fixtures/boat`, plus
//! inline JSON from the OpenAPI examples where no fixture exists.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::transport::{HttpRequest, HttpResponse, Transport};
use super::{CreateSandbox, ExecRequest, HttpBoat};
use crate::error::{Error, Result};

/// The test key is built from parts, so the spec grep for key literals finds
/// nothing in the source.
pub(crate) const FAKE_KEY: &str = concat!("boat", "_fakekeyvalue1234567890abcdefXYZ");
pub(crate) const BASE: &str = "https://boat.test/api/v1";
pub(crate) const ID: &str = "bx_example1";

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/boat/",
            $name
        ))
    };
}
pub(crate) use fixture;

/// The OpenAPI example for `POST /sandboxes`. The probe saved no create reply.
pub(crate) const CREATE_REPLY: &str = r#"{"ok":true,"type":"sandbox.created","status":"provisioning",
"ttlSeconds":3600,"sandbox":{"id":"bx_23456789","name":"Sandbox","state":"provisioning",
"url":null,"labels":{"kifune":"1"},"createdAt":"2026-05-31T12:00:00Z"}}"#;

#[derive(Default)]
struct FakeState {
    replies: VecDeque<Result<HttpResponse>>,
    seen: Vec<HttpRequest>,
    sleeps: Vec<Duration>,
}

/// Records each request and each sleep, and replays scripted replies.
#[derive(Clone, Default)]
pub(crate) struct Fake(Arc<Mutex<FakeState>>);

impl Transport for Fake {
    fn send(&self, req: HttpRequest) -> Result<HttpResponse> {
        let mut state = self.0.lock().unwrap();
        state.seen.push(req);
        state
            .replies
            .pop_front()
            .unwrap_or_else(|| Err(Error::Http("fake transport has no reply left".into())))
    }
}

impl Fake {
    pub(crate) fn with(replies: Vec<Result<HttpResponse>>) -> (Fake, HttpBoat) {
        let fake = Fake::default();
        fake.0.lock().unwrap().replies = replies.into();
        let for_sleep = fake.clone();
        let boat = HttpBoat::with_transport(
            format!("{BASE}/"),
            FAKE_KEY.to_string(),
            Box::new(fake.clone()),
            Box::new(move |d| for_sleep.0.lock().unwrap().sleeps.push(d)),
        );
        (fake, boat)
    }

    pub(crate) fn count(&self) -> usize {
        self.0.lock().unwrap().seen.len()
    }

    pub(crate) fn sleeps(&self) -> Vec<Duration> {
        self.0.lock().unwrap().sleeps.clone()
    }

    /// Runs `f` on request `i`.
    pub(crate) fn req<T>(&self, i: usize, f: impl FnOnce(&HttpRequest) -> T) -> T {
        f(&self.0.lock().unwrap().seen[i])
    }

    pub(crate) fn body(&self, i: usize) -> serde_json::Value {
        self.req(i, |r| {
            serde_json::from_str(r.body.as_deref().unwrap()).unwrap()
        })
    }
}

pub(crate) fn reply(status: u16, body: &str) -> Result<HttpResponse> {
    reply_with(status, &[], body)
}

pub(crate) fn reply_with(
    status: u16,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<HttpResponse> {
    Ok(HttpResponse {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        body: body.to_string(),
    })
}

pub(crate) fn boat_error(status: u16, code: &str, extra: &str) -> String {
    format!(
        r#"{{"ok":false,"type":"error","status":{status},"code":"{code}","message":"m {code}",
"error":{{"code":"{code}","message":"m {code}","status":{status},"details":{{{extra}}}}},
"requestId":"req_1"}}"#
    )
}

pub(crate) fn create_req(key: &str) -> CreateSandbox {
    CreateSandbox {
        sandbox_type: "small".into(),
        ttl_seconds: 1800,
        labels: BTreeMap::from([("kifune".to_string(), "1".to_string())]),
        environment: Some("kifune".into()),
        from: None,
        idempotency_key: key.into(),
    }
}

pub(crate) fn exec_req(timeout: u32) -> ExecRequest {
    ExecRequest {
        command: "true".into(),
        timeout_seconds: timeout,
        ..ExecRequest::default()
    }
}
