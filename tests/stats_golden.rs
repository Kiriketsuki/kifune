//! Golden tests on the fixed 200-line fixture in `tests/fixtures/stats`.
//!
//! `README.md` there gives each expected value with its hand count. The
//! asserts below repeat those values. The text and JSON goldens catch any
//! layout change. Set `KIFUNE_UPDATE_GOLDEN=1` to rewrite them after a
//! deliberate change, then review the diff.

use std::path::{Path, PathBuf};

use kifune::events::{self, CostSource, DownReason};
use kifune::stats::render::{self, Charset, Style};
use kifune::stats::{self, Clock, Filter, Report, calendar};

/// 2026-11-16T23:00:00+08:00, the last fixture day, late evening.
const NOW: u64 = 1_794_841_200;
const TZ: i32 = 480;

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stats")
}

fn report(filter: &Filter) -> Report {
    let log = events::read(&dir().join("events.jsonl")).unwrap();
    assert_eq!(log.len(), 200, "the fixture holds 200 lines");
    let clock = Clock {
        now: NOW,
        tz_offset_min: TZ,
    };
    stats::compute(&log, filter, clock)
}

/// Compares `got` with the golden file. Line ends are normalised, so a
/// checkout with CRLF still passes.
fn golden(name: &str, got: &str) {
    let path = dir().join(name);
    if std::env::var_os("KIFUNE_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, got).unwrap();
    }
    let want = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(got, want, "golden {name} differs");
}

#[test]
fn totals_match_the_hand_count() {
    let t = report(&Filter::default()).totals;
    assert_eq!((t.runs, t.refused, t.linked, t.failed), (68, 2, 64, 4));
    assert_eq!(t.failures_by_step["clone"], 2);
    assert_eq!(t.failures_by_step["serve"], 2);
    assert_eq!(t.sandboxes_deleted, 70);
    assert_eq!(t.sandbox_seconds, 48_060);
    assert_eq!(t.cost_micros, 466_996);
    assert_eq!(t.sandboxes_with_cost, 69);
    assert_eq!(t.cost_sources[&CostSource::Usage], 60);
    assert_eq!(t.cost_sources[&CostSource::List], 9);
    assert_eq!(t.cost_sources[&CostSource::None], 1);
}

#[test]
fn distributions_and_records_match_the_hand_count() {
    let r = report(&Filter::default());
    let link = r.link_ms.unwrap();
    assert_eq!(
        (link.count, link.p50, link.p95, link.max),
        (64, 37_700, 47_600, 47_700)
    );
    let job = r.job_secs.unwrap();
    assert_eq!((job.count, job.p50, job.p95, job.max), (58, 360, 720, 720));
    let counts: Vec<u64> = r.link_histogram.iter().map(|b| b.count).collect();
    assert_eq!(counts, [0, 0, 32, 32, 0, 0, 0, 0]);
    let rec = r.records;
    assert_eq!(rec.fastest_link_ms.unwrap().value, 30_000);
    let job = rec.longest_job_secs.unwrap();
    assert_eq!((job.value, job.date.as_str()), (720, "2026-11-09"));
    assert_eq!(rec.cheapest_run_micros.unwrap().value, 300);
    let top = rec.priciest_run_micros.unwrap();
    assert_eq!(
        (top.value, top.repo.as_str()),
        (8_469, "octo-user/sample-repo")
    );
    assert_eq!(top.date, "2026-11-05");
}

#[test]
fn habits_match_the_hand_count() {
    let h = report(&Filter::default()).habits;
    assert_eq!(h.active_days, 14);
    assert_eq!((h.streaks.current, h.streaks.longest), (5, 9));
    let busiest = h.busiest_day.unwrap();
    assert_eq!((busiest.date.as_str(), busiest.runs), ("2026-11-05", 6));
    let cells: u64 = h.punch_card.iter().flatten().sum();
    assert_eq!(cells, 68);
    assert_eq!(h.punch_card[2][9], 1, "Wednesday 09:00");
    assert_eq!(h.punch_card[0][9], 3, "Monday 09:00");
    assert_eq!(h.top_repos[0].repo, "octo-user/sample-repo");
}

