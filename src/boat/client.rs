//! `HttpBoat`, the live `BoatApi` client for boat REST v1.

use std::time::Duration;

use serde_json::{Value, json};

use super::account::{Limits, Me, MeReply};
use super::encode::{check_id, encode_component};
use super::retry::{CallKind, Failure, next_wait};
use super::transport::{HttpRequest, HttpResponse, Transport, UreqTransport};
use super::wire::{ExecReply, HostReply, ListReply, SandboxReply, classify, parse_body};
use super::{BoatApi, CreateSandbox, ExecRequest, ExecResult, HostedPort, Sandbox};
use crate::error::{Error, Result};

/// The page size for the sandbox list. 200 is the boat maximum.
const LIST_PAGE_SIZE: u32 = 200;

/// A guard against a server that never ends the list. 50 pages hold 10,000
/// sandboxes.
const MAX_LIST_PAGES: usize = 50;

/// The largest exec timeout that boat accepts.
const MAX_EXEC_TIMEOUT: u32 = 600;

/// The longest wait for the `/usage` read before a delete.
pub const USAGE_TIMEOUT: Duration = Duration::from_secs(3);

/// The longest wait for the list read before a delete. With
/// `USAGE_TIMEOUT`, the stats reads delay a delete by 5 s at most.
pub const LIST_COST_TIMEOUT: Duration = Duration::from_secs(2);

/// The longest wait for `GET /limits`. With `ME_TIMEOUT`, the plan reads
/// of `kifune stats` take 5 s at most.
pub const LIMITS_TIMEOUT: Duration = Duration::from_secs(3);

/// The longest wait for `GET /me`.
pub const ME_TIMEOUT: Duration = Duration::from_secs(2);

const USER_AGENT: &str = concat!("kifune/", env!("CARGO_PKG_VERSION"));

type Sleeper = Box<dyn Fn(Duration) + Send + Sync>;

/// The live boat client. It has no `Debug` derive, so the key never prints
/// through `{:?}`.
pub struct HttpBoat {
    api_base: String,
    key: String,
    transport: Box<dyn Transport>,
    sleep: Sleeper,
}

impl HttpBoat {
    pub fn new(api_base: String, key: String) -> Self {
        Self::with_transport(
            api_base,
            key,
            Box::new(UreqTransport::new()),
            Box::new(std::thread::sleep),
        )
    }

    /// Builds a client over any transport and sleeper. Tests pass a fake
    /// transport and a sleeper that only records the wait.
    pub(crate) fn with_transport(
        api_base: String,
        key: String,
        transport: Box<dyn Transport>,
        sleep: Sleeper,
    ) -> Self {
        HttpBoat {
            api_base: api_base.trim_end_matches('/').to_string(),
            key,
            transport,
            sleep,
        }
    }

    fn request(
        &self,
        method: &'static str,
        path: &str,
        body: Option<&str>,
        extra: &[(&str, &str)],
    ) -> HttpRequest {
        let mut headers = vec![
            ("Authorization".to_string(), format!("Bearer {}", self.key)),
            ("Accept".to_string(), "application/json".to_string()),
            ("User-Agent".to_string(), USER_AGENT.to_string()),
        ];
        if body.is_some() {
            headers.push(("Content-Type".to_string(), "application/json".to_string()));
        }
        headers.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        HttpRequest {
            method,
            url: format!("{}{path}", self.api_base),
            headers,
            body: body.map(str::to_string),
            timeout: None,
        }
    }

    /// Sends one call under the retry policy and returns the 2xx response.
    /// Every retry sends the same headers, so a create keeps its
    /// `Idempotency-Key`.
    fn call(
        &self,
        kind: CallKind,
        method: &'static str,
        path: &str,
        body: Option<&Value>,
        extra: &[(&str, &str)],
    ) -> Result<HttpResponse> {
        let body = body.map(Value::to_string);
        let mut waited = Duration::ZERO;
        let mut attempt = 1;
        loop {
            let req = self.request(method, path, body.as_deref(), extra);
            let (failure, error) = match self.transport.send(req) {
                Ok(resp) if (200..300).contains(&resp.status) => return Ok(resp),
                Ok(resp) => classify(&resp),
                Err(e) => (Failure::transport(), e),
            };
            let Some(wait) = next_wait(kind, &failure, attempt, waited) else {
                return Err(error);
            };
            (self.sleep)(wait);
            waited += wait;
            attempt += 1;
        }
    }

