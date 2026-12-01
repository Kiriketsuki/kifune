//! The boat JSON shapes that kifune reads, and the mapping from a failed
//! response to a `Failure` for the retry policy and an `Error` for the caller.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Sandbox;
use super::retry::{Failure, parse_retry_after};
use super::transport::HttpResponse;
use crate::error::{Error, Result, redact};

/// The number of body chars an error keeps when the body is not JSON.
const BODY_EXCERPT_CHARS: usize = 200;

/// The reply to create and get.
#[derive(Deserialize)]
pub(crate) struct SandboxReply {
    pub sandbox: Sandbox,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListReply {
    #[serde(default)]
    pub sandboxes: Vec<Sandbox>,
    #[serde(default)]
    pub page_info: Option<PageInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageInfo {
    #[serde(default)]
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub has_more: bool,
}

impl PageInfo {
    /// Returns the cursor of the next page. A missing or empty cursor means
    /// that this page is the last one.
    pub fn next(self) -> Option<String> {
        self.next_cursor.filter(|c| self.has_more && !c.is_empty())
    }
}

/// The reply to an exec. A sync exec gives `command.finished` with the exit
/// code and output. A detached exec gives `command.started` with `processId`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExecReply {
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub process_id: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HostReply {
    pub url: String,
    #[serde(default)]
    pub is_protected: bool,
}

/// Parses a 2xx body. `what` names the call in the error text.
pub(crate) fn parse_body<T: DeserializeOwned>(resp: &HttpResponse, what: &str) -> Result<T> {
    serde_json::from_str(&resp.body).map_err(|e| {
        Error::Http(redact(&format!(
            "boat {what} reply with status {} did not parse: {e}",
            resp.status
        )))
    })
}

fn str_at<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a str> {
    v?.get(key)?.as_str()
}

fn u64_at(v: Option<&Value>, key: &str) -> Option<u64> {
    v?.get(key)?.as_u64()
}

/// Reads a non-2xx response. The `Failure` keeps the raw code for the retry
/// policy. The `Error` holds redacted text for the caller.
pub(crate) fn classify(resp: &HttpResponse) -> (Failure, Error) {
    let parsed: Option<Value> = serde_json::from_str(&resp.body)
        .ok()
        .filter(Value::is_object);
    let Some(top) = parsed.as_ref() else {
        let failure = Failure {
            status: Some(resp.status),
            retry_after: parse_retry_after(resp.header("retry-after")),
            ..Failure::default()
        };
        return (failure, non_json_error(resp));
    };
    let inner = top.get("error").filter(|e| e.is_object());
    let details = inner.and_then(|e| e.get("details"));
    let code = str_at(inner, "code")
        .or(str_at(Some(top), "code"))
        .unwrap_or("unknown");
    let message = str_at(inner, "message")
        .or(str_at(Some(top), "message"))
        .unwrap_or("");
    let retryable = details
        .and_then(|d| d.get("retryable"))
        .or(top.get("retryable"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let failure = Failure {
        status: Some(resp.status),
        code: code.to_string(),
        retry_after: parse_retry_after(resp.header("retry-after")),
        body_retry_after: u64_at(Some(top), "retryAfterSeconds")
            .or(u64_at(details, "retryAfterSeconds")),
        retryable,
    };
    let error = Error::Boat {
        status: resp.status,
        code: redact(code),
        message: redact(message),
    };
    (failure, error)
}

fn non_json_error(resp: &HttpResponse) -> Error {
    let excerpt: String = resp.body.chars().take(BODY_EXCERPT_CHARS).collect();
    Error::Http(redact(&format!(
        "boat returned status {} with a body that is not JSON: {excerpt}",
        resp.status
    )))
}
