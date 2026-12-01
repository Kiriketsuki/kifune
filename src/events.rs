//! `events.jsonl` in the data dir: an append-only log of what kifune did.
//!
//! `state.json` holds only the live sandboxes, and `down` removes the
//! entry. This log keeps the history that `kifune stats` reads. Each line is
//! one JSON object with a schema version, the install id and a `kind`.
//!
//! Appends hold the state lock, so a line from the CLI never interleaves
//! with a line from the MCP reaper. kifune never rewrites a past line. The
//! reader skips a torn last line, an unknown version and an unknown kind,
//! so an old kifune can read a log that a newer one wrote.
//!
//! The log stays on this machine. kifune sends nothing from it over the
//! network.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Result, redact};
use crate::state::{self, Store};

mod local;

pub use local::utc_offset_minutes;

/// The log file name in the data dir, next to `state.json`.
pub const EVENTS_FILE: &str = "events.jsonl";

/// The schema version of each line.
pub const EVENT_VERSION: u32 = 1;

/// Cost keys to try, in order, when boat sends the cost as an object.
const COST_KEYS: [&str; 4] = ["dollars", "usd", "total", "amount"];

/// One micro-USD is a millionth of a dollar. Integer money keeps sums exact.
const MICROS_PER_DOLLAR: f64 = 1_000_000.0;

/// Why a sandbox went away.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DownReason {
    /// The user ran `kifune down` or the `boat_down` tool.
    User,
    /// The reaper saw no thread activity for the idle window.
    Idle,
    /// The reaper saw no thread at all for three idle windows.
    NeverUsed,
    /// The sandbox passed its time to live.
    Ttl,
    /// boat no longer listed the sandbox when the reaper looked.
    Gone,
    /// boat listed a sandbox of this install that state did not track.
    Untracked,
    /// A failed `up` deleted the sandbox it had made.
    Rollback,
}

impl DownReason {
    /// Maps a reaper reason word to a reason. An unknown word maps to `None`.
    pub fn from_reaper(word: &str) -> Option<DownReason> {
        match word {
            "idle" => Some(DownReason::Idle),
            "never-used" => Some(DownReason::NeverUsed),
            "ttl" => Some(DownReason::Ttl),
            "gone" => Some(DownReason::Gone),
            "orphan" => Some(DownReason::Untracked),
            _ => None,
        }
    }
}

/// Where the cost of a `down` line came from.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum CostSource {
    /// `GET /sandboxes/{id}/usage`: the dollars since creation.
    Usage,
    /// The `include=cost` field of the sandbox list. boat counts it from
    /// UTC midnight, so a sandbox that lived across midnight reads low.
    List,
    /// boat gave no cost.
    #[default]
    None,
}

/// The time one `up` step took. A step that ran twice, such as `serve`,
/// holds the sum of both runs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct StepTime {
    pub step: String,
    pub ms: u64,
}

/// One `up` run, written when it ends.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Up {
    /// `None` when the run failed before boat made a sandbox.
    pub sandbox_id: Option<String>,
    pub repo: String,
    pub git_ref: Option<String>,
    pub sandbox_type: String,
    pub steps: Vec<StepTime>,
    pub total_ms: u64,
    /// The step that failed, or `None` for a run that linked.
    pub failed_step: Option<String>,
}

/// The thread activity that the reaper saw on one sandbox, written just
/// before its `down` line. Times are unix seconds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Delegate {
    pub sandbox_id: String,
    pub repo: String,
    pub first_activity: Option<u64>,
    pub last_activity: u64,
}

/// One deleted sandbox.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Down {
    pub sandbox_id: String,
    /// `None` for a sandbox that neither state nor boat could name.
    pub repo: Option<String>,
    pub reason: DownReason,
    /// The boat cost read just before the delete, in micro-USD. `None`
    /// when boat gave no cost.
    pub cost_micros: Option<u64>,
    #[serde(default)]
    pub cost_source: CostSource,
    pub lifetime_secs: Option<u64>,
    /// The seconds since the last thread activity, or since creation for a
    /// sandbox with no activity.
    pub idle_secs: Option<u64>,
}

/// The payload of one line.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    Up(Up),
    Delegate(Delegate),
    Down(Down),
}

/// One line of the log.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub v: u32,
    pub install_id: String,
    /// Unix seconds when kifune wrote the line.
    pub at: u64,
    /// The local UTC offset in minutes at `at`. Stats use it for the hour
    /// and the day of the run.
    pub tz_offset_min: i32,
    #[serde(flatten)]
    pub body: Body,
}

impl Event {
    /// Builds an event for now, with the current local offset.
    pub fn now(install_id: &str, body: Body) -> Event {
        let at = crate::reaper::now_secs();
        Event {
            v: EVENT_VERSION,
            install_id: install_id.to_string(),
            at,
            tz_offset_min: utc_offset_minutes(at),
            body,
        }
    }
}