#[test]
fn teardown_and_unit_match_the_hand_count() {
    let r = report(&Filter::default());
    let by = &r.teardown.by_reason;
    assert_eq!(by[&DownReason::User], 32);
    assert_eq!(by[&DownReason::Idle], 19);
    assert_eq!(by[&DownReason::NeverUsed], 6);
    assert_eq!(by[&DownReason::Ttl], 7);
    assert_eq!(by[&DownReason::Untracked], 2);
    assert_eq!(by[&DownReason::Rollback], 4);
    assert_eq!(r.teardown.median_idle_before_reap_secs, Some(637));
    assert_eq!(r.laptop_relief_secs_estimate, 21_960);
    assert_eq!(r.unit.cost_per_sandbox_micros, Some(6_768));
    assert_eq!(r.unit.cost_per_job_minute_micros, Some(1_132));
    assert_eq!(r.cost_by_repo["octo-user/sample-repo"], 175_765);
    assert_eq!(r.cost_by_repo["octo-user/other-repo"], 166_982);
    assert_eq!(r.cost_by_repo["octo-org/tool-repo"], 124_249);
}

#[test]
fn filters_narrow_the_report() {
    let since = Filter {
        since: calendar::parse_date("2026-11-12"),
        repo: Some("octo-org/tool-repo".into()),
        ..Filter::default()
    };
    let r = report(&since);
    assert!(r.totals.runs > 0 && r.totals.runs < 68);
    assert!(r.cost_by_repo.keys().all(|k| k == "octo-org/tool-repo"));
    let none = Filter {
        since: calendar::parse_date("2027-01-01"),
        ..Filter::default()
    };
    let empty = report(&none);
    assert!(empty.is_empty());
    assert_eq!(
        render::render(&empty, Style::Sectioned, Charset::Unicode),
        format!("{}\n", render::EMPTY)
    );
}

#[test]
fn goldens() {
    let r = report(&Filter::default());
    golden(
        "expected.json",
        &(serde_json::to_string_pretty(&r).unwrap() + "\n"),
    );
    golden(
        "expected-sectioned.txt",
        &render::render(&r, Style::Sectioned, Charset::Unicode),
    );
    golden(
        "expected-sectioned-ascii.txt",
        &render::render(&r, Style::Sectioned, Charset::Ascii),
    );
    golden(
        "expected-dense.txt",
        &render::render(&r, Style::Dense, Charset::Unicode),
    );
}

#[test]
fn every_line_fits_80_columns() {
    let r = report(&Filter::default());
    for style in [Style::Dense, Style::Sectioned] {
        for cs in [Charset::Unicode, Charset::Ascii] {
            let text = render::render(&r, style, cs);
            for line in text.lines() {
                assert!(line.chars().count() <= render::WIDTH, "{line}");
                if cs == Charset::Ascii {
                    assert!(line.is_ascii(), "{line}");
                }
            }
        }
    }
}

#[test]
fn a_rolled_log_names_its_oldest_day_instead_of_all_time() {
    let r = report(&Filter::default());
    assert_eq!(r.log_since.as_deref(), Some("2026-11-02"));
    let plain = render::render(&r, Style::Sectioned, Charset::Ascii);
    assert!(plain.starts_with("kifune stats: all time"), "{plain}");
    let rolled = Report {
        log_rotated: true,
        ..r
    };
    let text = render::render(&rolled, Style::Sectioned, Charset::Ascii);
    let head = text.lines().next().unwrap();
    assert_eq!(
        head,
        "kifune stats: since 2026-11-02, the oldest event kept (UTC+08:00)"
    );
}

/// `explicit` lines count in `totals.explicit_runs`, follow the repo filter,
/// and never put a reason into the text report.
#[test]
fn explicit_lines_count_in_json_only() {
    let mut log = events::read(&dir().join("events.jsonl")).unwrap();
    let reason = "please run the example-org tests on boat";
    let base = log[0].clone();
    let line = |repo: &str| events::Event {
        body: events::Body::Explicit(events::Explicit {
            repo: repo.into(),
            github_user: "example-user".into(),
            reason: reason.into(),
            grant: None,
        }),
        ..base.clone()
    };
    log.push(line("example-org/sample-repo"));
    log.push(line("example-org/other-repo"));
    let clock = Clock {
        now: NOW,
        tz_offset_min: TZ,
    };
    let all = stats::compute(&log, &Filter::default(), clock);
    assert_eq!(all.totals.explicit_runs, 2);
    assert_eq!(all.totals.runs, 68, "an explicit line is not a run");
    let one = Filter {
        repo: Some("example-org/sample-repo".into()),
        ..Filter::default()
    };
    assert_eq!(stats::compute(&log, &one, clock).totals.explicit_runs, 1);
    for style in [Style::Sectioned, Style::Dense] {
        let text = render::render(&all, style, Charset::Unicode);
        assert!(!text.contains(reason), "{text}");
    }
}
