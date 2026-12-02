//! The four kifune tools: definitions with JSON Schema inputs, and calls.
//!
//! A malformed `tools/call` envelope or an unknown tool name is a protocol
//! error (-32602). A bad argument value and every domain failure is a tool
//! result with `isError: true`, so the model can read it and retry. Every
//! text in a result passes through `redact`. Each error that kifune turns
//! into text passes through `err_text` first, so boat text loses its
//! invisible characters and gets a length cap. The clean step runs on each
//! error, not on the whole reply, so a JSON report stays whole.

use serde_json::{Map, Value, json};

use super::protocol::{INVALID_PARAMS, RpcError};
use super::{Ctx, Options};
use crate::boat::ExecRequest;
use crate::bootstrap;
use crate::commands::{list, reap::KIFUNE_LABEL};
use crate::config;
use crate::error::redact;
use crate::events;
use crate::grant;
use crate::guard;
use crate::install;
use crate::reaper;
use crate::state;

const DEFAULT_EXEC_TIMEOUT: u64 = 120;

/// The `explicit_reason` description. The model reads it, so it says what
/// the value must be and that it must never be made up.
const EXPLICIT_REASON_DOC: &str = "Only for an owner in explicit_owners. Quote the user's own words from the current request that ask to run this repo on a sandbox. Never infer it, never reuse an earlier request, and never write it yourself. Leave it out when the user did not ask in this request. kifune logs it for the user to audit. The repo also needs a live approval that the user makes with kifune approve in their own terminal.";
const MAX_EXEC_TIMEOUT: u64 = 600;

/// The `job` description. kifune keeps only the kind and a fixed label,
/// but the model must still pass the command alone, with no env values.
const JOB_DOC: &str = "The command you will run on the sandbox, such as \"cargo test --workspace\". kifune sorts it into test, build, lint, bench or other, and picks a label such as \"cargo test\" from a fixed list for stats. It never stores the text. Pass the command only, with no env values or tokens.";

/// The `sandbox_type` description.
const SANDBOX_TYPE_DOC: &str = "The sandbox size for this job. small is 2 vCPU and 4 GB at half rate, default is 4 vCPU and 8 GB, large is 8 vCPU and 16 GB at 2x rate, and xlarge is 16 vCPU and 32 GB. Leave it out to use the config sandbox_type. Pick a bigger size only for a job that needs the RAM or the cores. kifune refuses a size above the config max_sandbox_type.";

/// The `outcome` description.
const OUTCOME_DOC: &str =
    "How the work on the sandbox ended: pass, fail or cancel. kifune records it for stats.";

/// What a tool returns: the text for the model and the error flag.
type Outcome = Result<String, String>;

pub fn definitions() -> Value {
    let id_prop = json!({"type": "string", "description": "Sandbox id from boat_up or boat_list"});
    json!([
        tool(
            "boat_up",
            "Start a boat.dev sandbox for a GitHub repo, link it to T3 Code, and return {sandboxId, environmentId, projectId, projectPath, url}. Pass environmentId and projectId as the delegate_task target. Push local changes first.",
            json!({
                "repo": {"type": "string", "description": "owner/name or a github.com URL"},
                "ref": {"type": "string", "description": "Branch or tag to clone. Default: the default branch"},
                "explicit_reason": {"type": "string", "description": EXPLICIT_REASON_DOC},
                "job": {"type": "string", "description": JOB_DOC},
                "sandbox_type": {"type": "string", "enum": config::SANDBOX_TYPES, "description": SANDBOX_TYPE_DOC}
            }),
            &["repo"]
        ),
        tool(
            "boat_list",
            "List the kifune sandboxes with state, age, idle time and cost.",
            json!({}),
            &[]
        ),
        tool(
            "boat_down",
            "Unlink and delete one sandbox, or every kifune sandbox with \"all\". Call it as soon as the delegated task ends: an idle sandbox still costs money.",
            json!({
                "sandbox_id": {"type": "string", "description": "Sandbox id, or \"all\""},
                "outcome": {"type": "string", "enum": ["pass", "fail", "cancel"], "description": OUTCOME_DOC}
            }),
            &["sandbox_id"]
        ),
        tool(
            "boat_exec",
            "Run a shell command on a kifune sandbox, in the repo directory, for debugging.",
            json!({
                "sandbox_id": id_prop,
                "command": {"type": "string", "description": "Shell command to run"},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": MAX_EXEC_TIMEOUT, "description": "Default 120"}
            }),
            &["sandbox_id", "command"]
        ),
    ])
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        }
    })
}

