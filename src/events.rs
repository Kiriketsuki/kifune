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
//! kifune sends nothing from the log to boat or to any service. The one
//! copy that leaves the machine is `kifune stats --export`, which a peer
//! in `peers` reads over SSH. The export drops each explicit reason.

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod job;
mod local;
mod log;
mod machine;
mod text;

pub use job::{
    Job, JobKind, Label, OTHER_LABEL, OUTCOME_WORDS, Outcome, SUBCOMMANDS, TOOLS, classify,
};
pub use local::utc_offset_minutes;
pub use log::{
    EVENTS_FILE, LogRead, OLD_EVENTS_FILE, ROTATE_AT, append, old_path, parse, path, read,
    read_dir, record,
};
pub use machine::Machine;
pub use text::{
    MAX_ERROR_CHARS, MAX_RAW_CHARS, clean_text, exec_output, prepare, prepare_lines,
    prepare_lines_whole, short_text, strip_escapes,
};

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
    /// The reaper saw no thread and no exec for one idle window. Before
    /// issue #47 the wait was three idle windows.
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
    /// The kind of the job that the caller named. Lines from v0.2 and
    /// earlier have no job fields.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub job_kind: Option<JobKind>,
    /// `other`, `<tool>` or `<tool> <subcommand>`, from the fixed
    /// vocabulary in `job::label`. kifune never stores the job text.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub job_label: Option<String>,
    /// The local 1 minute load average at the start of `up`, times 100.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub load_1m_x100: Option<u32>,
    /// The local free RAM at the start of `up`, in MiB.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub free_ram_mib: Option<u64>,
    /// The busy heavy-job governor slots at the start of `up`.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub governor_busy: Option<u32>,
    /// The heavy-job governor slots in all, busy or free.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub governor_slots: Option<u32>,
    /// The boat error code when `create` failed, such as
    /// `subscription_required`.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub error_code: Option<String>,
    /// The boat error message when `create` failed, after `short_text`:
    /// cleaned of control, format and separator characters, masked, and cut
    /// to `MAX_ERROR_CHARS`. It comes
    /// from the `message` field of a JSON error, never from a raw body.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub error_message: Option<String>,
}

impl Up {
    /// Sets the job fields from `job`.
    pub fn with_job(self, job: Option<&Job>) -> Up {
        Up {
            job_kind: job.map(|j| j.kind),
            job_label: job.map(|j| j.label.clone()),
            ..self
        }
    }

    /// Sets the machine fields from `m`.
    pub fn with_machine(self, m: Machine) -> Up {
        Up {
            load_1m_x100: m.load_1m_x100,
            free_ram_mib: m.free_ram_mib,
            governor_busy: m.governor_busy,
            governor_slots: m.governor_slots,
            ..self
        }
    }

    /// Sets the error fields from the boat error code and message of a
    /// failed `create`. Each text is cleaned and cut by `short_text`.
    pub fn with_boat_error(self, err: Option<(String, String)>) -> Up {
        let (code, message) = err.unzip();
        Up {
            error_code: code.map(|c| short_text(&c)).filter(|c| !c.is_empty()),
            error_message: message.map(|m| short_text(&m)).filter(|m| !m.is_empty()),
            ..self
        }
    }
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
    /// How the work ended, when the caller of `down` said so. The reaper
    /// and a rollback leave it out.
    #[serde(
        default,
        deserialize_with = "job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub outcome: Option<Outcome>,
}

/// One `up` that passed the guard through `explicit_owners`. `up` writes
/// it before any network call, and refuses to go on when the write fails,
/// so no explicit use goes unlogged. `reason` quotes the user's request.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Explicit {
    pub repo: String,
    /// The account whose token clones the repo.
    pub github_user: String,
    /// At most `MAX_REASON_CHARS` characters.
    pub reason: String,
    /// The id of the `kifune approve` grant that allowed this use. Lines
    /// from kifune before the grants lack it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<String>,
}

/// The longest reason that an `explicit` line keeps, in characters. A
/// longer reason is cut, so one request cannot grow the log without limit.
pub const MAX_REASON_CHARS: usize = 2000;

