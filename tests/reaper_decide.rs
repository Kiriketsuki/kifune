//! The pure reaper rules and the busy parser.

#[path = "mcp_fakes/mod.rs"]
mod fakes;

use std::collections::BTreeMap;

use fakes::{FakeBoat, Log, entry};
use kifune::boat::ExecResult;
use kifune::reaper::{
    Action, Probe, decide, parse_busy, parse_probe, parse_rfc3339, probe_command, probe_threads,
    project_path,
};
use kifune::state::Entry;

const NOW: u64 = 1_000_000;
const MIN: u64 = 60;
const IDLE: u64 = 10;
const TTL: u64 = 60;

fn reap(reason: &str) -> Action {
    Action::Reap {
        reason: reason.into(),
    }
}

/// A probe with no threads, or with one busy thread.
fn simple(busy: bool) -> Probe {
    Probe {
        busy,
        threads: usize::from(busy),
        latest_activity: busy.then_some(NOW),
        earliest_activity: None,
    }
}

/// A probe with one idle thread whose last activity was at `at`.
fn idle_thread(at: u64) -> Probe {
    Probe {
        busy: false,
        threads: 1,
        latest_activity: Some(at),
        earliest_activity: None,
    }
}

/// Runs `decide` for one tracked entry that boat lists.
fn one(e: kifune::state::Entry, busy: Option<bool>) -> Action {
    one_probe(e, busy.map(simple))
}

fn one_probe(e: kifune::state::Entry, probe: Option<Probe>) -> Action {
    let ids = vec![e.sandbox_id.clone()];
    let map: BTreeMap<String, Probe> = probe
        .map(|p| (e.sandbox_id.clone(), p))
        .into_iter()
        .collect();
    let out = decide(NOW, &[e], &ids, &map, IDLE, TTL);
    assert_eq!(out.len(), 1);
    out[0].1.clone()
}

#[test]
fn busy_sandbox_is_kept_and_marked() {
    let e = entry("bx_aaaa0001", NOW - 50 * MIN, Some(NOW - 40 * MIN), true);
    assert_eq!(one(e, Some(true)), Action::MarkBusy);
}

#[test]
fn idle_sandbox_is_reaped() {
    let e = entry(
        "bx_aaaa0001",
        NOW - 30 * MIN,
        Some(NOW - (IDLE + 1) * MIN),
        true,
    );
    assert_eq!(one(e, Some(false)), reap("idle"));
}

#[test]
fn recently_busy_sandbox_is_kept() {
    let e = entry(
        "bx_aaaa0001",
        NOW - 30 * MIN,
        Some(NOW - (IDLE - 1) * MIN),
        true,
    );
    assert_eq!(one(e, Some(false)), Action::Keep);
    let edge = entry("bx_aaaa0001", NOW - 30 * MIN, Some(NOW - IDLE * MIN), true);
    assert_eq!(one(edge, Some(false)), Action::Keep, "the limit is strict");
}

#[test]
fn ever_busy_without_last_busy_uses_created_at() {
    let e = entry("bx_aaaa0001", NOW - (IDLE + 1) * MIN, None, true);
    assert_eq!(one(e, Some(false)), reap("idle"));
}

/// The never-used clock starts when `up` hands the sandbox over, so a
/// slow `up` does not use up the agent's window.
#[test]
fn never_used_sandbox_waits_one_idle_window_after_up() {
    let ready = |at: u64| Entry {
        ready_at: Some(at),
        ..entry("bx_aaaa0001", NOW - 50 * MIN, None, false)
    };
    assert_eq!(
        one(ready(NOW - (IDLE - 1) * MIN), Some(false)),
        Action::Keep
    );
    assert_eq!(
        one(ready(NOW - (IDLE + 1) * MIN), Some(false)),
        reap("never-used")
    );
}

/// An `up` that never finished keeps three windows from creation.
#[test]
fn unfinished_up_waits_three_idle_windows_from_creation() {
    let young = entry("bx_aaaa0001", NOW - (3 * IDLE - 1) * MIN, None, false);
    assert_eq!(one(young, Some(false)), Action::Keep);
    let old = entry("bx_aaaa0001", NOW - (3 * IDLE + 1) * MIN, None, false);
    assert_eq!(one(old, Some(false)), reap("never-used"));
}

/// A long exec holds the sandbox past the idle window, even with
/// `idle_minutes` at 1, and the idle clock starts when the exec ends.
#[test]
fn a_running_exec_keeps_the_sandbox_with_a_one_minute_window() {
    let running = Entry {
        exec_holds: vec![kifune::state::ExecHold::new(NOW + 30)],
        ready_at: Some(NOW - 20 * MIN),
        ..entry("bx_aaaa0001", NOW - 20 * MIN, Some(NOW - 9 * MIN), false)
    };
    let ids = vec![running.sandbox_id.clone()];
    let probes = BTreeMap::from([(running.sandbox_id.clone(), simple(false))]);
    let out = decide(NOW, std::slice::from_ref(&running), &ids, &probes, 1, TTL);
    assert_eq!(out[0].1, Action::Keep);
    let ended = Entry {
        exec_holds: Vec::new(),
        ..running
    };
    let out = decide(NOW, &[ended], &ids, &probes, 1, TTL);
    assert_eq!(out[0].1, reap("idle"));
}