/// Runs `tools/call`. It returns a protocol error only for a bad envelope
/// or an unknown tool.
pub fn call(params: &Map<String, Value>, ctx: &Ctx, opts: &Options) -> Result<Value, RpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::new(INVALID_PARAMS, "tools/call needs a string name"))?;
    let args = match params.get("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(a)) => a.clone(),
        Some(_) => return Err(RpcError::new(INVALID_PARAMS, "arguments must be an object")),
    };
    let outcome = match name {
        "boat_up" => boat_up(&args, ctx, opts),
        "boat_list" => boat_list(ctx),
        "boat_down" => boat_down(&args, ctx),
        "boat_exec" => boat_exec(&args, ctx),
        other => {
            return Err(RpcError::new(
                INVALID_PARAMS,
                format!("Unknown tool: {other}"),
            ));
        }
    };
    let (text, is_error) = match outcome {
        Ok(t) => (t, false),
        Err(t) => (t, true),
    };
    // `boat_exec` masks each output field before the JSON escape. A second
    // mask over the escaped JSON could break an escape such as `\n`.
    let text = if name == "boat_exec" {
        text
    } else {
        redact(&text)
    };
    Ok(json!({
        "content": [{"type": "text", "text": text}],
        "isError": is_error
    }))
}

/// Turns one error into reply text. The error can hold boat or remote
/// text, so it gets the clean step of `events::clean_text`.
fn err_text(e: crate::Error) -> String {
    events::clean_text(&e.to_string())
}

fn str_arg<'a>(args: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} is required and must be a non-empty string"))
}

/// Runs the guard before anything else, so a refused repo makes no boat
/// or T3 call. An explicit owner needs `explicit_reason`. bootstrap checks
/// the ref characters itself.
fn boat_up(args: &Map<String, Value>, ctx: &Ctx, opts: &Options) -> Outcome {
    let repo = guard::parse(str_arg(args, "repo")?).map_err(|e| e.to_string())?;
    let explicit = explicit_arg(args)?;
    let now = grant::now().map_err(|e| e.to_string())?;
    grant::authorize(&repo, &ctx.cfg, explicit, &ctx.store, now).map_err(|e| e.to_string())?;
    let git_ref = match args.get("ref") {
        None | Some(Value::Null) => None,
        Some(_) => Some(str_arg(args, "ref")?),
    };
    let job = optional_str(args, "job")?;
    let cfg =
        config::with_sandbox_type(&ctx.cfg, sandbox_type_arg(args)?).map_err(|e| e.to_string())?;
    let deps = bootstrap::Deps {
        boat: ctx.boat.as_ref(),
        t3: ctx.t3.as_ref(),
        gh: opts.gh.as_ref(),
        store: &ctx.store,
    };
    let out = bootstrap::up(&deps, &cfg, &repo, git_ref, explicit, job).map_err(err_text)?;
    serde_json::to_string(&out).map_err(|e| e.to_string())
}

/// Reads `sandbox_type` as given. A blank value passes through, so
/// `config::with_sandbox_type` refuses it with the list of types.
fn sandbox_type_arg(args: &Map<String, Value>) -> Result<Option<&str>, String> {
    match args.get("sandbox_type") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err("sandbox_type must be a string".to_string()),
    }
}

/// Reads `explicit_reason` as given. A blank value passes through, so the
/// guard refuses it with the explicit owner refusal, not a generic one.
fn explicit_arg(args: &Map<String, Value>) -> Result<Option<&str>, String> {
    match args.get("explicit_reason") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err("explicit_reason must be a string".to_string()),
    }
}

/// Reads an optional string. A missing, null or blank value gives `None`.
/// The error never quotes the value, because a job text can hold a secret.
fn optional_str<'a>(args: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim()).filter(|s| !s.is_empty())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

/// Reads the optional `outcome` word.
fn outcome_arg(args: &Map<String, Value>) -> Result<Option<events::Outcome>, String> {
    let Some(word) = optional_str(args, "outcome")? else {
        return Ok(None);
    };
    events::Outcome::from_word(word)
        .map(Some)
        .ok_or_else(|| format!("outcome must be {}", events::OUTCOME_WORDS))
}

fn boat_list(ctx: &Ctx) -> Outcome {
    let rows = list::rows(
        ctx.boat.as_ref(),
        &ctx.store,
        reaper::now_secs(),
        &ctx.cfg.install_id,
    )
    .map_err(err_text)?;
    serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())
}

fn boat_down(args: &Map<String, Value>, ctx: &Ctx) -> Outcome {
    let target = str_arg(args, "sandbox_id")?;
    let outcome = outcome_arg(args)?;
    let managed = managed_ids(ctx)?;
    let ids: Vec<String> = if target == "all" {
        managed
    } else if managed.iter().any(|m| m == target) {
        vec![target.to_string()]
    } else {
        return Err(format!("{target} is not a kifune sandbox"));
    };
    let why = bootstrap::Why {
        reason: bootstrap::DownReason::User,
        install_id: &ctx.cfg.install_id,
        outcome,
    };
    let results: Vec<(String, Option<String>)> = ids
        .iter()
        .map(|id| {
            let err =
                bootstrap::down(ctx.boat.as_ref(), ctx.t3.as_ref(), &ctx.store, id, &why).err();
            (id.clone(), err.map(err_text))
        })
        .collect();
    let report: Vec<Value> = results
        .iter()
        .map(|(id, err)| json!({"sandboxId": id, "ok": err.is_none(), "error": err}))
        .collect();
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    if results.iter().any(|(_, e)| e.is_some()) {
        return Err(text);
    }
    Ok(text)
}

