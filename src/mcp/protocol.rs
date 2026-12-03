//! JSON-RPC 2.0 framing and MCP version handling for one message.
//!
//! kifune is a dual-era server. A request whose `params._meta` names a
//! modern version (2026-07-28) gets stateless handling. Any other request
//! gets legacy handling, as after an `initialize` handshake (2025-11-25 and
//! 2025-06-18). Sources:
//! <https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning>
//! and <https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle>.

use serde_json::{Map, Value, json};

use super::{Ctx, Options, tools};
use crate::config::Config;

/// The `_meta` key that carries the protocol version of a modern request.
pub const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
/// The `_meta` key that a modern request must carry next to the version.
pub const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
/// The `_meta` key that identifies the server in a modern result.
pub const SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";

/// Versions served without a handshake.
pub const MODERN_VERSIONS: [&str; 1] = ["2026-07-28"];
/// Versions served after `initialize`. The first one is the latest.
pub const LEGACY_VERSIONS: [&str; 2] = ["2025-11-25", "2025-06-18"];

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const UNSUPPORTED_VERSION: i64 = -32022;

/// How long a client may cache `tools/list` and `server/discover`: one hour.
const CACHE_TTL_MS: u64 = 3_600_000;

/// Every supported version, modern first.
pub fn supported_versions() -> Vec<&'static str> {
    MODERN_VERSIONS
        .iter()
        .chain(&LEGACY_VERSIONS)
        .copied()
        .collect()
}

/// A JSON-RPC error before it gets its id.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        RpcError {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// Handles one input line. It returns the reply, or `None` for a
/// notification and for a response sent by the client.
pub fn handle(line: &[u8], ctx: &Ctx, opts: &Options) -> Option<Value> {
    let Ok(msg) = serde_json::from_slice::<Value>(line) else {
        return Some(error_reply(
            &Value::Null,
            &RpcError::new(PARSE_ERROR, "Parse error"),
        ));
    };
    let Some(obj) = msg.as_object() else {
        // A batch array is not valid in MCP since 2025-06-18.
        let err = RpcError::new(INVALID_REQUEST, "Invalid Request: want one JSON object");
        return Some(error_reply(&Value::Null, &err));
    };
    let id = obj.get("id");
    let Some(method) = obj.get("method") else {
        let is_response = obj.contains_key("result") || obj.contains_key("error");
        let err = RpcError::new(INVALID_REQUEST, "Invalid Request: no method");
        return (!is_response).then(|| error_reply(&valid_id(id), &err));
    };
    let Some(id) = id else {
        // A notification never gets a reply, even an unknown or broken one.
        return None;
    };
    let reply = match check_envelope(obj, id, method) {
        Ok(method) => dispatch(method, obj.get("params"), ctx, opts),
        Err(e) => Err(e),
    };
    Some(match reply {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(e) => error_reply(&valid_id(Some(id)), &e),
    })
}

fn check_envelope<'a>(
    obj: &Map<String, Value>,
    id: &Value,
    method: &'a Value,
) -> Result<&'a str, RpcError> {
    let bad = |why: &str| RpcError::new(INVALID_REQUEST, format!("Invalid Request: {why}"));
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(bad("jsonrpc must be \"2.0\""));
    }
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Err(bad("id must be a string or an integer"));
    }
    method
        .as_str()
        .ok_or_else(|| bad("method must be a string"))
}

/// Returns the id when it is a string or an integer, else null.
fn valid_id(id: Option<&Value>) -> Value {
    match id {
        Some(v) if v.is_string() || v.is_i64() || v.is_u64() => v.clone(),
        _ => Value::Null,
    }
}

pub fn error_reply(id: &Value, e: &RpcError) -> Value {
    let mut error = json!({"code": e.code, "message": e.message});
    if let Some(data) = &e.data {
        error["data"] = data.clone();
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

/// Picks the era from `_meta` and runs the method.
fn dispatch(
    method: &str,
    params: Option<&Value>,
    ctx: &Ctx,
    opts: &Options,
) -> Result<Value, RpcError> {
    let params = match params {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(p)) => p.clone(),
        Some(_) => return Err(RpcError::new(INVALID_PARAMS, "params must be an object")),
    };
    let meta = params.get("_meta").and_then(Value::as_object);
    match meta.and_then(|m| m.get(VERSION_KEY)) {
        Some(version) if method != "initialize" => {
            let version = check_modern(version, meta)?;
            if LEGACY_VERSIONS.contains(&version) {
                return legacy(method, &params, ctx, opts);
            }
            modern(method, &params, ctx, opts).map(decorate)
        }
        _ => legacy(method, &params, ctx, opts),
    }
}

/// Checks the version first, then the required capabilities key.
fn check_modern<'a>(
    version: &'a Value,
    meta: Option<&Map<String, Value>>,
) -> Result<&'a str, RpcError> {
    let supported = supported_versions();
    let Some(v) = version.as_str().filter(|v| supported.contains(v)) else {
        return Err(RpcError {
            code: UNSUPPORTED_VERSION,
            message: "Unsupported protocol version".into(),
            data: Some(json!({"supported": supported, "requested": version})),
        });
    };
    if !meta.is_some_and(|m| m.contains_key(CAPABILITIES_KEY)) {
        let why = format!("_meta must hold {CAPABILITIES_KEY}");
        return Err(RpcError::new(INVALID_PARAMS, why));
    }
    Ok(v)
}

