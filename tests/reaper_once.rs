//! One reaper pass against the fakes, through the real `bootstrap::down`.

#[path = "mcp_fakes/mod.rs"]
mod fakes;

use fakes::{FakeBoat, FakeT3, INSTALL_ID, Log, TempDir, calls, entry};
use kifune::commands::reap::{ReapDeps, reap_once};
use kifune::config::Config;
use kifune::reaper::parse_rfc3339;
use kifune::state::State;

const NOW_TEXT: &str = "2026-12-01T12:00:00Z";
const OLD: &str = "2026-12-01T11:30:00Z";
const MIN: u64 = 60;
const IDLE_LIST: &str = "[]";
const BUSY_LIST: &str = r#"[{"id":"t1","status":"running"}]"#;

fn now() -> u64 {
    parse_rfc3339(NOW_TEXT).unwrap()
}

fn seed(dir: &TempDir, entries: Vec<kifune::state::Entry>) {
    dir.store()
        .update(|_| State {
            sandboxes: entries,
            ..State::default()
        })
        .unwrap();
}

fn pass(boat: &FakeBoat, log: &Log, dir: &TempDir) -> kifune::Result<Vec<String>> {
    pass_as(INSTALL_ID, boat, log, dir)
}

/// Runs one pass as the install `install_id`.
fn pass_as(
    install_id: &str,
    boat: &FakeBoat,
    log: &Log,
    dir: &TempDir,
) -> kifune::Result<Vec<String>> {
    let t3 = FakeT3 { log: log.clone() };
    let store = dir.store();
    let cfg = Config {
        install_id: install_id.into(),
        ..Config::default()
    };
    let deps = ReapDeps {
        boat,
        t3: &t3,
        store: &store,
        cfg: &cfg,
        now: now(),
    };
    reap_once(&deps)
}

fn tracked(dir: &TempDir) -> Vec<String> {
    let st = dir.store().load().unwrap();
    st.sandboxes.into_iter().map(|e| e.sandbox_id).collect()
}

#[test]
fn idle_sandbox_is_unlinked_then_deleted_then_forgotten() {
    let (log, dir) = (Log::default(), TempDir::new("reap-idle"));
    let id = "bx_aaaa0001";
    seed(
        &dir,
        vec![entry(id, now() - 30 * MIN, Some(now() - 11 * MIN), true)],
    );
    let boat = FakeBoat::new(&log)
        .with_sandbox(id, OLD)
        .with_exec(id, IDLE_LIST);
    let done = pass(&boat, &log, &dir).unwrap();
    assert_eq!(done, vec![format!("reaped {id} (idle)")]);
    let order = calls(&log);
    let unlink = order.iter().position(|c| c == "t3.unlink env-bx_aaaa0001");
    let delete = order.iter().position(|c| c == "boat.delete bx_aaaa0001");
    assert!(unlink.unwrap() < delete.unwrap(), "{order:?}");
    assert!(tracked(&dir).is_empty());
}

#[test]
fn busy_sandbox_is_kept_and_last_busy_moves_to_now() {
    let (log, dir) = (Log::default(), TempDir::new("reap-busy"));
    let id = "bx_aaaa0001";
    seed(&dir, vec![entry(id, now() - 30 * MIN, None, false)]);
    let boat = FakeBoat::new(&log)
        .with_sandbox(id, OLD)
        .with_exec(id, BUSY_LIST);
    let done = pass(&boat, &log, &dir).unwrap();
    assert_eq!(done, vec![format!("busy {id}")]);
    let e = dir.store().load().unwrap().sandboxes[0].clone();
    assert_eq!(e.last_busy_at, Some(now()));
    assert!(e.ever_busy);
    assert!(!calls(&log).iter().any(|c| c.starts_with("boat.delete")));
}

