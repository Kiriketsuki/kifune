//! Tests of the `Plan` section of `kifune stats`. The boat replies are the
//! redacted fixtures `limits.json`, `limits-blocked.json` and `me.json` in
//! `tests/fixtures/boat`. Set `KIFUNE_UPDATE_GOLDEN=1` to rewrite the text
//! goldens after a deliberate change, then review the diff.

use std::path::{Path, PathBuf};

use kifune::boat::{
    BoatApi, CreateSandbox, ExecRequest, ExecResult, HostedPort, Limits, Me, Sandbox,
};
use kifune::commands::stats::{fetch_plan, unavailable_reason};
use kifune::events::Event;
use kifune::stats::plan::{self, Forecast, Plan, PlanSection};
use kifune::stats::render::{self, Charset, Style};
use kifune::stats::{self, Clock, Filter};
use kifune::{Error, Result};

/// 2026-12-01T12:00:00Z, five days into the period that starts on
/// 2026-11-26T07:20:16Z.
const NOW: u64 = 1_796_126_400;
const TZ: i32 = 480;
const CLOCK: Clock = Clock {
    now: NOW,
    tz_offset_min: TZ,
};

fn boat_fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/boat")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

fn limits(name: &str) -> Limits {
    serde_json::from_str(&boat_fixture(name)).unwrap()
}

fn me() -> Me {
    let v: serde_json::Value = serde_json::from_str(&boat_fixture("me.json")).unwrap();
    serde_json::from_value(v["user"].clone()).unwrap()
}

/// One `down` line. The JSON form keeps the test free of the `Down`
/// struct fields.
fn down(at: u64, id: &str, lifetime: u64) -> Event {
    let line = format!(
        r#"{{"v":1,"install_id":"0123456789abcdef","at":{at},"tz_offset_min":480,
"kind":"down","sandbox_id":"{id}","repo":"octo-user/sample-repo","reason":"user",
"cost_micros":null,"cost_source":"none","lifetime_secs":{lifetime},"idle_secs":null}}"#
    );
    serde_json::from_str(&line).unwrap()
}

/// One sandbox before the period and two in it, 150 s and 100 s.
fn log() -> Vec<Event> {
    vec![
        down(1_795_132_800, "bx_example1", 1_000),
        down(1_795_996_800, "bx_example2", 150),
        down(1_796_086_800, "bx_example3", 100),
    ]
}

fn live() -> Plan {
    plan::build(&limits("limits.json"), Some(&me()), &log(), CLOCK)
}

#[test]
fn the_plan_matches_the_hand_count() {
    let p = live();
    assert_eq!(p.login.as_deref(), Some("octo-user"));
    assert_eq!(p.plan_key.as_deref(), Some("box_20"));
    assert_eq!(p.quota_secs, Some(2_000_000));
    assert_eq!(p.remaining_secs, Some(1_971_121));
    assert_eq!(p.used_secs, Some(28_879), "quota minus remaining");
    assert_eq!(p.period_start.as_deref(), Some("2026-11-26"));
    assert_eq!(p.period_end.as_deref(), Some("2026-12-26"));
    assert_eq!(p.last_24h_secs, Some(14_475));
    // 28,879 s over 448,784 s of period time.
    assert_eq!(p.avg_per_day_secs, Some(5_560));
    assert_eq!(p.forecast_24h, Forecast::LastsPastPeriodEnd);
    assert_eq!(p.forecast_avg, Forecast::LastsPastPeriodEnd);
    assert_eq!(p.starts.day.as_ref().unwrap().used, Some(21));
    assert_eq!(p.wallet_micros, Some(12_500_000));
    assert_eq!(p.extra_starts, Some(true));
    assert_eq!(p.warning, None);
    assert_eq!(p.kifune_secs, 250, "only the downs in this period");
    assert_eq!(p.kifune_share_pct, Some(1));
}

#[test]
fn the_forecast_gives_a_date_before_the_period_end() {
    let l = Limits {
        subscription_quota_seconds: Some(58_879),
        subscription_remaining_seconds: Some(30_000),
        ..limits("limits.json")
    };
    let p = plan::build(&l, None, &[], CLOCK);
    let date = |d: &str| Forecast::RunsOut { date: d.into() };
    assert_eq!(p.forecast_24h, date("2026-12-03"));
    assert_eq!(p.forecast_avg, date("2026-12-07"));
    assert_eq!(p.login, None);
}