/// The payload of one line.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    Up(Up),
    Delegate(Delegate),
    Down(Down),
    Explicit(Explicit),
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
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn down_event() -> Event {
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
                outcome: None,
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
    fn explicit_line_shape() {
        let e = Event {
            body: Body::Explicit(Explicit {
                repo: "example-org/sample-repo".into(),
                github_user: "example-user".into(),
                reason: "run the tests".into(),
                grant: Some("00112233aabbccdd".into()),
            }),
            ..down_event()
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "explicit");
        assert_eq!(v["github_user"], "example-user");
        assert_eq!(v["reason"], "run the tests");
        assert_eq!(v["grant"], "00112233aabbccdd");
        assert_eq!(parse(&serde_json::to_string(&e).unwrap()), vec![e]);
    }

    /// An `explicit` line from kifune before the grants reads with no grant.
    #[test]
    fn old_explicit_line_reads_without_a_grant() {
        let old = r#"{"v":1,"install_id":"0123456789abcdef","at":1700000000,"tz_offset_min":480,"kind":"explicit","repo":"example-org/sample-repo","github_user":"example-user","reason":"run the tests"}"#;
        let got = parse(old);
        assert_eq!(got.len(), 1);
        match &got[0].body {
            Body::Explicit(x) => assert_eq!(x.grant, None),
            other => panic!("{other:?}"),
        }
    }

    /// An `up` line and a `down` line as v0.2.1 wrote them.
    const OLD_UP: &str = r#"{"v":1,"install_id":"0123456789abcdef","at":1700000000,"tz_offset_min":480,"kind":"up","sandbox_id":"bx_example1","repo":"octo-user/sample-repo","git_ref":null,"sandbox_type":"default","steps":[{"step":"create","ms":900}],"total_ms":900,"failed_step":null}"#;
    const OLD_DOWN: &str = r#"{"v":1,"install_id":"0123456789abcdef","at":1700000000,"tz_offset_min":480,"kind":"down","sandbox_id":"bx_example1","repo":"octo-user/sample-repo","reason":"idle","cost_micros":420,"cost_source":"usage","lifetime_secs":42,"idle_secs":700}"#;

    fn up_body() -> Up {
        Up {
            sandbox_id: Some("bx_example1".into()),
            repo: "octo-user/sample-repo".into(),
            git_ref: None,
            sandbox_type: "default".into(),
            steps: vec![StepTime {
                step: "create".into(),
                ms: 900,
            }],
            total_ms: 900,
            failed_step: None,
            job_kind: None,
            job_label: None,
            load_1m_x100: None,
            free_ram_mib: None,
            governor_busy: None,
            governor_slots: None,
            error_code: None,
            error_message: None,
        }
    }

    #[test]
    fn old_lines_still_read() {
        let got = parse(&format!(
            "{OLD_UP}
{OLD_DOWN}"
        ));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].body, Body::Up(up_body()));
        assert_eq!(got[1], down_event());
    }

    #[test]
    fn a_line_without_new_fields_keeps_the_old_shape() {
        let line = serde_json::to_value(down_event()).unwrap();
        let old: Value = serde_json::from_str(OLD_DOWN).unwrap();
        assert_eq!(line, old);
    }

    #[test]
    fn boat_error_is_redacted_flattened_and_cut() {
        let token = format!("ghp_{}", "a".repeat(36));
        let long = format!("line one\nline two {token} {}", "x".repeat(400));
        let up = up_body().with_boat_error(Some(("subscription_required".into(), long)));
        assert_eq!(up.error_code.as_deref(), Some("subscription_required"));
        let msg = up.error_message.unwrap();
        assert!(msg.starts_with("line one line two ***"), "{msg}");
        assert!(!msg.contains("ghp_"), "{msg}");
        assert_eq!(msg.chars().count(), MAX_ERROR_CHARS);
        let none = up_body().with_boat_error(None);
        assert_eq!((none.error_code, none.error_message), (None, None));
        let blank = up_body().with_boat_error(Some(("unknown".into(), " ".into())));
        assert_eq!(blank.error_message, None);
        let no_code = up_body().with_boat_error(Some((" \n\u{200B}".into(), "boom".into())));
        assert_eq!(no_code.error_code, None);
        assert_eq!(no_code.error_message.as_deref(), Some("boom"));
    }

    #[test]
    fn new_fields_round_trip() {
        let job = Job::new("FOO=bar cargo test --workspace").unwrap();
        let m = Machine {
            load_1m_x100: Some(123),
            free_ram_mib: Some(2048),
            governor_busy: Some(2),
            governor_slots: Some(5),
        };
        let up = Event {
            body: Body::Up(up_body().with_job(Some(&job)).with_machine(m)),
            ..down_event()
        };
        let v = serde_json::to_value(&up).unwrap();
        assert_eq!(v["job_kind"], "test");
        assert_eq!(v["job_label"], "cargo test");
        assert!(v.get("job").is_none());
        assert_eq!(v["load_1m_x100"], 123);
        assert_eq!(v["free_ram_mib"], 2048);
        assert_eq!(v["governor_busy"], 2);
        assert_eq!(v["governor_slots"], 5);
        assert_eq!(parse(&serde_json::to_string(&up).unwrap()), vec![up]);

        let mut down = down_event();
        if let Body::Down(d) = &mut down.body {
            d.outcome = Some(Outcome::Fail);
        }
        let v = serde_json::to_value(&down).unwrap();
        assert_eq!(v["outcome"], "fail");
        assert_eq!(parse(&serde_json::to_string(&down).unwrap()), vec![down]);
    }

    /// Adds `fields` to the end of the JSON object in `line`.
    fn with_fields(line: &str, fields: &str) -> String {
        format!("{},{fields}}}", &line[..line.len() - 1])
    }

    #[test]
    fn unknown_new_values_read_as_none_or_other() {
        let down = with_fields(OLD_DOWN, r#""outcome":"exploded""#);
        assert_eq!(parse(&down), vec![down_event()]);
        let up = with_fields(
            OLD_UP,
            r#""job_kind":"deploy","load_1m_x100":-5,"governor_busy":"x""#,
        );
        let got = parse(&up);
        let Body::Up(u) = &got[0].body else {
            panic!("not an up line")
        };
        assert_eq!(u.job_kind, Some(JobKind::Other));
        assert_eq!((u.load_1m_x100, u.governor_busy), (None, None));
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
}
