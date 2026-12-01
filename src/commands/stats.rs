//! `kifune stats`: read `events.jsonl` and print the report.
//!
//! The local stats read only the data dir. They need no boat key, no t3
//! CLI and no network, so they work offline and before `init`. The `Plan`
//! section makes two short boat calls, `GET /limits` and `GET /me`, with
//! the stored key. `--offline`, or no config or key, skips them. A failed
//! call gives one `plan: unavailable` line and keeps the rest. Each peer in
//! `peers` adds its events through `kifune stats --export` over SSH. See
//! `peers`.

use std::collections::BTreeMap;

use crate::boat::{BoatApi, HttpBoat};
use crate::config;
use crate::error::{Error, Result, redact};
use crate::events::{self, Body, Event};
use crate::guard;
use crate::paths;
use crate::reaper;
use crate::stats::calendar;
use crate::stats::plan::{self, PlanSection};
use crate::stats::render::{self, Charset, Style};
use crate::stats::scope::{self, Context};
use crate::stats::{self, Clock, Filter};

pub mod peers;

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
    /// Keeps the events of one machine, by its short host name.
    pub machine: Option<String>,
    /// Shows each explicit-owner repo by name in the text report.
    pub show_private: bool,
    /// Prints this machine's events as JSON lines, for a peer to read.
    pub export: bool,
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
            let short = scope::short_host(m);
            if config::is_valid_peer(&short) {
                Ok(short)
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
    let dir = config::data_dir()?;
    let read = events::read_dir(&dir)?;
    if o.export {
        print!("{}", export(&read.events)?);
        return Ok(0);
    }
    let log = read.events;
    let now = reaper::now_secs();
    let clock = Clock {
        now,
        tz_offset_min: events::utc_offset_minutes(now),
    };
    let filter = filter(o, calendar::local_day(now, clock.tz_offset_min))?;
    // The peers and the explicit owners need no init, so the stats read
    // the config without the init gate.
    let cfg = config::resolve().ok().map(|r| r.config);
    let peer_list = cfg.as_ref().map_or(&[][..], |c| c.peers.as_slice());
    let reads = peers::gather(
        peer_list,
        &peers::Ssh::default(),
        &dir.join(peers::CACHE_DIR),
        std::time::SystemTime::now(),
        o.offline,
    );
    let (all, ctx) = merge(&log, &reads, cfg.as_ref(), o.json || !o.show_private);
    let report = stats::Report {
        log_rotated: read.rotated,
        peers: reads.into_iter().map(|r| r.status).collect(),
        // The plan counts what this machine deleted, so it reads the local
        // log only.
        plan: Some(plan_section(o, &log, clock)),
        ..stats::compute_with(&all, &filter, clock, &ctx)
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

/// Joins the local log and the peer events, and names each install. The
/// local log claims its install ids first. A peer line from an install id
/// that an earlier source claimed is dropped, so a peer that points back
/// at this machine counts nothing twice.
pub fn merge(
    local: &[Event],
    reads: &[peers::PeerRead],
    cfg: Option<&config::Config>,
    fold_private: bool,
) -> (Vec<Event>, Context) {
    let host = peers::local_host();
    let mut machines: BTreeMap<String, String> = BTreeMap::new();
    for e in local {
        machines
            .entry(e.install_id.clone())
            .or_insert_with(|| host.clone());
    }
    let mut all = local.to_vec();
    for r in reads {
        let fresh: Vec<Event> = r
            .events
            .iter()
            .filter(|e| !machines.contains_key(&e.install_id))
            .cloned()
            .collect();
        for e in &fresh {
            machines
                .entry(e.install_id.clone())
                .or_insert_with(|| r.status.name.clone());
        }
        all.extend(fresh);
    }
    let configured: Vec<String> = cfg.map_or(Vec::new(), |c| {
        c.explicit_owners.iter().map(|x| x.owner.clone()).collect()
    });
    let ctx = Context {
        private_owners: scope::private_owners(&all, &configured),
        machines,
        fold_private,
    };
    (all, ctx)
}

/// Returns this machine's events as JSON lines. Each `explicit` line keeps
/// its repo and account but loses the reason, so a peer never sees the
/// text of a request. The export reads no peer and no cache.
pub fn export(log: &[Event]) -> Result<String> {
    log.iter()
        .map(|e| {
            let line = match &e.body {
                Body::Explicit(x) => Event {
                    body: Body::Explicit(events::Explicit {
                        reason: String::new(),
                        ..x.clone()
                    }),
                    ..e.clone()
                },
                _ => e.clone(),
            };
            Ok(serde_json::to_string(&line)? + "\n")
        })
        .collect()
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
