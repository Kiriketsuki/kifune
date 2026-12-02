//! The stats log lines that `up`, `down` and the rollback write, against the
//! fakes.

mod bootstrap_support;

use bootstrap_support::*;
use kifune::bootstrap::{self, DownReason, Why};
use kifune::config::Config;
use kifune::events::{self, Body, CostSource, Down, Event, Up};
use kifune::state::{self, Entry};
use serde_json::json;

const WHY: Why = Why {
    reason: DownReason::User,
    install_id: INSTALL_ID,
    outcome: None,
};

fn track(tmp: &TempStore, id: &str, busy: Option<(u64, u64)>) {
    let entry = Entry {
        sandbox_id: id.into(),
        environment_id: Some(ENV_ID.into()),
        repo: "octo-user/sample-repo".into(),
        url: None,
        created_at: kifune::reaper::now_secs() - 100,
        last_busy_at: busy.map(|b| b.1),
        ever_busy: busy.is_some(),
        first_busy_at: busy.map(|b| b.0),
        ..Default::default()
    };
    tmp.store.update(|s| state::with_entry(&s, entry)).unwrap();
}

fn lines(tmp: &TempStore) -> Vec<Event> {
    events::read(&events::path(&tmp.store)).unwrap()
}

fn downs(tmp: &TempStore) -> Vec<Down> {
    lines(tmp)
        .into_iter()
        .filter_map(|e| match e.body {
            Body::Down(d) => Some(d),
            _ => None,
        })
        .collect()
}

fn ups(tmp: &TempStore) -> Vec<Up> {
    lines(tmp)
        .into_iter()
        .filter_map(|e| match e.body {
            Body::Up(u) => Some(u),
            _ => None,
        })
        .collect()
}

/// A `boat_exec` call after the thread work moves `last_busy_at`, but the
/// delegate line keeps the thread time.
#[test]
fn delegate_line_times_only_the_thread_work() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, None);
    tmp.store
        .update(|s| state::mark_busy(&s, SANDBOX_ID, 1000))
        .unwrap();
    tmp.store
        .update(|s| state::start_exec(&s, SANDBOX_ID, 5000, &state::ExecHold::new(5600)))
        .unwrap();
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    match &lines(&tmp)[0].body {
        Body::Delegate(d) => assert_eq!(d.last_activity, 1000),
        other => panic!("{other:?}"),
    }
}

#[test]
fn down_writes_delegate_then_down_with_cost_and_lifetime() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    *boat.listed_cost.lock().unwrap() = Some(json!({"dollars": 0.0042, "seconds": 420}));
    track(&tmp, SANDBOX_ID, Some((1000, 2000)));
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    let all = lines(&tmp);
    assert_eq!(all.len(), 2, "{all:#?}");
    assert!(all.iter().all(|e| e.install_id == INSTALL_ID && e.v == 1));
    match &all[0].body {
        Body::Delegate(d) => {
            assert_eq!((d.first_activity, d.last_activity), (Some(1000), 2000));
        }
        other => panic!("{other:?}"),
    }
    let d = &downs(&tmp)[0];
    assert_eq!(d.reason, DownReason::User);
    assert_eq!(d.cost_micros, Some(4200));
    assert_eq!(d.cost_source, CostSource::List);
    assert_eq!(d.repo.as_deref(), Some("octo-user/sample-repo"));
    let life = d.lifetime_secs.unwrap();
    assert!((100..110).contains(&life), "{life}");
}

#[test]
fn down_twice_writes_two_lines_for_the_reader_to_merge() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, None);
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    let d = downs(&tmp);
    assert_eq!(d.len(), 2);
    assert_eq!(d[0].repo.as_deref(), Some("octo-user/sample-repo"));
    assert_eq!(
        d[1].repo, None,
        "state forgot the sandbox after the first run"
    );
}

#[test]
fn failed_unlink_still_logs_the_delete_and_the_retry_logs_again() {
    let ev = events();
    let mut t3 = FakeT3::new(&ev);
    t3.unlink_error = Some("t3 is gone".into());
    let (boat, tmp) = (FakeBoat::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, None);
    assert!(bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).is_err());
    assert_eq!(downs(&tmp).len(), 1, "boat deleted it, so the line exists");
    let t3 = FakeT3::new(&ev);
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    assert_eq!(downs(&tmp).len(), 2);
}

#[test]
fn failed_delete_writes_no_line() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    boat.fail("delete");
    track(&tmp, SANDBOX_ID, None);
    assert!(bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).is_err());
    assert!(lines(&tmp).is_empty());
}