/// Returns the ids in state plus the boat ids with this install's label,
/// without duplicates. The tools act only on these ids, so they never touch
/// a sandbox of another install or one with no install label.
fn managed_ids(ctx: &Ctx) -> Result<Vec<String>, String> {
    let tracked = ctx.store.load().map_err(|e| e.to_string())?.sandboxes;
    let listed = ctx.boat.list_labelled(KIFUNE_LABEL).map_err(err_text)?;
    let mut ids: Vec<String> = tracked.into_iter().map(|e| e.sandbox_id).collect();
    for s in listed {
        if install::is_mine(&s, &ctx.cfg.install_id) && !ids.contains(&s.id) {
            ids.push(s.id);
        }
    }
    Ok(ids)
}

/// Runs `exec_reply` and masks every error string. The reply sink skips
/// its own mask for `boat_exec`, so each error must pass `clean_text` here.
/// The exec reply JSON has its fields masked already.
fn boat_exec(args: &Map<String, Value>, ctx: &Ctx) -> Outcome {
    match exec_reply(args, ctx) {
        Ok((text, true)) => Ok(text),
        Ok((text, false)) => Err(text),
        Err(e) => Err(events::clean_text(&e)),
    }
}

/// Runs one exec. It returns the reply JSON and true when the command
/// exited with 0, or an error string that the caller masks.
fn exec_reply(args: &Map<String, Value>, ctx: &Ctx) -> Result<(String, bool), String> {
    let id = str_arg(args, "sandbox_id")?;
    let command = str_arg(args, "command")?;
    let timeout = exec_timeout(args.get("timeout_seconds"))?;
    if !managed_ids(ctx)?.iter().any(|m| m == id) {
        return Err(format!("{id} is not a kifune sandbox"));
    }
    let cwd = ctx
        .store
        .load()
        .ok()
        .and_then(|s| s.sandboxes.into_iter().find(|e| e.sandbox_id == id))
        .and_then(|e| reaper::project_path(&e.repo));
    let req = ExecRequest {
        command: command.to_string(),
        cwd,
        timeout_seconds: timeout,
        ..ExecRequest::default()
    };
    // The start mark holds the sandbox until the exec can no longer run,
    // whatever `idle_minutes` is. The end mark clears it and starts the
    // idle clock.
    // If the start mark fails to save, this one call runs with no hold. The
    // reaper can then reap the sandbox mid-run, as it could before #47.
    // kifune accepts that, because a failed state write is rare.
    let hold = state::ExecHold::new(reaper::now_secs() + u64::from(timeout) + EXEC_SLACK_SECS);
    mark_exec(ctx, |s, now| state::start_exec(s, id, now, &hold));
    let out = ctx.boat.exec(id, &req);
    mark_exec(ctx, |s, now| state::end_exec(s, id, now, &hold.id));
    let out = out.map_err(err_text)?;
    let text = serde_json::to_string_pretty(&json!({
        "exitCode": out.exit_code,
        "timedOut": out.timed_out,
        // An invisible character inside a token would hide it from
        // `redact`. The output keeps its length, so a failed test run
        // still shows its last lines. `redact` runs before the JSON escape. After the escape, a
        // quoted `"pairing_code": "AB12"` reads `\"AB12\"`, and the mask
        // no longer sees the value.
        "stdout": redact(&events::exec_output(&out.stdout)),
        "stderr": redact(&events::exec_output(&out.stderr)),
    }))
    .map_err(|e| e.to_string())?;
    Ok((text, !out.timed_out && out.exit_code == Some(0)))
}

/// The time past the exec timeout that the reaper still waits, for the
/// network trips around the exec.
const EXEC_SLACK_SECS: u64 = 60;

/// Records exec activity for a tracked sandbox. A failed write goes to
/// stderr and never fails the exec.
fn mark_exec(ctx: &Ctx, mark: impl Fn(&state::State, u64) -> state::State) {
    let now = reaper::now_secs();
    if let Err(e) = ctx.store.update(|s| mark(&s, now)) {
        crate::stderr_line!(
            "kifune: cannot mark exec activity: {}",
            crate::events::clean_text(&e.to_string())
        );
    }
}

fn exec_timeout(value: Option<&Value>) -> Result<u32, String> {
    let secs = match value {
        None | Some(Value::Null) => DEFAULT_EXEC_TIMEOUT,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_EXEC_TIMEOUT).contains(n))
            .ok_or_else(|| {
                format!("timeout_seconds must be an integer in 1..={MAX_EXEC_TIMEOUT}")
            })?,
    };
    u32::try_from(secs).map_err(|e| e.to_string())
}
