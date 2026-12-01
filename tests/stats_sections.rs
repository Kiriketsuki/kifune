//! The worth-it, money and health sections on a small two-machine log.
//!
//! Each assert repeats a hand count from the table in the comment on
//! `log`. Two installs write the log: `laptop` and `kiwork`. The owner
//! `example-org` is an explicit owner, so its repo is private work.

use std::collections::BTreeMap;

use kifune::events::{self, Event};
use kifune::stats::render::{self, Charset, Style, WIDTH};
use kifune::stats::scope::{Context, PRIVATE_WORK};
use kifune::stats::{self, Clock, Filter, Report};
use serde_json::{Value, json};

/// 2026-11-16T23:00:00+08:00, a Monday.
const NOW: u64 = 1_794_841_200;
const TZ: i32 = 480;
/// 2026-11-02T00:00:00+08:00, a Monday, two weeks before `NOW`.
const DAY0: u64 = 1_793_548_800;
const LAPTOP: &str = "aaaaaaaaaaaaaaaa";
const KIWORK: &str = "bbbbbbbbbbbbbbbb";
const SECRET: &str = "example-org/secret";
const APP: &str = "octo-user/app";

fn at(day: u64, hour: u64) -> u64 {
    DAY0 + day * 86_400 + hour * 3_600
}

fn line(install: &str, at: u64, body: Value) -> Value {
    let mut v = json!({"v": 1, "install_id": install, "at": at, "tz_offset_min": TZ});
    v.as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    v
}

fn steps(list: &[(&str, u64)]) -> Value {
    Value::Array(
        list.iter()
            .map(|(s, ms)| json!({"step": s, "ms": ms}))
            .collect(),
    )
}