#[test]
fn untracked_id_takes_repo_and_age_from_the_boat_listing() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    *boat.listed_cost.lock().unwrap() = Some(json!(0.5));
    let why = Why {
        reason: DownReason::Untracked,
        ..WHY
    };
    bootstrap::down(&boat, &t3, &tmp.store, "bx_orphan01", &why).unwrap();
    let d = &downs(&tmp)[0];
    assert_eq!(d.repo.as_deref(), Some("octo-user/label-repo"));
    assert_eq!(d.reason, DownReason::Untracked);
    assert_eq!(d.cost_micros, Some(500_000));
    assert!(d.lifetime_secs.is_some());
}

#[test]
fn a_failed_cost_read_never_blocks_the_delete() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    *boat.fail_cost.lock().unwrap() = true;
    track(&tmp, SANDBOX_ID, None);
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    assert_eq!(downs(&tmp)[0].cost_micros, None);
}

#[test]
fn up_writes_one_line_with_each_step() {
    let rig = Rig::new(signin_off_config());
    rig.up("octo-user/sample-repo", Some("main")).unwrap();
    let u = ups(&rig.tmp);
    assert_eq!(u.len(), 1);
    assert_eq!(u[0].sandbox_id.as_deref(), Some(SANDBOX_ID));
    assert_eq!(u[0].git_ref.as_deref(), Some("main"));
    assert_eq!(u[0].failed_step, None);
    let names: Vec<&str> = u[0].steps.iter().map(|s| s.step.as_str()).collect();
    assert_eq!(names[..4], ["guard", "t3-version", "create", "wait-ready"]);
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "a repeated step is summed once");
}

#[test]
fn up_logs_the_job_kind_and_label_but_never_the_text() {
    let rig = Rig::new(signin_off_config());
    let token = format!("ghp_{}", "a".repeat(36));
    let job = format!("API_TOKEN=s3cret cargo test --workspace --token {token}");
    rig.up_job("octo-user/sample-repo", &job).unwrap();
    let u = &ups(&rig.tmp)[0];
    assert_eq!(u.job_kind, Some(events::JobKind::Test));
    assert_eq!(u.job_label.as_deref(), Some("cargo test"));
    let raw = std::fs::read_to_string(events::path(&rig.tmp.store)).unwrap();
    assert!(!raw.contains("s3cret") && !raw.contains("ghp_"), "{raw}");
    assert!(!raw.contains("--workspace"), "{raw}");
    assert!(rig.steps.borrow().iter().all(|s| !s.contains("s3cret")));
}

#[test]
fn up_without_a_job_leaves_the_job_fields_out() {
    let rig = Rig::new(signin_off_config());
    rig.up("octo-user/sample-repo", None).unwrap();
    let u = &ups(&rig.tmp)[0];
    assert_eq!((u.job_kind, u.job_label.as_deref()), (None, None));
    let raw = std::fs::read_to_string(events::path(&rig.tmp.store)).unwrap();
    assert!(!raw.contains("job_"), "{raw}");
}

#[test]
fn up_records_the_machine_state_it_can_read() {
    let rig = Rig::new(signin_off_config());
    rig.up("octo-user/sample-repo", None).unwrap();
    let u = &ups(&rig.tmp)[0];
    if cfg!(target_os = "linux") {
        assert!(u.load_1m_x100.is_some() && u.free_ram_mib.is_some());
    }
    if cfg!(windows) {
        assert_eq!((u.load_1m_x100, u.governor_busy), (None, None));
    }
}

#[test]
fn down_logs_the_outcome_that_the_caller_gave() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, None);
    let why = Why {
        outcome: Some(events::Outcome::Pass),
        ..WHY
    };
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &why).unwrap();
    assert_eq!(downs(&tmp)[0].outcome, Some(events::Outcome::Pass));
}

#[test]
fn failed_up_logs_the_failed_step_and_a_rollback_down() {
    let rig = Rig::new(signin_off_config());
    rig.boat.fail("host");
    assert!(rig.up("octo-user/sample-repo", None).is_err());
    let u = ups(&rig.tmp);
    assert_eq!(u[0].failed_step.as_deref(), Some("host"));
    assert_eq!(u[0].sandbox_id.as_deref(), Some(SANDBOX_ID));
    let d = downs(&rig.tmp);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].reason, DownReason::Rollback);
}

#[test]
fn failed_create_logs_the_boat_error_code_and_message() {
    let rig = Rig::new(signin_off_config());
    rig.boat.fail("create");
    assert!(rig.up("octo-user/sample-repo", None).is_err());
    let u = &ups(&rig.tmp)[0];
    assert_eq!(u.failed_step.as_deref(), Some("create"));
    assert_eq!(u.error_code.as_deref(), Some("internal"));
    assert_eq!(u.error_message.as_deref(), Some("fake create failure"));
}

