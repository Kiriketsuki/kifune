//! Property tests for the pure stats functions, 10,000 cases each.
//!
//! The strategy builds logs from a small set of repos and sandbox ids, so
//! joins, retried downs and missing lines all occur often.

use kifune::events::{
    Body, CostSource, Delegate, Down, DownReason, Event, JobKind, Outcome, StepTime, Up,
};
use kifune::stats::{self, Clock, Filter, Report};
use proptest::prelude::*;

const REPOS: [&str; 3] = [
    "octo-user/sample-repo",
    "octo-user/other-repo",
    "octo-org/tool-repo",
];
const REASONS: [DownReason; 7] = [
    DownReason::User,
    DownReason::Idle,
    DownReason::NeverUsed,
    DownReason::Ttl,
    DownReason::Gone,
    DownReason::Untracked,
    DownReason::Rollback,
];
const FAILS: [Option<&str>; 4] = [None, None, Some("clone"), Some("guard")];
const OUTCOMES: [Option<Outcome>; 4] = [
    None,
    Some(Outcome::Pass),
    Some(Outcome::Fail),
    Some(Outcome::Cancel),
];

/// Two years of seconds after 2025-01-01, so streaks and weekdays vary.
const T0: u64 = 1_735_689_600;
const SPAN: u64 = 2 * 365 * 86_400;

fn sid(n: u8) -> String {
    format!("bx_prop{n:04}")
}

fn event(at: u64, tz: i32, body: Body) -> Event {
    Event {
        v: 1,
        install_id: "0123456789abcdef".into(),
        at,
        tz_offset_min: tz,
        body,
    }
}

fn up() -> impl Strategy<Value = Event> {
    (
        0..SPAN,
        -720i32..=840,
        0u8..40,
        0usize..3,
        0usize..4,
        1u64..300_000,
        any::<bool>(),
    )
        .prop_map(|(t, tz, n, repo, fail, ms, has_id)| {
            let failed = FAILS[fail].map(str::to_string);
            let body = Body::Up(Up {
                sandbox_id: (has_id || failed.is_none()).then(|| sid(n)),
                repo: REPOS[repo].into(),
                git_ref: None,
                sandbox_type: "default".into(),
                steps: vec![StepTime {
                    step: "create".into(),
                    ms,
                }],
                total_ms: ms,
                failed_step: failed,
                job_kind: None,
                job_label: None,
                load_1m_x100: None,
                free_ram_mib: None,
                governor_busy: None,
                governor_slots: None,
                error_code: None,
                error_message: None,
            });
            // Half the up lines carry the v0.3 job and machine fields, so
            // the stats run on logs that mix old and new lines.
            let body = if n % 2 == 0 {
                with_new_fields(body, n)
            } else {
                body
            };
            event(T0 + t, tz, body)
        })
}

/// Sets the job and machine fields of an up line.
fn with_new_fields(body: Body, n: u8) -> Body {
    let Body::Up(u) = body else {
        return body;
    };
    Body::Up(Up {
        job_kind: Some(JobKind::Test),
        job_label: Some("cargo test".into()),
        load_1m_x100: Some(u32::from(n) * 25),
        free_ram_mib: Some(1024 + u64::from(n)),
        governor_busy: Some(u32::from(n % 6)),
        governor_slots: Some(5),
        ..u
    })
}

fn down() -> impl Strategy<Value = Event> {
    (
        0..SPAN,
        -720i32..=840,
        0u8..40,
        prop::option::of(0usize..3),
        0usize..7,
        prop::option::of(0u64..5_000_000),
        prop::option::of(0u64..90_000),
    )
        .prop_map(|(t, tz, n, repo, reason, cost, life)| {
            let body = Body::Down(Down {
                sandbox_id: sid(n),
                repo: repo.map(|r| REPOS[r].to_string()),
                reason: REASONS[reason],
                cost_micros: cost,
                cost_source: if cost.is_some() {
                    CostSource::Usage
                } else {
                    CostSource::None
                },
                lifetime_secs: life,
                idle_secs: life,
                outcome: OUTCOMES[usize::from(n % 4)],
            });
            event(T0 + t, tz, body)
        })
}

fn delegate() -> impl Strategy<Value = Event> {
    (
        0..SPAN,
        0u8..40,
        0u64..86_400,
        prop::option::of(0u64..86_400),
    )
        .prop_map(|(t, n, last, first)| {
            let body = Body::Delegate(Delegate {
                sandbox_id: sid(n),
                repo: REPOS[0].into(),
                first_activity: first.map(|f| T0 + t - f.min(t)),
                last_activity: T0 + t + last,
            });
            event(T0 + t, 0, body)
        })
}

fn log() -> impl Strategy<Value = (Vec<Event>, u64, i32)> {
    let line = prop_oneof![up(), down(), delegate()];
    (prop::collection::vec(line, 0..120), 0..SPAN, -720i32..=840)
}

fn compute(events: &[Event], now: u64, tz: i32) -> Report {
    let clock = Clock {
        now: T0 + now,
        tz_offset_min: tz,
    };
    stats::compute(events, &Filter::default(), clock)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(10_000))]

    #[test]
    fn cost_per_repo_sums_to_the_total((events, now, tz) in log()) {
        let r = compute(&events, now, tz);
        let sum: u64 = r.cost_by_repo.values().sum();
        prop_assert_eq!(sum, r.totals.cost_micros);
    }

    #[test]
    fn percentiles_are_ordered((events, now, tz) in log()) {
        let r = compute(&events, now, tz);
        for d in [r.link_ms, r.job_secs].into_iter().flatten() {
            prop_assert!(d.p50 <= d.p95 && d.p95 <= d.max, "{:?}", d);
        }
    }

    #[test]
    fn streaks_fit_in_the_active_days((events, now, tz) in log()) {
        let h = compute(&events, now, tz).habits;
        prop_assert!(h.streaks.longest <= h.active_days);
        prop_assert!(h.streaks.current <= h.streaks.longest);
    }

    #[test]
    fn punch_card_sums_to_the_run_count((events, now, tz) in log()) {
        let r = compute(&events, now, tz);
        prop_assert_eq!(r.habits.punch_card.len(), 7);
        prop_assert!(r.habits.punch_card.iter().all(|row| row.len() == 24));
        // The cells are u64, so each one is at least 0 by type.
        let cells: u64 = r.habits.punch_card.iter().flatten().sum();
        prop_assert_eq!(cells, r.totals.runs);
    }
}
