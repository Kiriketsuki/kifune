//! The boat REST v1 seam: the `BoatApi` trait and its `ureq` client.
//!
//! Commands and tests depend only on the trait. `HttpBoat` in `client.rs`
//! is the live client, and `wait_ready` polls any `BoatApi`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::error::{Error, Result, redact};

pub mod account;
mod client;
#[cfg(test)]
mod client_tests;
mod encode;
mod retry;
#[cfg(test)]
mod retry_tests;
#[cfg(test)]
mod test_fake;
mod transport;
mod wire;

pub use account::{Limits, Me};
pub use client::{HttpBoat, LIMITS_TIMEOUT, ME_TIMEOUT};

#[derive(Debug, Clone, Default, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sandbox {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub state: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub subdomain: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub archive_after: Option<String>,
    #[serde(default)]
    pub error: Option<serde_json::Value>,
    #[serde(default)]
    pub cost: Option<serde_json::Value>,
}

#[derive(Debug, Clone)]
pub struct CreateSandbox {
    pub sandbox_type: String,
    pub ttl_seconds: u64,
    pub labels: BTreeMap<String, String>,
    pub environment: Option<String>,
    pub from: Option<String>,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Default)]
pub struct ExecRequest {
    pub command: String,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub timeout_seconds: u32,
    pub detached: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExecResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub process_id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HostedPort {
    pub url: String,
    pub is_protected: bool,
}

pub trait BoatApi: Send + Sync {
    fn create(&self, req: &CreateSandbox) -> Result<Sandbox>;
    fn get(&self, id: &str) -> Result<Sandbox>;
    fn list_labelled(&self, label: &str) -> Result<Vec<Sandbox>>;
    fn delete(&self, id: &str) -> Result<()>;
    fn exec(&self, id: &str, req: &ExecRequest) -> Result<ExecResult>;
    fn write_file(&self, id: &str, path: &str, content: &str) -> Result<()>;
    fn host(&self, id: &str, port: u16, public: bool, localhost: bool) -> Result<HostedPort>;

    /// Returns the `kifune=1` listing of sandbox `id` with its cost, or
    /// `None` when boat does not list it. Only the stats log reads it. The
    /// default makes no call, so a test fake needs no change.
    fn listed_with_cost(&self, _id: &str) -> Result<Option<Sandbox>> {
        Ok(None)
    }

    /// Returns the boat usage object of sandbox `id`, with the dollars
    /// since creation. Only the stats log reads it. The default makes no
    /// call.
    fn usage(&self, _id: &str) -> Result<Option<serde_json::Value>> {
        Ok(None)
    }

    /// Returns the account plan and limits from `GET /limits`. Stats and
    /// doctor read it with a short timeout and no retry. The default makes
    /// no call, and the caller then shows no plan line.
    fn limits(&self) -> Result<Option<Limits>> {
        Ok(None)
    }

    /// Returns the account that owns the key, from `GET /me`. The default
    /// makes no call.
    fn me(&self) -> Result<Option<Me>> {
        Ok(None)
    }
}

/// Sandbox states in which the sandbox accepts commands.
pub const READY_STATES: [&str; 3] = ["ready", "idle", "running"];

/// Sandbox states that never become ready.
pub const FAILED_STATES: [&str; 2] = ["error", "cancelled"];

/// The shortest poll interval. It stops a zero interval from spinning.
const MIN_POLL: Duration = Duration::from_millis(100);

/// Polls `api.get(id)` until the sandbox reaches a ready state.
///
/// It fails at once on a failed state, with the sandbox error text. It fails
/// with the last state when the wait reaches `timeout`. The wait is the
/// larger of the summed sleeps and the clock time. The clock counts slow
/// `get` calls, and the sleep sum ends the loop for a test sleeper that
/// returns at once.
pub fn wait_ready(
    api: &dyn BoatApi,
    id: &str,
    timeout: Duration,
    poll: Duration,
    sleep: &dyn Fn(Duration),
) -> Result<Sandbox> {
    let poll = poll.max(MIN_POLL);
    let start = Instant::now();
    let mut slept = Duration::ZERO;
    loop {
        let sandbox = api.get(id)?;
        let state = sandbox.state.as_str();
        if READY_STATES.contains(&state) {
            return Ok(sandbox);
        }
        if FAILED_STATES.contains(&state) {
            let detail = format!(
                "sandbox {id} entered state {state}: {}",
                sandbox_error_text(&sandbox)
            );
            return Err(wait_error(&detail));
        }
        if slept.max(start.elapsed()) >= timeout {
            let detail = format!(
                "sandbox {id} was not ready after {} s, last state {state}",
                timeout.as_secs()
            );
            return Err(wait_error(&detail));
        }
        sleep(poll);
        slept += poll;
    }
}

fn wait_error(detail: &str) -> Error {
    Error::Step {
        step: "wait_ready".to_string(),
        detail: redact(detail),
    }
}

/// Returns the sandbox error as text. boat sends a string, but an object
/// with a `message` field also reads well.
fn sandbox_error_text(sandbox: &Sandbox) -> String {
    match &sandbox.error {
        None | Some(serde_json::Value::Null) => "boat gave no error text".to_string(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other
            .get("message")
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| other.to_string(), str::to_string),
    }
}