#[test]
fn a_spent_plan_and_a_negative_wallet() {
    let mut l = limits("limits.json");
    l.subscription_remaining_seconds = Some(-5);
    l.wallet = serde_json::from_str(r#"{"balanceDollars":-0.25}"#).unwrap();
    let p = plan::build(&l, None, &[], CLOCK);
    assert_eq!(p.remaining_secs, Some(0));
    assert_eq!(p.forecast_24h, Forecast::Exhausted);
    assert_eq!(p.wallet_micros, Some(-250_000));
}

#[test]
fn a_blocked_account_gives_a_warning() {
    let p = plan::build(&limits("limits-blocked.json"), Some(&me()), &log(), CLOCK);
    assert_eq!(p.can_start, Some(false));
    assert_eq!(p.blocked_reason.as_deref(), Some("subscription_required"));
    assert_eq!(
        p.warning.as_deref(),
        Some("boat refuses new sandboxes: subscription_required")
    );
    assert_eq!(p.quota_secs, None);
    assert_eq!(p.forecast_24h, Forecast::Unknown);
}

/// A `BoatApi` that answers only the two plan calls.
struct PlanBoat {
    limits: Result<Option<Limits>>,
    me: Result<Option<Me>>,
}

fn copy<T: Clone>(r: &Result<T>) -> Result<T> {
    match r {
        Ok(v) => Ok(v.clone()),
        Err(e) => Err(Error::Http(e.to_string())),
    }
}

impl BoatApi for PlanBoat {
    fn create(&self, _: &CreateSandbox) -> Result<Sandbox> {
        unreachable!()
    }
    fn get(&self, _: &str) -> Result<Sandbox> {
        unreachable!()
    }
    fn list_labelled(&self, _: &str) -> Result<Vec<Sandbox>> {
        unreachable!()
    }
    fn delete(&self, _: &str) -> Result<()> {
        unreachable!()
    }
    fn exec(&self, _: &str, _: &ExecRequest) -> Result<ExecResult> {
        unreachable!()
    }
    fn write_file(&self, _: &str, _: &str, _: &str) -> Result<()> {
        unreachable!()
    }
    fn host(&self, _: &str, _: u16, _: bool, _: bool) -> Result<HostedPort> {
        unreachable!()
    }
    fn limits(&self) -> Result<Option<Limits>> {
        copy(&self.limits)
    }
    fn me(&self) -> Result<Option<Me>> {
        copy(&self.me)
    }
}

#[test]
fn a_failed_me_call_leaves_the_account_unknown() {
    let boat = PlanBoat {
        limits: Ok(Some(limits("limits.json"))),
        me: Err(Error::Http("timed out".into())),
    };
    let PlanSection::Live(p) = fetch_plan(&boat, &log(), CLOCK) else {
        panic!("a /me failure must keep the plan");
    };
    assert_eq!(p.login, None);
    assert_eq!(p.used_secs, Some(28_879));
}

#[test]
fn a_failed_limits_call_makes_the_plan_unavailable() {
    let boat = PlanBoat {
        limits: Err(Error::Http("boat request failed: timeout".into())),
        me: Ok(Some(me())),
    };
    let section = fetch_plan(&boat, &[], CLOCK);
    let PlanSection::Unavailable { reason } = &section else {
        panic!("{section:?}");
    };
    assert!(reason.contains("timeout"), "{reason}");
    let refused = Error::Boat {
        status: 403,
        code: "forbidden".into(),
        message: "m".into(),
    };
    assert!(unavailable_reason(&refused).contains("account.read"));
}

fn report_with(section: PlanSection) -> stats::Report {
    let r = stats::compute(&log(), &Filter::default(), CLOCK);
    stats::Report {
        plan: Some(section),
        ..r
    }
}

#[test]
fn json_carries_the_plan_object() {
    let r = report_with(PlanSection::Live(Box::new(live())));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["plan"]["status"], "live");
    assert_eq!(v["plan"]["used_secs"], 28_879);
    assert_eq!(v["plan"]["login"], "octo-user");
    assert_eq!(v["plan"]["forecast_24h"]["kind"], "lasts_past_period_end");
    assert_eq!(v["plan"]["starts"]["day"]["limit"], 150);
    let skipped = report_with(PlanSection::Skipped {
        reason: "--offline".into(),
    });
    let v = serde_json::to_value(&skipped).unwrap();
    assert_eq!(v["plan"]["status"], "skipped");
    let none = stats::compute(&log(), &Filter::default(), CLOCK);
    let v = serde_json::to_value(&none).unwrap();
    assert!(v.get("plan").is_none(), "compute alone adds no plan");
}