/// | run | machine | repo    | week  | steps (ms)                 | job        | load | slots  | cost  | life | idle | outcome |
/// |-----|---------|---------|-------|----------------------------|------------|------|--------|-------|------|------|---------|
/// | s1  | laptop  | app     | 11-02 | create 10k clone 5k link 20k | test 600 s | 2.50 | 3 of 5 | 6000  | 1200 | 300  | pass    |
/// | s2  | laptop  | secret  | 11-09 | create 12k clone 6k link 22k | build 1200 s | 4.00 | 5 of 5 | 12000 | 2400 | 600 | -      |
/// | s3  | kiwork  | app     | 11-16 | create 8k, clone 4k failed | test, none | 1.00 | -      | 300   | 30   | 30   | -       |
/// | s4  | kiwork  | app     | 11-16 | create 9k clone 3k link 18k | none, 300 s | -   | -      | 3000  | 900  | 0    | fail    |
fn log() -> Vec<Event> {
    let up = |install: &str,
              start: u64,
              id: &str,
              repo: &str,
              st: &[(&str, u64)],
              failed: Option<&str>,
              extra: Value| {
        let total: u64 = st.iter().map(|p| p.1).sum();
        let mut body = json!({"kind": "up", "sandbox_id": id, "repo": repo, "git_ref": null,
            "sandbox_type": "default", "steps": steps(st), "total_ms": total, "failed_step": failed});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        line(install, start + total / 1000, body)
    };
    let delegate = |install: &str, start: u64, id: &str, repo: &str, job: u64| {
        line(
            install,
            start + job + 120,
            json!({"kind": "delegate", "sandbox_id": id, "repo": repo,
            "first_activity": start + 60, "last_activity": start + 60 + job}),
        )
    };
    let down = |install: &str,
                when: u64,
                id: &str,
                reason: &str,
                cost: u64,
                life: u64,
                idle: u64,
                outcome: Option<&str>| {
        let mut body = json!({"kind": "down", "sandbox_id": id, "repo": null, "reason": reason,
            "cost_micros": cost, "cost_source": "usage", "lifetime_secs": life, "idle_secs": idle});
        if let Some(o) = outcome {
            body["outcome"] = json!(o);
        }
        line(install, when, body)
    };
    let lines = vec![
        up(
            LAPTOP,
            at(0, 10),
            "bx_s1",
            APP,
            &[("create", 10_000), ("clone", 5_000), ("link", 20_000)],
            None,
            json!({"job_kind": "test", "job_label": "cargo test", "load_1m_x100": 250,
                "governor_busy": 3, "governor_slots": 5}),
        ),
        delegate(LAPTOP, at(0, 10), "bx_s1", APP, 600),
        down(
            LAPTOP,
            at(0, 11),
            "bx_s1",
            "user",
            6_000,
            1_200,
            300,
            Some("pass"),
        ),
        line(
            LAPTOP,
            at(7, 10) - 1,
            json!({"kind": "explicit", "repo": SECRET,
            "github_user": "example-user", "reason": "run the private tests"}),
        ),
        up(
            LAPTOP,
            at(7, 10),
            "bx_s2",
            SECRET,
            &[("create", 12_000), ("clone", 6_000), ("link", 22_000)],
            None,
            json!({"job_kind": "build", "job_label": "cargo build", "load_1m_x100": 400,
                "governor_busy": 5, "governor_slots": 5}),
        ),
        delegate(LAPTOP, at(7, 10), "bx_s2", SECRET, 1_200),
        down(LAPTOP, at(7, 11), "bx_s2", "idle", 12_000, 2_400, 600, None),
        up(
            KIWORK,
            at(14, 10),
            "bx_s3",
            APP,
            &[("create", 8_000), ("clone", 4_000)],
            Some("clone"),
            json!({"job_kind": "test", "load_1m_x100": 100}),
        ),
        down(
            KIWORK,
            at(14, 10) + 20,
            "bx_s3",
            "rollback",
            300,
            30,
            30,
            None,
        ),
        up(
            KIWORK,
            at(14, 12),
            "bx_s4",
            APP,
            &[("create", 9_000), ("clone", 3_000), ("link", 18_000)],
            None,
            json!({}),
        ),
        delegate(KIWORK, at(14, 12), "bx_s4", APP, 300),
        down(
            KIWORK,
            at(14, 13),
            "bx_s4",
            "user",
            3_000,
            900,
            0,
            Some("fail"),
        ),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    let events = events::parse(&text);
    assert_eq!(events.len(), 12, "every line parses");
    events
}

fn ctx(fold: bool) -> Context {
    Context {
        machines: BTreeMap::from([
            (LAPTOP.to_string(), "laptop".to_string()),
            (KIWORK.to_string(), "kiwork".to_string()),
        ]),
        private_owners: ["example-org".to_string()].into(),
        fold_private: fold,
    }
}

fn report(filter: &Filter, fold: bool) -> Report {
    let clock = Clock {
        now: NOW,
        tz_offset_min: TZ,
    };
    stats::compute_with(&log(), filter, clock, &ctx(fold))
}

fn names<T>(rows: &[T], f: impl Fn(&T) -> (String, u64, u64)) -> Vec<(String, u64, u64)> {
    rows.iter().map(f).collect()
}

#[test]
fn worth_it_matches_the_hand_count() {
    let w = report(&Filter::default(), true).worth_it;
    assert_eq!(w.job_secs, 2_100, "600 + 1200 + 300");
    // (6000 + 12000 + 3000) micro-USD over 2100 s of jobs, per hour.
    assert_eq!(w.cost_per_laptop_hour_micros, Some(36_000));
    let laptop = &w.machines[0];
    assert_eq!(laptop.machine, "laptop", "the most job time comes first");
    assert_eq!(
        (laptop.jobs, laptop.job_secs, laptop.linked_runs),
        (2, 1_800, 2)
    );
    assert_eq!(
        laptop.load_1m_p50_x100,
        Some(250),
        "nearest rank of [250, 400]"
    );
    let levels: Vec<(u32, u32, u64)> = laptop
        .governor
        .iter()
        .map(|s| (s.busy, s.slots, s.runs))
        .collect();
    assert_eq!(levels, [(5, 5, 1), (3, 5, 1)]);
    assert_eq!(laptop.left_full_governor, 1);
    let kiwork = &w.machines[1];
    assert_eq!(
        (kiwork.jobs, kiwork.job_secs, kiwork.linked_runs),
        (1, 300, 1)
    );
    assert_eq!(
        kiwork.load_1m_p50_x100, None,
        "the failed run does not count"
    );
    assert!(kiwork.governor.is_empty());
}

#[test]
fn money_matches_the_hand_count() {
    let m = report(&Filter::default(), true).money;
    let row = |r: &kifune::stats::money::CostRow| (r.name.clone(), r.cost_micros, r.sandboxes);
    assert_eq!(
        names(&m.by_repo, row),
        [
            (PRIVATE_WORK.to_string(), 12_000, 1),
            (APP.to_string(), 9_300, 3)
        ]
    );
    assert_eq!(
        names(&m.by_machine, row),
        [
            ("laptop".to_string(), 18_000, 2),
            ("kiwork".to_string(), 3_300, 2)
        ]
    );
    assert_eq!(
        names(&m.by_job_kind, row),
        [
            ("build".to_string(), 12_000, 1),
            ("test".to_string(), 6_300, 2),
            ("unset".to_string(), 3_000, 1)
        ]
    );
    let weeks: Vec<(String, u64, u64)> = m
        .weekly
        .iter()
        .map(|w| (w.week.clone(), w.cost_micros, w.sandboxes))
        .collect();
    assert_eq!(
        weeks,
        [
            ("2026-11-02".to_string(), 6_000, 1),
            ("2026-11-09".to_string(), 12_000, 1),
            ("2026-11-16".to_string(), 3_300, 2)
        ]
    );
    // 6000 * 300 / 1200 + 12000 * 600 / 2400 + 300 * 30 / 30 + 0.
    assert_eq!(m.idle_cost_micros, 4_800);
    assert_eq!(m.idle_secs, 930);
}

#[test]
fn health_matches_the_hand_count() {
    let h = report(&Filter::default(), true).health;
    let steps: Vec<(String, u64, u64, Option<u64>)> = h
        .steps
        .iter()
        .map(|s| (s.step.clone(), s.runs, s.failed, s.p50_ms))
        .collect();
    assert_eq!(
        steps,
        [
            ("create".to_string(), 4, 0, Some(9_000)),
            ("clone".to_string(), 4, 1, Some(5_000)),
            ("link".to_string(), 3, 0, Some(20_000))
        ]
    );
    let weeks: Vec<(String, u64, Option<u64>)> = h
        .link_weekly
        .iter()
        .map(|w| (w.week.clone(), w.linked, w.p50_ms))
        .collect();
    assert_eq!(
        weeks,
        [
            ("2026-11-02".to_string(), 1, Some(35_000)),
            ("2026-11-09".to_string(), 1, Some(40_000)),
            ("2026-11-16".to_string(), 1, Some(30_000))
        ]
    );
    let o = h.outcomes;
    assert_eq!((o.pass, o.fail, o.cancel, o.unset), (1, 1, 0, 2));
}

#[test]
fn machine_and_since_filters_narrow_every_section() {
    let kiwork = Filter {
        machine: Some("kiwork".into()),
        ..Filter::default()
    };
    let r = report(&kiwork, true);
    assert_eq!((r.totals.runs, r.totals.failed), (2, 1));
    assert_eq!(r.money.by_machine.len(), 1);
    assert_eq!(r.money.by_machine[0].name, "kiwork");
    assert_eq!(r.worth_it.machines.len(), 1);
    let week = Filter {
        since: kifune::stats::calendar::parse_date("2026-11-16"),
        ..Filter::default()
    };
    let r = report(&week, true);
    assert_eq!(r.totals.sandboxes_deleted, 2);
    assert_eq!(r.money.weekly.len(), 1);
}

#[test]
fn private_repos_never_reach_json_or_folded_text() {
    let folded = report(&Filter::default(), true);
    let json = serde_json::to_string(&folded).unwrap();
    assert!(!json.contains("example-org"), "{json}");
    assert!(json.contains("\"private_folded\":true"));
    for style in [Style::Sectioned, Style::Dense] {
        let text = render::render(&folded, style, Charset::Unicode);
        assert!(!text.contains("example-org"), "{text}");
        assert!(text.contains(PRIVATE_WORK), "{text}");
        assert!(text.lines().all(|l| l.chars().count() <= WIDTH), "{text}");
    }
    let shown = report(&Filter::default(), false);
    let text = render::render(&shown, Style::Sectioned, Charset::Ascii);
    assert!(text.contains(SECRET), "{text}");
    assert!(text.is_ascii(), "{text}");
}

#[test]
fn repo_filter_finds_a_private_repo_and_shows_it_folded() {
    let one = Filter {
        repo: Some(SECRET.into()),
        ..Filter::default()
    };
    let r = report(&one, true);
    assert_eq!(r.totals.runs, 1);
    assert_eq!(r.totals.explicit_runs, 1);
    assert_eq!(r.repo.as_deref(), Some(PRIVATE_WORK));
}

#[test]
fn sections_render_with_no_new_fields() {
    let clock = Clock {
        now: NOW,
        tz_offset_min: TZ,
    };
    let r = stats::compute(&[], &Filter::default(), clock);
    assert!(r.worth_it.machines.is_empty());
    assert!(r.money.weekly.is_empty());
    assert!(r.health.steps.is_empty());
}

#[test]
fn an_empty_report_still_shows_a_stale_peer() {
    use kifune::stats::peers::{Note, NoteCode, PeerState, PeerStatus};
    let clock = Clock {
        now: NOW,
        tz_offset_min: TZ,
    };
    let r = Report {
        peers: vec![PeerStatus {
            name: "kiwork".into(),
            state: PeerState::Stale,
            age_secs: Some(3_900),
            events: 0,
            notes: vec![Note::new(NoteCode::Timeout, "kiwork did not answer in 10 s")],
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
