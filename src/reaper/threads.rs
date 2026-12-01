//! The parser for `t3 thread list --json` output.
//!
//! T9 captured the real shape on a sandbox with T3 v0.1.13 (fixtures in
//! `tests/fixtures/t3/0.1.13/thread-list-*.json`). The output is a top-level array.
//! Each thread carries `status` (`running`, `waiting`, `completed` seen),
//! `updatedAt` and `createdAt` as RFC 3339 strings, and an array
//! `pendingBackgroundTasks`. The older guessed keys stay as fallbacks for a
//! thread that has no `status` string.

use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::reaper::clock::parse_rfc3339;

/// Status values that mean a thread does work now. The parser compares
/// them in lower case, with `-` and spaces read as `_`. T3 reports
/// `waiting` while the agent waits on a background task, so it counts.
pub const BUSY_STATUSES: [&str; 8] = [
    "preparing",
    "queued",
    "starting",
    "running",
    "waiting",
    "pending",
    "in_progress",
    "busy",
];

/// The real status key in T3 v0.1.13.
const STATUS_KEY: &str = "status";

/// Fallback keys that can hold a thread status. The match ignores case.
const FALLBACK_STATUS_KEYS: [&str; 4] = ["status", "state", "runstatus", "turnstatus"];

/// Keys of nested objects that can hold the status one level down.
const NESTED_KEYS: [&str; 2] = ["latestturn", "session"];

/// Keys of a wrapper object that can hold the thread array.
const LIST_KEYS: [&str; 3] = ["threads", "items", "data"];

/// The array of tasks that the agent still waits on.
const BACKGROUND_KEY: &str = "pendingBackgroundTasks";

/// Keys that hold a thread activity time. The parser takes the latest.
const ACTIVITY_KEYS: [&str; 3] = ["updatedAt", "lastActivityAt", "createdAt"];

/// What one probe learned about the threads of a sandbox project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Probe {
    /// A thread does work now.
    pub busy: bool,
    /// The number of threads in the project.
    pub threads: usize,
    /// The latest thread activity time in unix seconds, if any thread has one.
    pub latest_activity: Option<u64>,
    /// The earliest activity time of any thread, such as the oldest
    /// `createdAt`. The stats log uses it as the start of the job.
    pub earliest_activity: Option<u64>,
}

/// Reads `t3 thread list --json` output.
///
/// - An empty thread list gives a probe with no threads.
/// - Threads that all lack a known status key give an error.
/// - Idle threads without any activity time give an error. The reaper
///   cannot then tell when the last work ended, so it keeps the sandbox.
/// - Output that is not JSON, or JSON without a thread list, gives an error.
pub fn parse_probe(stdout: &str) -> Result<Probe> {
    let value: Value = serde_json::from_str(stdout.trim())
        .map_err(|_| Error::T3("thread list output is not JSON".into()))?;
    let threads = thread_array(&value)
        .ok_or_else(|| Error::T3("thread list JSON holds no thread array".into()))?;
    if threads.is_empty() {
        return Ok(Probe::default());
    }
    let statuses: Vec<String> = threads.iter().flat_map(thread_statuses).collect();
    if statuses.is_empty() {
        return Err(Error::T3("no thread has a known status field".into()));
    }
    let busy = statuses.iter().any(|s| BUSY_STATUSES.contains(&s.as_str()))
        || threads.iter().any(has_background_tasks);
    let latest_activity = threads.iter().filter_map(activity_time).max();
    let earliest_activity = threads.iter().filter_map(first_activity_time).min();
    if !busy && latest_activity.is_none() {
        return Err(Error::T3("no idle thread has an activity time".into()));
    }
    Ok(Probe {
        busy,
        threads: threads.len(),
        latest_activity,
        earliest_activity,
    })
}

/// Returns only the busy flag of `parse_probe`.
pub fn parse_busy(stdout: &str) -> Result<bool> {
    parse_probe(stdout).map(|p| p.busy)
}

/// Finds the thread array: the top level, or one wrapper key down.
fn thread_array(value: &Value) -> Option<&Vec<Value>> {
    if let Value::Array(items) = value {
        return Some(items);
    }
    let obj = value.as_object()?;
    obj.iter()
        .find(|(k, v)| LIST_KEYS.contains(&k.to_ascii_lowercase().as_str()) && v.is_array())
        .and_then(|(_, v)| v.as_array())
}

/// Returns the normalised status values of one thread. The real `status`
/// string wins. Without it, the parser reads the fallback keys on the
/// thread and one nested level under `latestTurn` or `session`.
fn thread_statuses(thread: &Value) -> Vec<String> {
    let Some(obj) = thread.as_object() else {
        return Vec::new();
    };
    if let Some(s) = obj.get(STATUS_KEY).and_then(Value::as_str) {
        return vec![normalise(s)];
    }
    let nested = obj
        .iter()
        .filter(|(k, _)| NESTED_KEYS.contains(&k.to_ascii_lowercase().as_str()))
        .flat_map(|(_, v)| v.as_object().map(fallback_statuses).unwrap_or_default());
    fallback_statuses(obj).into_iter().chain(nested).collect()
}

fn fallback_statuses(obj: &Map<String, Value>) -> Vec<String> {
    obj.iter()
        .filter(|(k, _)| FALLBACK_STATUS_KEYS.contains(&k.to_ascii_lowercase().as_str()))
        .filter_map(|(_, v)| status_text(v))
        .map(|s| normalise(&s))
        .collect()
}

/// A status is a string, or an object whose `type` or `status` is a string.
fn status_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o
            .get("type")
            .or_else(|| o.get("status"))
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

fn normalise(s: &str) -> String {
    s.trim().to_ascii_lowercase().replace(['-', ' '], "_")
}

/// True when the thread lists a background task that the agent waits on.
fn has_background_tasks(thread: &Value) -> bool {
    thread
        .get(BACKGROUND_KEY)
        .and_then(Value::as_array)
        .is_some_and(|tasks| !tasks.is_empty())
}

/// Returns the earliest parseable activity time of one thread.
fn first_activity_time(thread: &Value) -> Option<u64> {
    ACTIVITY_KEYS
        .iter()
        .filter_map(|k| thread.get(*k)?.as_str())
        .filter_map(parse_rfc3339)
        .min()
}

/// Returns the latest parseable activity time of one thread.
fn activity_time(thread: &Value) -> Option<u64> {
    ACTIVITY_KEYS
        .iter()
        .filter_map(|k| thread.get(*k)?.as_str())
        .filter_map(parse_rfc3339)
        .max()
}
