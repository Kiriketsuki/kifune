//! `kifune stats`: read `events.jsonl` and print the report.
//!
//! The local stats read only the data dir. They need no boat key, no t3
//! CLI and no network, so they work offline and before `init`. The `Plan`
//! section makes two short boat calls, `GET /limits` and `GET /me`, with
//! the stored key. `--offline`, or no config or key, skips them. A failed
//! call gives one `plan: unavailable` line and keeps the rest. Each peer in
//! `peers` adds its events through `kifune stats --export` over SSH. See
//! `peers`.

use crate::boat::{BoatApi, HttpBoat};
use crate::config;
use crate::error::{Error, Result, redact};
use crate::events::{self, Event};
use crate::guard;
use crate::paths;
use crate::reaper;
use crate::stats::calendar;
use crate::stats::color;
use crate::stats::plan::{self, PlanSection};
use crate::stats::render::{self, Charset, Style};
use crate::stats::{self, Clock, Filter};

pub mod card;
pub mod import;
pub mod merge;
pub mod paired;
pub mod peers;
pub mod publish;
pub mod settings;

pub use merge::{export, merge};

/// The parsed `kifune stats` flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub json: bool,
    pub since: Option<String>,
    pub repo: Option<String>,
    pub style: Style,
    pub ascii: bool,
    /// Skips the boat calls of the `Plan` section and the peer reads.
    pub offline: bool,
    /// Keeps the events of one machine, by the name that the report shows.
    pub machine: Option<String>,
    /// Shows each explicit-owner repo by name in the text report.
    pub show_private: bool,
    /// Prints this machine's events as JSON lines, for a peer to read.
    pub export: bool,
    /// Writes the stats card to this `.svg` path, and an HTML page next to it.
    pub card: Option<String>,
    /// Render local card files in the engraved ocean theme.
    pub ocean_card: bool,
    /// Puts the stats card in the secret gist of `github_user`.
    pub publish: bool,
    /// Lets `--publish` make the gist the first time.
    pub yes: bool,
    /// The `--color` flag of the terminal report.
    pub color: color::Choice,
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
            machine: None,
            show_private: false,
            export: false,
            card: None,
            ocean_card: false,
            publish: false,
            yes: false,
            color: color::Choice::Auto,
        }
    }
}

/// Builds the filter. `today` is the local day number that `7d` and `30d`
/// count back from. A bad date, repo or machine is a usage error.
pub fn filter(o: &Options, today: i64) -> Result<Filter> {
    let since = match o.since.as_deref() {
        None => None,
        Some(d) => calendar::parse_since(d, today).ok_or_else(|| {
            Error::Usage(format!(
                "--since wants 7d, 30d, all or a date as YYYY-MM-DD, not {d:?}"
            ))
        })?,
    };
    let repo = o
        .repo
        .as_deref()
        .map(|r| guard::parse(r).map(|p| p.slug()))
        .transpose()?;
    let machine = o
        .machine
        .as_deref()
        .map(|m| {
            let name = m.trim().to_ascii_lowercase();
            if config::is_valid_peer(&name) {
                Ok(name)
            } else {
                Err(Error::Usage(format!(
                    "--machine wants a host name, not {m:?}"
                )))
            }
        })
        .transpose()?;
    Ok(Filter {
        since,
        repo,
        machine,
    })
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
    card::check_flags(o)?;
    let dir = config::data_dir()?;
    let read = events::read_dir(&dir)?;
    // The peers and the private owners need no init. A config that does
    // not load folds more repos, never fewer.
    let sc = settings::load();
    if let Some(note) = &sc.note {
        eprintln!("kifune stats: {note}");
    }
    if o.export {
        print!("{}", export(&read.events, &sc)?);
        return Ok(0);
    }
    let log = read.events;
    let now = reaper::now_secs();
    let clock = Clock {
        now,
        tz_offset_min: events::utc_offset_minutes(now),
    };
    let filter = filter(o, calendar::local_day(now, clock.tz_offset_min))?;
    let host = peers::local_host();
    let paired_root = std::path::absolute(dir.join(paired::DIR))?;
    if !o.offline
        && let Err(error) = paired::refresh(&paired_root)
    {
        eprintln!("kifune stats: could not refresh the peer listener ({error})");
    }
    let source = paired::Source::new(paired_root, &sc.peers);
    let mut peer_names = sc.peers.clone();
    peer_names.extend(source.names());
    let reads = peers::gather(
        &peer_names,
        &source,
        &dir.join(peers::CACHE_DIR),
        std::time::SystemTime::now(),
        o.offline,
        &host,
    );
    // The card leaves the machine, so it always folds private repos.
    let fold = o.json || o.card.is_some() || o.publish || !o.show_private;
    let (all, ctx, statuses) = merge(&log, reads, &sc, &host, fold);
    let report = stats::Report {
        log_rotated: read.rotated,
        peers: statuses,
        // The plan counts what this machine deleted, so it reads the local
        // log only.
        plan: Some(plan_section(o, &log, clock)),
        ..stats::compute_with(&all, &filter, clock, &ctx)
    };
    if o.card.is_some() || o.publish {
        let data = stats::card::CardData::from_report(&report);
        if let Some(path) = &o.card {
            card::write_local(path, &data, o.ocean_card)?;
        }
        if o.publish {
            card::publish_card(&data, o.yes)?;
        }
        return Ok(0);
    }
    if o.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(0);
    }
    let cs = if o.ascii {
        Charset::Ascii
    } else {
        render::charset(&paths::process_env, cfg!(windows))
    };
    let text = render::render(&report, o.style, cs);
    print!("{}", colorize(text, o.color, cs));
    Ok(0)
}

/// Paints the report when `color::decide` says so. On Windows it first
/// turns on virtual terminal processing for the console.
fn colorize(text: String, choice: color::Choice, cs: Charset) -> String {
    use std::io::IsTerminal;
    let inputs = color::Inputs {
        choice,
        ascii: cs == Charset::Ascii,
        tty: std::io::stdout().is_terminal(),
        console: crate::console::stdout_is_console(),
        windows: cfg!(windows),
        env: &paths::process_env,
    };
    let mut enable_vt = || anstyle_query::windows::enable_ansi_colors().unwrap_or(false);
    match color::decide(&inputs, &mut enable_vt) {
        Some(depth) => stats::paint::paint(&text, depth),
        None => text,
    }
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