    /// Sends one GET with a short timeout and no retry. The stats cost
    /// reads use it, so a slow boat delays a delete by at most `timeout`.
    /// The plan reads use it, so a slow boat delays `stats` and `doctor`
    /// by at most `timeout`.
    fn get_once(&self, path: &str, timeout: Duration) -> Result<HttpResponse> {
        let req = HttpRequest {
            timeout: Some(timeout),
            ..self.request("GET", path, None, &[])
        };
        let resp = self.transport.send(req)?;
        if (200..300).contains(&resp.status) {
            return Ok(resp);
        }
        Err(classify(&resp).1)
    }

    fn sandbox_path(id: &str, tail: &str) -> Result<String> {
        Ok(format!(
            "/sandboxes/{}{tail}",
            encode_component(check_id(id)?)
        ))
    }
}

/// The label of every kifune sandbox. `commands::reap::KIFUNE_LABEL` holds
/// the same value. The boat module keeps its own copy, so it does not
/// depend on the commands.
const KIFUNE_LIST_LABEL: &str = "kifune=1";

fn list_path(label: &str, cursor: Option<&str>) -> String {
    let mut path = format!(
        "/sandboxes?label={}&limit={LIST_PAGE_SIZE}&include=cost",
        encode_component(label)
    );
    if let Some(c) = cursor {
        path.push_str("&cursor=");
        path.push_str(&encode_component(c));
    }
    path
}

fn exec_body(req: &ExecRequest) -> Result<Value> {
    if req.timeout_seconds > MAX_EXEC_TIMEOUT {
        return Err(Error::Usage(format!(
            "exec timeout {} s is over the boat limit of {MAX_EXEC_TIMEOUT} s",
            req.timeout_seconds
        )));
    }
    let mut body = json!({ "command": req.command, "detached": req.detached });
    // A timeout of 0 is the `Default` value. kifune then sends no timeout and
    // boat applies its own default of 30 s.
    if req.timeout_seconds > 0 {
        body["timeoutSeconds"] = json!(req.timeout_seconds);
    }
    if let Some(cwd) = &req.cwd {
        body["cwd"] = json!(cwd);
    }
    if !req.env.is_empty() {
        body["env"] = json!(req.env);
    }
    Ok(body)
}

impl BoatApi for HttpBoat {
    fn create(&self, req: &CreateSandbox) -> Result<Sandbox> {
        if req.idempotency_key.trim().is_empty() {
            return Err(Error::Usage("create needs an idempotency key".into()));
        }
        let mut body = json!({
            "type": req.sandbox_type,
            "ttlSeconds": req.ttl_seconds,
            "labels": req.labels,
        });
        if let Some(env) = &req.environment {
            body["environment"] = json!(env);
        }
        if let Some(from) = &req.from {
            body["from"] = json!(from);
        }
        let key = [("Idempotency-Key", req.idempotency_key.as_str())];
        let resp = self.call(
            CallKind::Idempotent,
            "POST",
            "/sandboxes",
            Some(&body),
            &key,
        )?;
        Ok(parse_body::<SandboxReply>(&resp, "create")?.sandbox)
    }

    fn get(&self, id: &str) -> Result<Sandbox> {
        let path = Self::sandbox_path(id, "")?;
        let resp = self.call(CallKind::Idempotent, "GET", &path, None, &[])?;
        Ok(parse_body::<SandboxReply>(&resp, "get")?.sandbox)
    }

