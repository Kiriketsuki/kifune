//! `kifune stats`: read `events.jsonl` and print the report.
//!
//! The local stats read only the data dir. They need no boat key, no t3
//! CLI and no network, so they work offline and before `init`. The `Plan`
//! section makes two short boat calls, `GET /limits` and `GET /me`, with
//! the stored key. `--offline`, or no config or key, skips them. A failed
//! call gives one `plan: unavailable` line and keeps the rest.

use crate::boat::{BoatApi, HttpBoat};
use crate::config;
use crate::error::{Error, Result, redact};
use crate::events::{self, Event};
use crate::guard;
use crate::paths;
use crate::reaper;
use crate::stats::calendar;
use crate::stats::plan::{self, PlanSection};
use crate::stats::render::{self, Charset, Style};
use crate::stats::{self, Clock, Filter};

/// The parsed `kifune stats` flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub json: bool,
    pub since: Option<String>,
    pub repo: Option<String>,
    pub style: Style,
    pub ascii: bool,
    /// Skips the boat calls of the `Plan` section.
    pub offline: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            json: false,
            since: None,
            repo: None,
            style: Style::Sectioned,
            ascii: false,
            offline: false,
        }
    }
}

/// Builds the filter. A bad date or repo is a usage error.
pub fn filter(o: &Options) -> Result<Filter> {
    let since = o
        .since
        .as_deref()
        .map(|d| {
            calendar::parse_date(d).ok_or_else(|| {
                Error::Usage(format!("--since wants a date as YYYY-MM-DD, not {d:?}"))
            })
        })
        .transpose()?;
    let repo = o
        .repo
        .as_deref()
        .map(|r| guard::parse(r).map(|p| p.slug()))
        .transpose()?;
    Ok(Filter { since, repo })
}

/// Parses a `--style` value.
pub fn parse_style(text: &str) -> Result<Style> {
    match text {
        "dense" => Ok(Style::Dense),
        "sectioned" => Ok(Style::Sectioned),
        other => Err(Error::Usage(format!(
            "--style wants dense or sectioned, not {other:?}"
        ))),
    }
}

/// Returns the process exit code on success.
pub fn run(o: &Options) -> Result<i32> {
    let filter = filter(o)?;
    let dir = config::data_dir()?;
    let read = events::read_dir(&dir)?;
    let log = read.events;
    let now = reaper::now_secs();
    let clock = Clock {
        now,
        tz_offset_min: events::utc_offset_minutes(now),
    };
    let report = stats::Report {
        log_rotated: read.rotated,
        plan: Some(plan_section(o, &log, clock)),
        ..stats::compute(&log, &filter, clock)
    };
    if o.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(0);
    }
    let cs = if o.ascii {
        Charset::Ascii
    } else {
        render::charset(&paths::process_env, cfg!(windows))
    };
    print!("{}", render::render(&report, o.style, cs));
    Ok(0)
}

/// Reads the plan from boat with the stored key. `--offline`, a missing
/// config and a missing key skip the calls.
fn plan_section(o: &Options, log: &[Event], clock: Clock) -> PlanSection {
    let skip = |reason: &str| PlanSection::Skipped {
        reason: reason.to_string(),
    };
    if o.offline {
        return skip("--offline");
    }
    let Ok(cfg) = config::load_no_write() else {
        return skip("kifune is not set up");
    };
    let Ok(key) = config::api_key() else {
        return skip("no boat key");
    };
    fetch_plan(&HttpBoat::new(cfg.api_base.clone(), key), log, clock)
}

/// Reads `GET /limits`, then `GET /me`. A failed `/limits` call makes the
/// plan unavailable. A failed `/me` call leaves the account unknown.
pub fn fetch_plan(boat: &dyn BoatApi, log: &[Event], clock: Clock) -> PlanSection {
    match boat.limits() {
        Ok(Some(limits)) => {
            let me = boat.me().ok().flatten();
            PlanSection::Live(Box::new(plan::build(&limits, me.as_ref(), log, clock)))
        }
        Ok(None) => PlanSection::Skipped {
            reason: "this boat client reads no plan".to_string(),
        },
        Err(e) => PlanSection::Unavailable {
            reason: unavailable_reason(&e),
        },
    }
}

/// The reason text of an unavailable plan. A 401 or 403 names the scope
/// that the key needs.
pub fn unavailable_reason(e: &Error) -> String {
    match e {
        Error::Boat {
            status: 401 | 403,
            code,
            ..
        } => format!("boat refused the key ({code}). The plan needs account.read"),
        Error::Boat { status, code, .. } => format!("boat answered {status} {code}"),
        other => redact(&other.to_string()),
    }
}
