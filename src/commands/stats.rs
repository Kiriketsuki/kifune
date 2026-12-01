//! `kifune stats`: read `events.jsonl` and print the report.
//!
//! It reads only the data dir. It needs no boat key, no t3 CLI and no
//! network, so it works offline and before `init`.

use crate::config;
use crate::error::{Error, Result};
use crate::events;
use crate::guard;
use crate::paths;
use crate::reaper;
use crate::stats::calendar;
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
}

impl Default for Options {
    fn default() -> Self {
        Options {
            json: false,
            since: None,
            repo: None,
            style: Style::Sectioned,
            ascii: false,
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