#[test]
fn a_non_json_create_failure_logs_no_boat_error() {
    let rig = Rig::new(signin_off_config());
    rig.boat
        .fail_with("create", FakeError::Http("<html>bad gateway</html>".into()));
    assert!(rig.up("octo-user/sample-repo", None).is_err());
    let u = &ups(&rig.tmp)[0];
    assert_eq!(u.failed_step.as_deref(), Some("create"));
    assert_eq!(
        (u.error_code.as_deref(), u.error_message.as_deref()),
        (None, None)
    );
    assert!(!raw_log(&rig.tmp).contains("bad gateway"));
}

/// A fake sign-in token that no `redact` rule matches, so only the literal
/// scrub of the sign-in token can mask it.
const PLAIN_TOKEN: &str = "plain-fake-signin-value-77";

fn signin_rig(token: &str) -> Rig {
    let mut rig = Rig::new(Config {
        gh_signin: true,
        ..signin_off_config()
    });
    rig.gh.token = Some(token.into());
    rig
}

fn fail_create(rig: &Rig, code: &str, message: &str) -> Up {
    rig.boat.fail_with(
        "create",
        FakeError::Boat {
            code: code.into(),
            message: message.into(),
        },
    );
    assert!(rig.up("octo-user/sample-repo", None).is_err());
    ups(&rig.tmp).remove(0)
}

fn raw_log(tmp: &TempStore) -> String {
    std::fs::read_to_string(events::path(&tmp.store)).unwrap()
}

#[test]
fn the_signin_token_in_a_boat_message_is_masked() {
    for token in [GH_TOKEN, PLAIN_TOKEN] {
        let rig = signin_rig(token);
        let u = fail_create(
            &rig,
            "bad_request",
            &format!("token {token} is not allowed"),
        );
        assert_eq!(
            u.error_message.as_deref(),
            Some("token *** is not allowed"),
            "{token}"
        );
        assert!(!raw_log(&rig.tmp).contains(token), "{token}");
    }
}

#[test]
fn the_signin_token_in_a_boat_code_is_masked() {
    let rig = signin_rig(PLAIN_TOKEN);
    let u = fail_create(&rig, &format!("code_{PLAIN_TOKEN}"), "boom");
    assert_eq!(u.error_code.as_deref(), Some("code_***"));
    assert!(!raw_log(&rig.tmp).contains(PLAIN_TOKEN));
}

/// An invisible character inside the token must not hide it from the
/// literal scrub. The clean step drops it before the scrub runs. The cases
/// are a format character, the combining grapheme joiner, a Hangul filler
/// and a variation selector.
#[test]
fn an_invisible_character_cannot_hide_the_signin_token() {
    let (head, tail) = PLAIN_TOKEN.split_at(8);
    for c in ['\u{200B}', '\u{034F}', '\u{3164}', '\u{FE0F}'] {
        let rig = signin_rig(PLAIN_TOKEN);
        let u = fail_create(&rig, "bad_request", &format!("bad {head}{c}{tail} end"));
        let at = format!("U+{:04X}", u32::from(c));
        assert_eq!(u.error_message.as_deref(), Some("bad *** end"), "{at}");
        assert!(!raw_log(&rig.tmp).contains(tail), "{at}");
    }
}

/// The pre-cut splits the token. The split head must not reach the log,
/// even after the leading blanks shrink away under `trim`.
#[test]
fn a_huge_message_cannot_leak_a_split_signin_token() {
    let rig = signin_rig(PLAIN_TOKEN);
    let lead = "\n".repeat(events::MAX_RAW_CHARS - 10);
    let u = fail_create(&rig, "bad_request", &format!("{lead}{PLAIN_TOKEN} tail"));
    assert_eq!(u.error_message, None);
    assert!(!raw_log(&rig.tmp).contains(&PLAIN_TOKEN[..10]));
}

/// Returns the step and the detail of the error that a failed create
/// returns from `up`.
fn create_error(rig: &Rig, code: &str, message: &str) -> (String, String) {
    rig.boat.fail_with(
        "create",
        FakeError::Boat {
            code: code.into(),
            message: message.into(),
        },
    );
    step_error(rig.up("octo-user/sample-repo", None).unwrap_err())
}