#[test]
fn run_between_ticks_is_saved_then_reaped_after_one_idle_window() {
    let (log, dir) = (Log::default(), TempDir::new("reap-active"));
    let id = "bx_aaaa0001";
    seed(&dir, vec![entry(id, now() - 30 * MIN, None, false)]);
    let ended = |at: &str| format!(r#"[{{"status":"completed","updatedAt":"{at}"}}]"#);
    let recent = FakeBoat::new(&log)
        .with_sandbox(id, OLD)
        .with_exec(id, &ended("2026-12-01T11:58:00Z"));
    assert_eq!(
        pass(&recent, &log, &dir).unwrap(),
        vec![format!("active {id}")]
    );
    let e = dir.store().load().unwrap().sandboxes[0].clone();
    assert_eq!(e.last_busy_at, Some(now() - 2 * MIN));
    assert!(e.ever_busy);

    // A fresh entry whose only run ended 11 min ago reaps as idle.
    seed(&dir, vec![entry(id, now() - 30 * MIN, None, false)]);
    let stale = FakeBoat::new(&log)
        .with_sandbox(id, OLD)
        .with_exec(id, &ended("2026-12-01T11:49:00Z"));
    assert_eq!(
        pass(&stale, &log, &dir).unwrap(),
        vec![format!("reaped {id} (idle)")]
    );
}

#[test]
fn orphan_sandbox_is_deleted_after_the_grace_period() {
    let (log, dir) = (Log::default(), TempDir::new("reap-orphan"));
    let boat = FakeBoat::new(&log)
        .with_sandbox("bx_orphan01", OLD)
        .with_sandbox("bx_young001", "2026-12-01T11:58:00Z");
    let done = pass(&boat, &log, &dir).unwrap();
    assert_eq!(done, vec!["reaped bx_orphan01 (orphan)".to_string()]);
    let log_calls = calls(&log);
    assert!(log_calls.contains(&"boat.delete bx_orphan01".to_string()));
    assert!(!log_calls.contains(&"boat.delete bx_young001".to_string()));
    assert!(!log_calls.iter().any(|c| c.starts_with("t3.unlink")));
}

#[test]
fn untracked_sandboxes_of_other_installs_and_legacy_ones_are_left() {
    let (log, dir) = (Log::default(), TempDir::new("reap-foreign"));
    let boat = FakeBoat::new(&log)
        .with_install("bx_theirs01", OLD, Some("fedcba9876543210"))
        .with_install("bx_legacy01", OLD, None);
    let done = pass(&boat, &log, &dir).unwrap();
    assert!(done.is_empty(), "{done:?}");
    assert!(!calls(&log).iter().any(|c| c.starts_with("boat.delete")));
}

#[test]
fn an_empty_install_id_sweeps_no_untracked_sandbox() {
    let (log, dir) = (Log::default(), TempDir::new("reap-noid"));
    let boat = FakeBoat::new(&log)
        .with_install("bx_legacy01", OLD, None)
        .with_install("bx_blank001", OLD, Some(""));
    let done = pass_as("", &boat, &log, &dir).unwrap();
    assert!(done.is_empty(), "{done:?}");
    assert!(!calls(&log).iter().any(|c| c.starts_with("boat.delete")));
}

#[test]
fn tracked_sandbox_without_an_install_label_is_not_gone() {
    let (log, dir) = (Log::default(), TempDir::new("reap-oldtracked"));
    let id = "bx_aaaa0001";
    seed(&dir, vec![entry(id, now() - 30 * MIN, None, false)]);
    let boat = FakeBoat::new(&log)
        .with_install(id, OLD, None)
        .with_exec(id, BUSY_LIST);
    let done = pass(&boat, &log, &dir).unwrap();
    assert_eq!(done, vec![format!("busy {id}")]);
    assert_eq!(tracked(&dir), [id]);
}

#[test]
fn sandbox_gone_from_boat_is_unlinked_and_forgotten() {
    let (log, dir) = (Log::default(), TempDir::new("reap-gone"));
    let id = "bx_aaaa0001";
    seed(&dir, vec![entry(id, now() - 5 * MIN, None, false)]);
    let boat = FakeBoat::new(&log);
    let done = pass(&boat, &log, &dir).unwrap();
    assert_eq!(done, vec![format!("reaped {id} (gone)")]);
    assert!(calls(&log).contains(&"t3.unlink env-bx_aaaa0001".to_string()));
    assert!(tracked(&dir).is_empty());
}

#[test]
fn failed_probe_keeps_the_sandbox() {
    let (log, dir) = (Log::default(), TempDir::new("reap-probe"));
    let id = "bx_aaaa0001";
    seed(
        &dir,
        vec![entry(id, now() - 50 * MIN, Some(now() - 45 * MIN), true)],
    );
    let boat = FakeBoat::new(&log).with_sandbox(id, OLD);
    assert!(pass(&boat, &log, &dir).unwrap().is_empty());
    assert_eq!(tracked(&dir), vec![id.to_string()]);
}

#[test]
fn failed_boat_list_aborts_the_pass() {
    let (log, dir) = (Log::default(), TempDir::new("reap-list"));
    seed(
        &dir,
        vec![entry("bx_aaaa0001", now() - 50 * MIN, None, false)],
    );
    let boat = FakeBoat {
        fail_list: true,
        ..FakeBoat::new(&log)
    };
    assert!(pass(&boat, &log, &dir).is_err());
    assert_eq!(calls(&log), vec!["boat.list kifune=1".to_string()]);
    assert_eq!(tracked(&dir), vec!["bx_aaaa0001".to_string()]);
}

/// A failed reap line carries boat text, so it gets the clean step (#71).
#[test]
fn a_failed_reap_line_drops_invisible_characters_before_the_mask() {
    let (log, dir) = (Log::default(), TempDir::new("reap-clean"));
    seed(
        &dir,
        vec![entry("bx_aaaa0001", now() - 40 * MIN, None, false)],
    );
    let token = format!("ghp_{}", "a".repeat(36));
    let hidden = format!("{}\u{200B}{}", &token[..10], &token[10..]);
    let boat = FakeBoat {
        fail_delete: vec!["bx_aaaa0001".into()],
        delete_message: Some(format!("held by {hidden} \u{202E}end")),
        ..FakeBoat::new(&log)
    }
    .with_sandbox("bx_aaaa0001", OLD)
    .with_exec("bx_aaaa0001", IDLE_LIST);
    let done = pass(&boat, &log, &dir).unwrap();
    assert!(done[0].contains("held by *** end"), "{done:?}");
    assert!(!done[0].contains(&token[10..]), "{done:?}");
    assert!(!done[0].contains('\u{202E}'), "{done:?}");
}

#[test]
fn one_failed_teardown_does_not_stop_the_others() {
    let (log, dir) = (Log::default(), TempDir::new("reap-partial"));
    let old = now() - 40 * MIN;
    seed(
        &dir,
        vec![
            entry("bx_aaaa0001", old, None, false),
            entry("bx_bbbb0002", old, None, false),
        ],
    );
    let boat = FakeBoat {
        fail_delete: vec!["bx_aaaa0001".into()],
        ..FakeBoat::new(&log)
    }
    .with_sandbox("bx_aaaa0001", OLD)
    .with_sandbox("bx_bbbb0002", OLD)
    .with_exec("bx_aaaa0001", IDLE_LIST)
    .with_exec("bx_bbbb0002", IDLE_LIST);
    let done = pass(&boat, &log, &dir).unwrap();
    assert_eq!(done.len(), 2);
    assert!(
        done[0].starts_with("failed bx_aaaa0001 (never-used)"),
        "{done:?}"
    );
    assert_eq!(done[1], "reaped bx_bbbb0002 (never-used)");
    assert_eq!(tracked(&dir), vec!["bx_aaaa0001".to_string()]);
}

/// A `boat_exec` call that starts after the pass loaded state, and before
/// the teardown, keeps the sandbox. The pass reads state again first.
#[test]
fn exec_during_the_pass_keeps_a_never_used_sandbox() {
    let (log, dir) = (Log::default(), TempDir::new("reap-race"));
    let id = "bx_aaaa0001";
    let ready = kifune::state::Entry {
        ready_at: Some(now() - 20 * MIN),
        ..entry(id, now() - 30 * MIN, None, false)
    };
    seed(&dir, vec![ready.clone()]);
    // Without the exec, this entry reaps as never used.
    let probe_only = FakeBoat::new(&log)
        .with_sandbox(id, OLD)
        .with_exec(id, IDLE_LIST);
    let reaped = pass(&probe_only, &log, &dir).unwrap();
    assert_eq!(reaped, vec![format!("reaped {id} (never-used)")]);
    seed(&dir, vec![ready]);
    let store = dir.store();
    let log = Log::default();
    let boat = FakeBoat::new(&log)
        .with_sandbox(id, OLD)
        .with_exec(id, IDLE_LIST)
        .with_exec_hook(move || {
            store
                .update(|s| {
                    kifune::state::start_exec(
                        &s,
                        id,
                        now(),
                        &kifune::state::ExecHold::new(now() + 660),
                    )
                })
                .unwrap();
        });
    let done = pass(&boat, &log, &dir).unwrap();
    assert!(done.is_empty(), "{done:?}");
    assert!(!calls(&log).iter().any(|c| c.starts_with("boat.delete")));
    assert_eq!(tracked(&dir), vec![id.to_string()]);
}

/// A hold that appears during the pass keeps the sandbox, even when
/// `last_busy_at` does not move. The fresh read checks the holds too.
#[test]
fn a_hold_during_the_pass_keeps_the_sandbox_without_a_new_busy_time() {
    let (log, dir) = (Log::default(), TempDir::new("reap-hold"));
    let id = "bx_aaaa0001";
    let last = now() - 20 * MIN;
    seed(
        &dir,
        vec![kifune::state::Entry {
            ready_at: Some(now() - 30 * MIN),
            ..entry(id, now() - 30 * MIN, Some(last), false)
        }],
    );
    let store = dir.store();
    let boat = FakeBoat::new(&log)
        .with_sandbox(id, OLD)
        .with_exec(id, IDLE_LIST)
        .with_exec_hook(move || {
            let hold = kifune::state::ExecHold::new(now() + 600);
            store
                .update(|s| kifune::state::start_exec(&s, id, last, &hold))
                .unwrap();
        });
    let done = pass(&boat, &log, &dir).unwrap();
    assert!(done.is_empty(), "{done:?}");
    let e = dir.store().load().unwrap().sandboxes.remove(0);
    assert_eq!(e.last_busy_at, Some(last), "the busy time did not move");
    assert!(!calls(&log).iter().any(|c| c.starts_with("boat.delete")));
}