fn modern(
    method: &str,
    params: &Map<String, Value>,
    ctx: &Ctx,
    opts: &Options,
) -> Result<Value, RpcError> {
    match method {
        "server/discover" => Ok(with_cache_hints(
            json!({
                "supportedVersions": supported_versions(),
                "capabilities": {"tools": {}},
                "instructions": instructions(ctx),
            }),
            "private",
        )),
        "tools/list" => common(method, params, ctx, opts).map(|r| with_cache_hints(r, "public")),
        _ => common(method, params, ctx, opts),
    }
}

/// The 2026-07-28 caching page requires `ttlMs` and `cacheScope` on the
/// complete results of `server/discover` and `tools/list`. The tool list is
/// fixed for one binary. The discover result names the allowed owners from
/// the local config, so it is private.
fn with_cache_hints(mut result: Value, scope: &str) -> Value {
    if let Some(obj) = result.as_object_mut() {
        obj.insert("ttlMs".into(), json!(CACHE_TTL_MS));
        obj.insert("cacheScope".into(), json!(scope));
    }
    result
}

fn legacy(
    method: &str,
    params: &Map<String, Value>,
    ctx: &Ctx,
    opts: &Options,
) -> Result<Value, RpcError> {
    match method {
        "initialize" => Ok(initialize(params, ctx)),
        "server/discover" => {
            let why = format!("server/discover needs _meta {VERSION_KEY}");
            Err(RpcError::new(INVALID_PARAMS, why))
        }
        _ => common(method, params, ctx, opts),
    }
}

fn common(
    method: &str,
    params: &Map<String, Value>,
    ctx: &Ctx,
    opts: &Options,
) -> Result<Value, RpcError> {
    match method {
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools::definitions()})),
        "tools/call" => tools::call(params, ctx, opts),
        other => Err(RpcError::new(
            METHOD_NOT_FOUND,
            format!("Method not found: {other}"),
        )),
    }
}

/// Answers with the requested version when kifune supports it as a legacy
/// version, else with the latest legacy version.
fn initialize(params: &Map<String, Value>, ctx: &Ctx) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| LEGACY_VERSIONS.contains(v))
        .unwrap_or(LEGACY_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": server_info(),
        "instructions": instructions(ctx),
    })
}

/// Adds the fields that every modern result carries.
fn decorate(mut result: Value) -> Value {
    if let Some(obj) = result.as_object_mut() {
        obj.insert("resultType".into(), json!("complete"));
        obj.insert("_meta".into(), json!({ SERVER_INFO_KEY: server_info() }));
    }
    result
}

pub fn server_info() -> Value {
    json!({"name": "kifune", "version": env!("CARGO_PKG_VERSION")})
}

/// Tells the agent the offload flow in a few lines.
pub fn instructions(ctx: &Ctx) -> String {
    format!(
        "kifune runs heavy work (tests, builds) on a boat.dev sandbox. \
         1. Push your local changes: the sandbox clones from GitHub. \
         2. Call boat_up with repo owner/name. Only these owners work: {}. \
         3. Call delegate_task with target {{environmentId, projectId}} from the boat_up result. \
         4. Call boat_down as soon as the delegated task ends: an idle sandbox still costs money. \
         The reaper deletes a forgotten sandbox after {} idle minutes. \
         It also deletes a sandbox that gets no thread or exec within {} minutes of boat_up, \
         so delegate right after boat_up, or call boat_up again. \
         boat_up starts a {} sandbox. For a job that needs more RAM or cores, pass sandbox_type, \
         at most {}. {}{}",
        ctx.cfg.allowed_owners.join(", "),
        ctx.cfg.idle_minutes,
        ctx.cfg.idle_minutes,
        ctx.cfg.sandbox_type,
        ctx.cfg.max_sandbox_type,
        gh_note(&ctx.cfg),
        explicit_note(ctx)
    )
}

/// Says what gh can do on a sandbox for an allowed owner. It follows
/// `gh_signin`, because `up` signs gh in only when that key is true.
pub fn gh_note(cfg: &Config) -> String {
    if cfg.gh_signin {
        format!(
            "For the owners above, gh and git on the sandbox are signed in as {}. \
             Agents there can commit, push, and open PRs.",
            cfg.github_user
        )
    } else {
        "For the owners above, gh stays signed out on the sandbox (gh_signin is false), \
         so agents there cannot push or open PRs."
            .to_string()
    }
}

/// Names the explicit owners, or returns an empty string when there are
/// none. The text tells the agent that only the user's own words count.
fn explicit_note(ctx: &Ctx) -> String {
    let owners: Vec<&str> = ctx
        .cfg
        .explicit_owners
        .iter()
        .map(|e| e.owner.as_str())
        .collect();
    if owners.is_empty() {
        return String::new();
    }
    format!(
        " These owners work only when the user asks for them in the current request: {}. \
         For them, pass explicit_reason with the user's own words from that request. \
         They also need a live approval. If boat_up reports none, ask the user to run \
         kifune approve <owner/repo>, or kifune approve <owner> for every repo of the owner, \
         in their own terminal. Never run kifune approve yourself. \
         Never infer it. For them, gh stays signed out on the sandbox, so agents there cannot push.",
        owners.join(", ")
    )
}