/// The error that `up` returns gets the same clean step as the log line,
/// so a split token cannot pass the literal scrub there either.
#[test]
fn an_invisible_character_cannot_hide_the_token_in_the_create_error() {
    let (head, tail) = PLAIN_TOKEN.split_at(8);
    for c in ['\u{200B}', '\u{034F}', '\u{3164}', '\u{FE0F}'] {
        let rig = signin_rig(PLAIN_TOKEN);
        let msg = format!("bad {head}{c}{tail} end");
        let (step, detail) = create_error(&rig, "bad_request", &msg);
        let at = format!("U+{:04X}", u32::from(c));
        assert_eq!(step, "create", "{at}");
        assert!(detail.contains("bad *** end"), "{at}: {detail}");
        assert!(!detail.contains(tail), "{at}: {detail}");
    }
}

#[test]
fn the_create_error_drops_bidi_and_control_characters() {
    let rig = Rig::new(signin_off_config());
    let (_, detail) = create_error(&rig, "bad\u{202E}_request", "line1\nline2\u{2066}x");
    assert!(detail.contains("bad_request"), "{detail}");
    assert!(detail.contains("line1 line2x"), "{detail}");
    assert!(!detail.chars().any(char::is_control), "{detail:?}");
}

#[test]
fn a_huge_create_error_is_cut() {
    let rig = signin_rig(PLAIN_TOKEN);
    let msg = format!("{PLAIN_TOKEN} {}", "word ".repeat(100_000));
    let (_, detail) = create_error(&rig, "bad_request", &msg);
    assert_eq!(detail.chars().count(), bootstrap::MAX_DETAIL_CHARS);
    assert!(detail.contains("bad_request: *** word"), "{detail}");
    assert!(!detail.contains(PLAIN_TOKEN));
}

#[test]
fn a_blank_boat_code_is_not_logged() {
    let rig = Rig::new(signin_off_config());
    let u = fail_create(&rig, " \t ", "quota reached");
    assert_eq!(u.error_code, None);
    assert_eq!(u.error_message.as_deref(), Some("quota reached"));
}

#[test]
fn a_later_failure_logs_no_boat_error() {
    let rig = Rig::new(signin_off_config());
    rig.boat.fail("host");
    assert!(rig.up("octo-user/sample-repo", None).is_err());
    let u = &ups(&rig.tmp)[0];
    assert_eq!(
        (u.error_code.as_deref(), u.error_message.as_deref()),
        (None, None)
    );
}

#[test]
fn refused_up_logs_a_run_with_no_sandbox() {
    let rig = Rig::new(signin_off_config());
    assert!(rig.up("someone-else/sample-repo", None).is_err());
    let u = ups(&rig.tmp);
    assert_eq!(u[0].failed_step.as_deref(), Some("guard"));
    assert_eq!(u[0].sandbox_id, None);
    assert!(downs(&rig.tmp).is_empty());
}

#[test]
fn usage_wins_over_the_list_cost() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    *boat.listed_cost.lock().unwrap() = Some(json!({"dollars": 0.0042}));
    *boat.usage.lock().unwrap() = Some(json!({"dollars": 0.0123, "seconds": 1230}));
    track(&tmp, SANDBOX_ID, None);
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    let d = &downs(&tmp)[0];
    assert_eq!(
        (d.cost_micros, d.cost_source),
        (Some(12_300), CostSource::Usage)
    );
}

#[test]
fn no_cost_anywhere_logs_source_none() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, None);
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    let d = &downs(&tmp)[0];
    assert_eq!((d.cost_micros, d.cost_source), (None, CostSource::None));
}

#[test]
fn a_gone_sandbox_has_an_unknown_cost() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    *boat.usage.lock().unwrap() = Some(json!({"dollars": 0.5}));
    track(&tmp, SANDBOX_ID, None);
    let why = Why {
        reason: DownReason::Gone,
        ..WHY
    };
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &why).unwrap();
    let d = &downs(&tmp)[0];
    assert_eq!((d.cost_micros, d.cost_source), (None, CostSource::None));
}

#[test]
fn a_usage_cost_for_a_tracked_sandbox_skips_the_list_read() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    *boat.usage.lock().unwrap() = Some(json!({"dollars": 0.001}));
    track(&tmp, SANDBOX_ID, None);
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    assert_eq!(
        boat.list_cost_reads
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[test]
fn a_gone_sandbox_makes_no_cost_read() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, None);
    let why = Why {
        reason: DownReason::Gone,
        ..WHY
    };
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &why).unwrap();
    assert_eq!(
        boat.list_cost_reads
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

#[test]
fn an_invalid_ref_is_not_logged() {
    let rig = Rig::new(signin_off_config());
    assert!(rig.up("octo-user/sample-repo", Some("$(id)")).is_err());
    assert_eq!(ups(&rig.tmp)[0].git_ref, None);
}