#[test]
fn text_shows_one_line_when_unavailable_and_none_when_skipped() {
    let r = report_with(PlanSection::Unavailable {
        reason: "boat answered 503 busy".into(),
    });
    for style in [Style::Dense, Style::Sectioned] {
        let text = render::render(&r, style, Charset::Ascii);
        let hits: Vec<&str> = text.lines().filter(|l| l.contains("plan")).collect();
        assert_eq!(
            hits,
            ["plan: unavailable (boat answered 503 busy)"],
            "{text}"
        );
        assert!(!text.contains("Plan (live"), "{text}");
    }
    let skipped = report_with(PlanSection::Skipped {
        reason: "--offline".into(),
    });
    let text = render::render(&skipped, Style::Sectioned, Charset::Ascii);
    assert!(!text.to_lowercase().contains("plan"), "{text}");
}

#[test]
fn an_empty_log_still_shows_the_plan() {
    let r = stats::Report {
        plan: Some(PlanSection::Live(Box::new(live()))),
        ..stats::compute(&[], &Filter::default(), CLOCK)
    };
    let text = render::render(&r, Style::Sectioned, Charset::Unicode);
    let first = text.lines().next().unwrap();
    assert_eq!(first, render::EMPTY);
    assert!(text.contains("── Plan (live from boat) "), "{text}");
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stats")
}

fn golden(name: &str, got: &str) {
    let path = golden_dir().join(name);
    if std::env::var_os("KIFUNE_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, got).unwrap();
    }
    let want = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(got, want, "golden {name} differs");
}

#[test]
fn plan_goldens_fit_80_columns() {
    let live = report_with(PlanSection::Live(Box::new(live())));
    let blocked = report_with(PlanSection::Live(Box::new(plan::build(
        &limits("limits-blocked.json"),
        Some(&me()),
        &log(),
        CLOCK,
    ))));
    let cases = [
        (
            "plan-sectioned.txt",
            &live,
            Style::Sectioned,
            Charset::Unicode,
        ),
        (
            "plan-sectioned-ascii.txt",
            &live,
            Style::Sectioned,
            Charset::Ascii,
        ),
        ("plan-dense.txt", &live, Style::Dense, Charset::Unicode),
        (
            "plan-blocked.txt",
            &blocked,
            Style::Sectioned,
            Charset::Unicode,
        ),
    ];
    for (name, r, style, cs) in cases {
        let text = render::render(r, style, cs);
        for line in text.lines() {
            assert!(line.chars().count() <= render::WIDTH, "{name}: {line}");
        }
        golden(name, &text);
    }
}

#[test]
fn json_never_carries_the_email() {
    let r = report_with(PlanSection::Live(Box::new(live())));
    let text = serde_json::to_string(&r).unwrap();
    assert!(!text.contains("example.com"), "{text}");
    assert!(!text.contains("\"email\""), "{text}");
}

#[test]
fn the_email_shows_only_without_a_login() {
    let no_login = Me {
        login: Some("  ".into()),
        email: Some("octo-user@example.com".into()),
    };
    let p = plan::build(&limits("limits.json"), Some(&no_login), &[], CLOCK);
    assert_eq!(p.login, None);
    let r = report_with(PlanSection::Live(Box::new(p)));
    let text = render::render(&r, Style::Sectioned, Charset::Ascii);
    assert!(
        text.contains("account octo-user@example.com  plan box_20"),
        "{text}"
    );
    let json = serde_json::to_string(&r).unwrap();
    assert!(!json.contains("example.com"), "{json}");
    let both = render::render(
        &report_with(PlanSection::Live(Box::new(live()))),
        Style::Sectioned,
        Charset::Ascii,
    );
    assert!(both.contains("account octo-user  plan box_20"), "{both}");
    assert!(!both.contains("example.com"), "{both}");
}