/// Returns the log path in the data dir of `store`.
pub fn path(store: &Store) -> PathBuf {
    store.dir().join(EVENTS_FILE)
}

/// Appends one line under the state lock. The caller must not hold the
/// lock, because the lock is not re-entrant.
pub fn append(store: &Store, event: &Event) -> Result<()> {
    let line = serde_json::to_string(event)? + "\n";
    let file = path(store);
    state::with_lock(&store.lock_path(), || append_line(&file, line.as_bytes()))
}

/// Appends `event` and reports a failure on stderr. A lost stats line must
/// never stop a delete or an `up`, so this returns nothing.
pub fn record(store: &Store, event: &Event) {
    if let Err(e) = append(store, event) {
        eprintln!(
            "kifune: cannot write the stats log: {}",
            redact(&e.to_string())
        );
    }
}

fn append_line(file: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new().create(true).append(true).open(file)?;
    f.write_all(bytes)?;
    f.flush()?;
    Ok(())
}

/// Reads every line that this kifune understands. A missing file gives an
/// empty list. A line that does not parse, or that has another version, is
/// skipped, so a torn last line from a crash never blocks the stats.
pub fn read(file: &Path) -> Result<Vec<Event>> {
    let text = match fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    Ok(parse(&text))
}

/// Parses log text. See `read` for the lines it skips.
pub fn parse(text: &str) -> Vec<Event> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Event>(l).ok())
        .filter(|e| e.v == EVENT_VERSION)
        .collect()
}

/// Converts a boat cost value to micro-USD. boat sends an object such as
/// `{"dollars": 0.00042, "seconds": 42}`. A bare number counts as dollars.
/// A negative or unknown value gives `None`.
pub fn cost_micros(cost: &Value) -> Option<u64> {
    let dollars = match cost {
        Value::Number(n) => n.as_f64(),
        Value::Object(o) => COST_KEYS.iter().find_map(|k| o.get(*k)?.as_f64()),
        _ => None,
    }?;
    if !dollars.is_finite() || dollars < 0.0 {
        return None;
    }
    // The cast saturates, and a real cost never comes near u64::MAX.
    Some((dollars * MICROS_PER_DOLLAR).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn down_event() -> Event {
        Event {
            v: 1,
            install_id: "0123456789abcdef".into(),
            at: 1_700_000_000,
            tz_offset_min: 480,
            body: Body::Down(Down {
                sandbox_id: "bx_example1".into(),
                repo: Some("octo-user/sample-repo".into()),
                reason: DownReason::Idle,
                cost_micros: Some(420),
                cost_source: CostSource::Usage,
                lifetime_secs: Some(42),
                idle_secs: Some(700),
            }),
        }
    }

    #[test]
    fn line_shape_is_flat_with_kind() {
        let v = serde_json::to_value(down_event()).unwrap();
        assert_eq!(v["kind"], "down");
        assert_eq!(v["v"], 1);
        assert_eq!(v["reason"], "idle");
        assert_eq!(v["install_id"], "0123456789abcdef");
    }

    #[test]
    fn parse_skips_torn_unknown_and_other_versions() {
        let good = serde_json::to_string(&down_event()).unwrap();
        let v2 = good.replace("\"v\":1", "\"v\":2");
        let odd = good.replace("\"kind\":\"down\"", "\"kind\":\"party\"");
        let torn = &good[..good.len() / 2];
        let text = format!("{good}\n\n{v2}\n{odd}\n{torn}");
        assert_eq!(parse(&text), vec![down_event()]);
    }

    #[test]
    fn cost_shapes() {
        assert_eq!(cost_micros(&json!({"dollars": 0.00042})), Some(420));
        assert_eq!(cost_micros(&json!(1.5)), Some(1_500_000));
        assert_eq!(cost_micros(&json!({"usd": 0.01})), Some(10_000));
        assert_eq!(cost_micros(&json!({"x": 1})), None);
        assert_eq!(cost_micros(&json!(-1)), None);
        assert_eq!(cost_micros(&json!("n/a")), None);
    }

    #[test]
    fn reaper_words_map() {
        assert_eq!(
            DownReason::from_reaper("orphan"),
            Some(DownReason::Untracked)
        );
        assert_eq!(
            DownReason::from_reaper("never-used"),
            Some(DownReason::NeverUsed)
        );
        assert_eq!(DownReason::from_reaper("what"), None);
    }

    #[test]
    fn append_then_read_round_trips() {
        let dir = std::env::temp_dir().join(format!(
            "kifune-events-{}-{}",
            std::process::id(),
            crate::reaper::now_secs()
        ));
        let store = Store::open(&dir);
        fs::create_dir_all(&dir).unwrap();
        append(&store, &down_event()).unwrap();
        append(&store, &down_event()).unwrap();
        assert_eq!(read(&path(&store)).unwrap().len(), 2);
        assert!(!store.lock_path().exists(), "the lock is released");
        fs::remove_dir_all(&dir).unwrap();
    }
}