/// A `boat_exec` call writes `last_busy_at` but leaves `ever_busy` false,
/// because no T3 thread ran. The reaper counts the exec as activity.
#[test]
fn exec_activity_keeps_a_sandbox_without_threads() {
    let recent = entry("bx_aaaa0001", NOW - 50 * MIN, Some(NOW - 2 * MIN), false);
    assert_eq!(one(recent, Some(false)), Action::Keep);
    let stale = entry("bx_aaaa0001", NOW - 50 * MIN, Some(NOW - 11 * MIN), false);
    assert_eq!(one(stale, Some(false)), reap("idle"));
}

#[test]
fn ttl_wins_over_busy_and_over_a_failed_probe() {
    let old = || entry("bx_aaaa0001", NOW - (TTL + 1) * MIN, Some(NOW), true);
    assert_eq!(one(old(), Some(true)), reap("ttl"));
    assert_eq!(one(old(), None), reap("ttl"));
}

#[test]
fn failed_probe_keeps() {
    let e = entry("bx_aaaa0001", NOW - 50 * MIN, Some(NOW - 45 * MIN), true);
    assert_eq!(one(e, None), Action::Keep);
}

#[test]
fn tracked_sandbox_missing_from_boat_is_gone() {
    let e = entry("bx_aaaa0001", NOW - MIN, None, false);
    let out = decide(NOW, &[e], &[], &BTreeMap::new(), IDLE, TTL);
    assert_eq!(out, vec![("bx_aaaa0001".to_string(), reap("gone"))]);
}

#[test]
fn orphan_sandbox_is_reaped() {
    let e = entry("bx_aaaa0001", NOW - MIN, None, false);
    let ids = vec!["bx_aaaa0001".to_string(), "bx_orphan01".to_string()];
    let busy = BTreeMap::from([("bx_aaaa0001".to_string(), simple(false))]);
    let out = decide(NOW, &[e], &ids, &busy, IDLE, TTL);
    assert_eq!(
        out,
        vec![
            ("bx_aaaa0001".to_string(), Action::Keep),
            ("bx_orphan01".to_string(), Action::ReapOrphan),
        ]
    );
}

