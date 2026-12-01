//! Privacy and calendar edges across machines: private repos through the
//! peer import and the merge, a config that did not load, mixed UTC
//! offsets, and a weekly trend across a year end.

use kifune::commands::stats::import;
use kifune::commands::stats::merge;
use kifune::commands::stats::peers::PeerRead;
use kifune::commands::stats::settings::StatsConfig;
use kifune::events::{self, Event};
use kifune::stats::calendar::parse_date;
use kifune::stats::peers::{PeerState, PeerStatus};
use kifune::stats::scope::PRIVATE_WORK;
use kifune::stats::{self, Clock, Filter, Report};

const LOCAL: &str = "aaaaaaaaaaaaaaaa";
const PEER: &str = "bbbbbbbbbbbbbbbb";

fn down(install: &str, id: &str, repo: &str, at: u64, tz: i32, cost: u64) -> String {
    format!(
        r#"{{"v":1,"install_id":"{install}","at":{at},"tz_offset_min":{tz},"kind":"down","sandbox_id":"{id}","repo":"{repo}","reason":"user","cost_micros":{cost},"cost_source":"usage","lifetime_secs":60,"idle_secs":5}}"#
    )
}

/// Noon at UTC+8 on `date`.
fn noon(date: &str) -> u64 {
    u64::try_from(parse_date(date).unwrap() * 86_400 + 4 * 3_600).unwrap()
}

fn peer_read(text: &str, now: u64) -> PeerRead {
    PeerRead {
        status: PeerStatus {
            name: "kiwork".into(),
            state: PeerState::Live,
            age_secs: None,
            events: 0,
            notes: Vec::new(),
        },
        export: import::read(text, now),
    }
}

fn report(local: &[Event], peer: &str, cfg: &StatsConfig, now: u64, tz: i32) -> Report {
    let (all, ctx, peers) = merge(local, vec![peer_read(peer, now)], cfg, "laptop", true);
    let clock = Clock {
        now,
        tz_offset_min: tz,
    };
    Report {
        peers,
        ..stats::compute_with(&all, &Filter::default(), clock, &ctx)
    }
}

#[test]
fn private_repos_stay_private_through_the_merge() {
    let at = noon("2026-11-16");
    let local = events::parse(&down(LOCAL, "bx_1", "example-org/app", at, 480, 100));
    let peer = format!(
        "{}{}\n{}\n",
        import::owners_line(&["peer-org".into()]).unwrap(),
        down(PEER, "bx_2", "peer-org/tool", at, 480, 200),
        down(PEER, "bx_3", "octo-user/open", at, 480, 300),
    );
    let cfg = StatsConfig {
        explicit_owners: vec!["example-org".into()],
        ..StatsConfig::default()
    };
    let r = report(&local, &peer, &cfg, at + 60, 480);
    let json = serde_json::to_string(&r).unwrap();
    assert!(
        !json.contains("example-org") && !json.contains("peer-org"),
        "{json}"
    );
    let repos: Vec<(&str, u64)> = r
        .money
        .by_repo
        .iter()
        .map(|x| (x.name.as_str(), x.cost_micros))
        .collect();
    assert_eq!(repos, [("octo-user/open", 300), (PRIVATE_WORK, 300)]);
}

#[test]
fn a_config_that_did_not_load_folds_every_unknown_owner() {
    let at = noon("2026-11-16");
    let local = events::parse(&down(LOCAL, "bx_1", "work-org/app", at, 480, 100));
    let peer = down(PEER, "bx_2", "octo-user/open", at, 480, 200);
    let cfg = StatsConfig {
        public_owners: Some(["octo-user".to_string()].into()),
        ..StatsConfig::default()
    };
    let r = report(&local, &peer, &cfg, at + 60, 480);
    let json = serde_json::to_string(&r).unwrap();
    assert!(!json.contains("work-org"), "{json}");
    assert!(json.contains("octo-user/open"), "{json}");
}

#[test]
fn each_machine_buckets_by_its_own_utc_offset() {
    // 2026-11-16T02:00Z: Monday 10:00 at UTC+8, Sunday 21:00 at UTC-5.
    let at = 1_794_794_400;
    let local = events::parse(&down(LOCAL, "bx_1", "octo-user/app", at, 480, 100));
    let peer = down(PEER, "bx_2", "octo-user/app", at, -300, 200);
    let r = report(&local, &peer, &StatsConfig::default(), 1_794_841_200, 480);
    let weeks: Vec<(&str, u64)> = r
        .money
        .weekly
        .iter()
        .map(|w| (w.week.as_str(), w.cost_micros))
        .collect();
    assert_eq!(weeks, [("2026-11-09", 200), ("2026-11-16", 100)]);
}

#[test]
fn the_weekly_trend_crosses_a_year_end() {
    let lines = [
        down(LOCAL, "bx_1", "octo-user/app", noon("2026-12-31"), 480, 100),
        down(LOCAL, "bx_2", "octo-user/app", noon("2027-01-01"), 480, 200),
        down(LOCAL, "bx_3", "octo-user/app", noon("2027-01-04"), 480, 400),
    ];
    let local = events::parse(&lines.join("\n"));
    let r = report(&local, "", &StatsConfig::default(), noon("2027-01-05"), 480);
    let weeks: Vec<(&str, u64, u64)> = r
        .money
        .weekly
        .iter()
        .map(|w| (w.week.as_str(), w.cost_micros, w.sandboxes))
        .collect();
    assert_eq!(weeks, [("2026-12-28", 300, 2), ("2027-01-04", 400, 1)]);
}

#[test]
fn a_peer_line_from_the_far_future_is_dropped() {
    let now = noon("2026-11-16");
    let peer = format!(
        "{}\n{}\n",
        down(PEER, "bx_2", "octo-user/app", now + 3_600, 480, 200),
        down(
            PEER,
            "bx_3",
            "octo-user/app",
            now + 3 * 86_400,
            480,
            u64::MAX
        ),
    );
    let r = report(&[], &peer, &StatsConfig::default(), now, 480);
    assert_eq!(r.totals.sandboxes_deleted, 1);
    assert_eq!(r.peers[0].events, 1);
}

#[test]
fn an_empty_report_still_shows_a_stale_peer() {
    use kifune::stats::peers::{Note, NoteCode};
    use kifune::stats::render::{self, Charset, Style};
    let clock = Clock {
        now: 1_794_841_200,
        tz_offset_min: 480,
    };
    let r = Report {
        peers: vec![PeerStatus {
            name: "kiwork".into(),
            state: PeerState::Stale,
            age_secs: Some(3_900),
            events: 0,
            notes: vec![Note::new(
                NoteCode::Timeout,
                "kiwork did not answer in 10 s",
            )],
        }],
        ..stats::compute(&[], &Filter::default(), clock)
    };
    let text = render::render(&r, Style::Sectioned, Charset::Unicode);
    assert!(text.starts_with(render::EMPTY), "{text}");
    assert!(
        text.contains("peer kiwork: stale, cached 1h05m ago, 0 events"),
        "{text}"
    );
}