    fn list_labelled(&self, label: &str) -> Result<Vec<Sandbox>> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let path = list_path(label, cursor.as_deref());
            let resp = self.call(CallKind::Idempotent, "GET", &path, None, &[])?;
            let page: ListReply = parse_body(&resp, "list")?;
            all.extend(page.sandboxes);
            cursor = page.page_info.and_then(|p| p.next());
            if cursor.is_none() {
                return Ok(all);
            }
        }
        Err(Error::Http(format!(
            "boat list did not end after {MAX_LIST_PAGES} pages"
        )))
    }

    /// boat ignores `include=cost` on a single `GET` (probe of 2026-12-01),
    /// so this reads the labelled list, which carries the cost. It reads
    /// one page of 200 with a short timeout and no retry, because it runs
    /// before a delete. A sandbox past the first page gives `None`.
    fn listed_with_cost(&self, id: &str) -> Result<Option<Sandbox>> {
        let path = list_path(KIFUNE_LIST_LABEL, None);
        let resp = self.get_once(&path, LIST_COST_TIMEOUT)?;
        let page: ListReply = parse_body(&resp, "list")?;
        Ok(page.sandboxes.into_iter().find(|s| s.id == id))
    }

    /// Reads the lifetime usage. The probe of 2026-12-01 showed that
    /// `/sandboxes/{id}/usage` counts from `createdAt`, unlike the list
    /// cost, which counts from UTC midnight.
    fn usage(&self, id: &str) -> Result<Option<Value>> {
        let path = Self::sandbox_path(id, "/usage")?;
        let resp = self.get_once(&path, USAGE_TIMEOUT)?;
        let value: Value = parse_body(&resp, "usage")?;
        Ok(Some(value))
    }

    fn limits(&self) -> Result<Option<Limits>> {
        let resp = self.get_once("/limits", LIMITS_TIMEOUT)?;
        Ok(Some(parse_body(&resp, "limits")?))
    }

    fn me(&self) -> Result<Option<Me>> {
        let resp = self.get_once("/me", ME_TIMEOUT)?;
        Ok(parse_body::<MeReply>(&resp, "me")?.user)
    }

    fn delete(&self, id: &str) -> Result<()> {
        let path = Self::sandbox_path(id, "")?;
        let confirm = [("X-Ascii-Confirm-Delete", id)];
        match self.call(CallKind::Idempotent, "DELETE", &path, None, &confirm) {
            Ok(_) => Ok(()),
            // A 404 means that the sandbox is already gone. A retried delete
            // after a lost 202 also lands here.
            Err(Error::Boat { status: 404, .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn exec(&self, id: &str, req: &ExecRequest) -> Result<ExecResult> {
        let path = Self::sandbox_path(id, "/commands")?;
        let body = exec_body(req)?;
        let resp = self.call(CallKind::Exec, "POST", &path, Some(&body), &[])?;
        let reply: ExecReply = parse_body(&resp, "exec")?;
        Ok(ExecResult {
            exit_code: reply.exit_code,
            stdout: reply.stdout,
            stderr: reply.stderr,
            timed_out: reply.timed_out,
            process_id: reply.process_id,
        })
    }

    fn write_file(&self, id: &str, path: &str, content: &str) -> Result<()> {
        let url_path = Self::sandbox_path(id, "/files")?;
        let body = json!({ "path": path, "content": content, "encoding": "utf8" });
        self.call(CallKind::Idempotent, "PUT", &url_path, Some(&body), &[])?;
        Ok(())
    }

    fn host(&self, id: &str, port: u16, public: bool, localhost: bool) -> Result<HostedPort> {
        let path = Self::sandbox_path(id, "/host")?;
        let body = json!({ "port": port, "public": public, "localhost": localhost });
        let resp = self.call(CallKind::Idempotent, "POST", &path, Some(&body), &[])?;
        let reply: HostReply = parse_body(&resp, "host")?;
        Ok(HostedPort {
            url: reply.url,
            is_protected: reply.is_protected,
        })
    }
}