#[test]
fn quota_and_remaining_come_from_one_source() {
    let mut l = limits("limits.json");
    l.subscription_remaining_seconds = None;
    let p = plan::build(&l, None, &[], CLOCK);
    // The plan hours give both: 555.56 h and 547.53 h.
    assert_eq!(p.quota_secs, Some(2_000_016));
    assert_eq!(p.remaining_secs, Some(1_971_108));
    l.plan_included = None;
    let p = plan::build(&l, None, &[], CLOCK);
    assert_eq!(
        (p.quota_secs, p.remaining_secs, p.used_secs),
        (None, None, None)
    );
}

#[test]
fn a_full_start_window_warns_with_the_reset() {
    let full: Limits = serde_json::from_str(
        r#"{"canStart":false,"blockedReason":null,"startBlockedReason":"start_limit",
"startWindowFull":"hour","sandboxPlanKey":"box_20",
"starts":{"hour":{"limit":50,"used":50,"remaining":0,"resetsAt":"2026-12-01T13:00:00Z"}}}"#,
    )
    .unwrap();
    let p = plan::build(&full, Some(&me()), &[], CLOCK);
    assert_eq!(
        p.warning.as_deref(),
        Some("hour start window full (50/50), resets 12-01 21:00")
    );
    let r = report_with(PlanSection::Live(Box::new(p)));
    let text = render::render(&r, Style::Sectioned, Charset::Ascii);
    let line = text.lines().find(|l| l.contains("WARNING")).unwrap();
    assert_eq!(
        line,
        "  WARNING hour start window full (50/50), resets 12-01 21:00 fix: wait"
    );
    assert!(line.chars().count() <= render::WIDTH, "{line}");
}

#[test]
fn an_unconvertible_time_left_stays_unknown() {
    let mut l = limits("limits.json");
    l.subscription_quota_seconds = None;
    l.plan_included = serde_json::from_str(
        r#"{"vmHours":555.56,"vmHoursRemaining":1e300,"periodEnd":"2026-12-26T07:20:16.000Z"}"#,
    )
    .unwrap();
    let p = plan::build(&l, None, &[], CLOCK);
    assert_eq!(p.remaining_secs, None);
    assert_eq!(p.forecast_24h, Forecast::Unknown, "never a false Exhausted");
}

/// A fake email-shaped boat login. The masked form keeps the first
/// character and the domain.
const EMAIL_LOGIN: &str = "octo.user@example.com";
const MASKED_LOGIN: &str = "o***@example.com";

fn email_plan() -> Plan {
    let me = Me {
        login: Some(EMAIL_LOGIN.into()),
        email: Some(EMAIL_LOGIN.into()),
    };
    plan::build(&limits("limits.json"), Some(&me), &log(), CLOCK)
}

#[test]
fn json_masks_an_email_shaped_login() {
    let r = report_with(PlanSection::Live(Box::new(email_plan())));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["plan"]["login"], MASKED_LOGIN);
    let json = serde_json::to_string_pretty(&r).unwrap();
    assert!(!json.contains("octo.user"), "{json}");
}

#[test]
fn the_terminal_keeps_the_full_login() {
    let r = report_with(PlanSection::Live(Box::new(email_plan())));
    let text = render::render(&r, Style::Sectioned, Charset::Ascii);
    assert!(text.contains(EMAIL_LOGIN), "{text}");
}

#[test]
fn json_masks_an_email_in_boat_free_text() {
    let says = format!("account {EMAIL_LOGIN} is suspended");
    let p = Plan {
        blocked_reason: Some(says.clone()),
        warning: Some(format!("boat refuses new sandboxes: {says}")),
        block: Some(kifune::boat::account::Block::Billing {
            reason: says.clone(),
        }),
        ..live()
    };
    let other = Plan {
        block: Some(kifune::boat::account::Block::Other {
            reason: says.clone(),
        }),
        ..live()
    };
    let sections = [
        PlanSection::Live(Box::new(p)),
        PlanSection::Live(Box::new(other)),
        PlanSection::Unavailable {
            reason: says.clone(),
        },
        PlanSection::Skipped {
            reason: says.clone(),
        },
    ];
    for section in sections {
        let json = serde_json::to_string(&report_with(section)).unwrap();
        assert!(!json.contains("octo.user"), "{json}");
        assert!(
            json.contains(&format!("account {MASKED_LOGIN} is")),
            "{json}"
        );
    }
}
