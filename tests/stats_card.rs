//! Tests of the stats card: the SVG snapshot on the stats fixture, and the
//! allow-list on a report that holds a private repo, an email, a host name,
//! a path and a key. Set `KIFUNE_UPDATE_GOLDEN=1` to rewrite the snapshot
//! after a deliberate change, then review the diff.

mod card_support;

use std::path::{Path, PathBuf};

use card_support::*;
use kifune::commands::stats::card::{publish_with, svg_path};
use kifune::config::Config;
use kifune::events;
use kifune::stats::card::CardData;
use kifune::stats::card_svg;
use kifune::stats::{self, Clock, Filter};

/// 2026-11-16T23:00:00+08:00, the last day of the stats fixture.
const FIXTURE_NOW: u64 = 1_794_841_200;

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stats")
}

fn fixture_card() -> CardData {
    let log = events::read(&dir().join("events.jsonl")).unwrap();
    let clock = Clock {
        now: FIXTURE_NOW,
        tz_offset_min: 480,
    };
    let report = stats::compute(&log, &Filter::default(), clock);
    let mut v = serde_json::to_value(&report).unwrap();
    v["plan"] = serde_json::json!({"status": "live", "remaining_secs": 65_520});
    CardData::from_value(&v)
}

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
fn the_card_svg_matches_the_snapshot() {
    golden("card.svg", &card_svg::svg(&fixture_card()));
}

#[test]
fn the_ocean_card_matches_the_fixture() {
    golden("card-ocean.svg", &card_svg::ocean_svg(&fixture_card()));
}

#[test]
fn the_summary_matches_the_hand_count() {
    // 68 runs, 466,996 micro-USD, link p50 37.7 s, a 5 day streak. The
    // laptop relief is 58 jobs of job time, 6.1 h.
    let got = fixture_card().summary();
    let want = "  runs            68\n  hours saved     6.1h\n  cost            $0.47\n  link p50        37.7s\n  streak          5d\n  plan hours left 18.2h\n  as of           2026-11-16\n";
    assert_eq!(got, want);
}

#[test]
fn the_html_page_wraps_the_same_svg() {
    let c = fixture_card();
    let html = card_svg::html(&c);
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains(&card_svg::svg(&c)));
    assert!(html.contains("prefers-color-scheme: dark"));
}

#[test]
fn an_empty_log_with_no_plan_shows_dashes() {
    let clock = Clock {
        now: FIXTURE_NOW,
        tz_offset_min: 480,
    };
    let report = stats::compute(&[], &Filter::default(), clock);
    let c = CardData::from_report(&report);
    let values: Vec<String> = c.tiles().iter().map(|t| t.value.clone()).collect();
    assert_eq!(values, ["0", "0.0h", "$0.0000", "-", "0d", "-"]);
    assert!(card_svg::svg(&c).ends_with("</svg>\n"));
}

#[test]
fn large_values_fit_their_tiles() {
    let c = CardData {
        generated_at: FIXTURE_NOW,
        tz_offset_min: 480,
        runs: u64::MAX,
        saved_secs: u64::MAX,
        cost_micros: u64::MAX,
        link_p50_ms: Some(u64::MAX),
        streak_days: 123_456,
        plan_left_secs: Some(u64::MAX),
    };
    for t in c.tiles() {
        assert!(t.value.chars().count() <= 8, "{} {}", t.label, t.value);
    }
}

#[test]
fn the_card_never_holds_private_data() {
    let report = private_report();
    let json = serde_json::to_string(&report).unwrap();
    // The report itself still holds some of them, so the test proves that
    // the allow-list, not an empty report, keeps them off the card.
    assert!(
        json.contains("boat-login-x") && json.contains("kiwork"),
        "{json}"
    );
    let c = CardData::from_report(&report);
    assert_eq!(c.runs, 2);
    let gh = FakeGh::new("octo-user");
    let tmp = temp_dir("card-private");
    let cfg = Config {
        github_user: "octo-user".into(),
        ..Config::default()
    };
    publish_with(&gh, &c, &cfg, true, &tmp).unwrap_err();
    let body = gh.bodies.borrow().first().cloned().unwrap_or_default();
    assert!(!body.is_empty(), "the fake saw the gist body");
    let outputs = [card_svg::svg(&c), card_svg::html(&c), c.summary(), body];
    for out in outputs {
        for secret in SECRETS {
            assert!(!out.contains(secret), "{secret} leaked:\n{out}");
        }
        assert!(!out.contains("octo-user"), "the card names no account");
    }
}

#[test]
fn card_path_must_be_svg() {
    let (svg, html) = svg_path("out/card.SVG").unwrap();
    assert_eq!(html, svg.with_extension("html"));
    assert!(svg_path("out/card.png").is_err());
    assert!(svg_path("out/card").is_err());
}

#[test]
fn a_far_future_generated_at_clamps_to_year_9999() {
    let v = serde_json::json!({"generated_at": u64::MAX, "tz_offset_min": 840});
    let c = CardData::from_value(&v);
    assert_eq!(c.generated_at, kifune::stats::card::MAX_GENERATED_AT);
    assert_eq!(c.date(), "9999-12-31");
    let raw = CardData {
        generated_at: u64::MAX,
        tz_offset_min: i32::MAX,
        ..CardData::default()
    };
    assert_eq!(raw.date(), "9999-12-31");
}

/// An email-shaped boat login must not reach the card, its page, its
/// summary or the gist body.
#[test]
fn an_email_login_never_reaches_the_card_or_the_gist() {
    let email = "octo.user@example.com";
    let mut report = private_report();
    if let Some(kifune::stats::plan::PlanSection::Live(p)) = report.plan.as_mut() {
        p.login = Some(email.into());
    } else {
        panic!("the private report holds a live plan");
    }
    let c = CardData::from_report(&report);
    let gh = FakeGh::new("octo-user");
    let tmp = temp_dir("card-email");
    let cfg = Config {
        github_user: "octo-user".into(),
        ..Config::default()
    };
    publish_with(&gh, &c, &cfg, true, &tmp).unwrap_err();
    let body = gh.bodies.borrow().first().cloned().unwrap_or_default();
    assert!(!body.is_empty(), "the fake saw the gist body");
    for out in [card_svg::svg(&c), card_svg::html(&c), c.summary(), body] {
        assert!(!out.contains("octo.user"), "the login leaked:\n{out}");
        assert!(!out.contains("example.com"), "the domain leaked:\n{out}");
    }
}