#[test]
fn parser_reads_plausible_shapes() {
    let at = r#""updatedAt": "2026-12-01T03:57:04.280Z""#;
    let cases = [
        ("[]".to_string(), false),
        (r#"{"threads": []}"#.to_string(), false),
        (r#"[{"id": "t1", "status": "running"}]"#.to_string(), true),
        (
            r#"[{"status": "idle"}, {"state": "In-Progress"}]"#.to_string(),
            true,
        ),
        (
            format!(r#"[{{"latestTurn": {{"state": "completed"}}, {at}}}]"#),
            false,
        ),
        (
            r#"[{"session": {"status": {"type": "running"}}}]"#.to_string(),
            true,
        ),
        (r#"{"items": [{"RunStatus": "QUEUED"}]}"#.to_string(), true),
        (r#"{"data": [{"turnStatus": "waiting"}]}"#.to_string(), true),
        (
            format!(r#"[{{"status": "ready", {at}}}, {{"status": "archived"}}]"#),
            false,
        ),
        (
            format!(r#"[{{"status": "pending approval", {at}}}]"#),
            false,
        ),
        (r#"[{"status": "pending"}]"#.to_string(), true),
        (
            format!(r#"[{{"status": "completed", "pendingBackgroundTasks": [{{}}], {at}}}]"#),
            true,
        ),
    ];
    for (text, want) in cases {
        assert_eq!(parse_busy(&text).unwrap(), want, "{text}");
    }
}

#[test]
fn real_status_key_wins_over_fallback_keys() {
    let text =
        r#"[{"status": "completed", "state": "running", "updatedAt": "2026-12-01T03:57:04Z"}]"#;
    assert!(!parse_busy(text).unwrap());
}

#[test]
fn parser_refuses_unknown_shapes() {
    for text in [
        "No T3 Code project matches '.'. Pass a project id",
        r#"{"foo": 1}"#,
        r#"[{"id": "t1", "title": "x"}]"#,
        r#"[{"status": 3}]"#,
        r#"[{"status": "completed"}]"#,
        r#"[{"status": "completed", "updatedAt": "yesterday"}]"#,
        "",
    ] {
        assert!(parse_busy(text).is_err(), "{text}");
    }
}

fn fixture(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/t3/0.1.13/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path).unwrap()
}

/// The thread list that T9 captured while a Claude thread ran.
#[test]
fn captured_running_thread_list_reads_busy() {
    let p = parse_probe(&fixture("thread-list-running.json")).unwrap();
    assert!(p.busy);
    assert_eq!(p.threads, 1);
    assert_eq!(p.latest_activity, parse_rfc3339("2026-12-01T03:56:11Z"));
}

/// The thread list that T9 captured while the agent waited on a background
/// `sleep 45`. T3 froze `updatedAt` for those 40 s, so only the status and
/// the pending task show the work.
#[test]
fn captured_waiting_thread_list_reads_busy() {
    let p = parse_probe(&fixture("thread-list-waiting.json")).unwrap();
    assert!(p.busy);
    assert_eq!(p.latest_activity, parse_rfc3339("2026-12-01T03:56:23Z"));
}

/// The thread list that T9 captured after the thread completed.
#[test]
fn captured_done_thread_list_reads_idle_with_its_end_time() {
    let p = parse_probe(&fixture("thread-list-done.json")).unwrap();
    assert_eq!(
        p,
        Probe {
            busy: false,
            threads: 1,
            latest_activity: parse_rfc3339("2026-12-01T03:57:04Z"),
            earliest_activity: parse_rfc3339("2026-12-01T03:56:10Z"),
        }
    );
}

#[test]
fn run_between_ticks_counts_as_activity() {
    // A short run started and ended between two ticks: the entry never saw
    // a busy probe, but the thread is there with its end time.
    let fresh = || entry("bx_aaaa0001", NOW - 5 * MIN, None, false);
    assert_eq!(
        one_probe(fresh(), Some(idle_thread(NOW - 2 * MIN))),
        Action::MarkActive { at: NOW - 2 * MIN }
    );
    assert_eq!(
        one_probe(fresh(), Some(idle_thread(NOW - (IDLE + 1) * MIN))),
        reap("idle"),
        "an old run reaps after one idle window, not three"
    );
}

#[test]
fn thread_activity_never_moves_the_idle_clock_back() {
    let e = entry("bx_aaaa0001", NOW - 20 * MIN, Some(NOW - MIN), true);
    assert_eq!(
        one_probe(e.clone(), Some(idle_thread(NOW - 9 * MIN))),
        Action::Keep
    );
    let newer = one_probe(e, Some(idle_thread(NOW - 30)));
    assert_eq!(newer, Action::MarkActive { at: NOW - 30 });
}

#[test]
fn thread_time_in_the_future_counts_as_now() {
    let e = entry("bx_aaaa0001", NOW - 5 * MIN, None, false);
    let skewed = one_probe(e, Some(idle_thread(NOW + 3600)));
    assert_eq!(skewed, Action::MarkActive { at: NOW });
}

#[test]
fn idle_thread_without_a_time_keeps() {
    let e = entry("bx_aaaa0001", NOW - (3 * IDLE + 1) * MIN, None, false);
    let blind = Probe {
        busy: false,
        threads: 1,
        latest_activity: None,
        earliest_activity: None,
    };
    assert_eq!(one_probe(e, Some(blind)), Action::Keep);
}

/// The empty thread list that T9 captured from a real sandbox.
#[test]
fn captured_empty_thread_list_reads_idle() {
    let p = parse_probe(&fixture("thread-list-empty.json")).unwrap();
    assert_eq!(p, Probe::default());
}

#[test]
fn project_path_and_command_quote_the_path() {
    assert_eq!(
        project_path("octo-user/sample-repo").as_deref(),
        Some("/home/user/work/sample-repo")
    );
    assert_eq!(project_path("nope"), None);
    assert_eq!(project_path("a/"), None);
    assert_eq!(
        probe_command("/home/user/work/it's"),
        r"~/.local/bin/t3 thread list --json --project '/home/user/work/it'\''s'"
    );
}

#[test]
fn probe_treats_exec_failures_as_errors() {
    let log = Log::default();
    let id = "bx_aaaa0001";
    let path = "/home/user/work/sample-repo";
    let busy = FakeBoat::new(&log).with_exec(id, r#"[{"status":"running"}]"#);
    assert!(probe_threads(&busy, id, path).unwrap().busy);
    let req = busy.exec_requests.lock().unwrap()[0].clone();
    assert_eq!(req.timeout_seconds, 30);
    assert!(
        req.command
            .ends_with("--project '/home/user/work/sample-repo'")
    );

    let failed = ExecResult {
        exit_code: Some(1),
        stderr: "boom".into(),
        ..ExecResult::default()
    };
    let timed_out = ExecResult {
        exit_code: None,
        timed_out: true,
        ..ExecResult::default()
    };
    for reply in [failed, timed_out] {
        let boat = FakeBoat::new(&log).with_exec_result(id, reply);
        assert!(probe_threads(&boat, id, path).is_err());
    }
    assert!(probe_threads(&FakeBoat::new(&log), id, path).is_err());
}
