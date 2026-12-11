//! `bootstrap::down` and `commands::down::run_with` against the fakes.

mod bootstrap_support;

use bootstrap_support::*;
use kifune::Error;
use kifune::bootstrap;
use kifune::commands::down;
use kifune::state::{self, Entry};

const WHY: bootstrap::Why = bootstrap::Why {
    reason: bootstrap::DownReason::User,
    install_id: "0123456789abcdef",
    outcome: None,
};

fn track(tmp: &TempStore, id: &str, env_id: Option<&str>) {
    let entry = Entry {
        sandbox_id: id.into(),
        environment_id: env_id.map(str::to_string),
        repo: "octo-user/sample-repo".into(),
        url: None,
        created_at: 1,
        last_busy_at: None,
        ever_busy: false,
        first_busy_at: None,
        ..Default::default()
    };
    tmp.store.update(|s| state::with_entry(&s, entry)).unwrap();
}

fn ids(tmp: &TempStore) -> Vec<String> {
    let st = tmp.store.load().unwrap();
    st.sandboxes.into_iter().map(|e| e.sandbox_id).collect()
}

#[test]
fn down_unlinks_then_deletes_then_forgets() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, Some(ENV_ID));
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    let log = ev.lock().unwrap().clone();
    assert_eq!(
        log,
        [format!("t3.unlink:{ENV_ID}"), "boat.delete".to_string()]
    );
    assert!(ids(&tmp).is_empty());
}

#[test]
fn down_twice_is_ok() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, Some(ENV_ID));
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap();
    let unlinks = ev
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.starts_with("t3.unlink"))
        .count();
    assert_eq!(unlinks, 1, "the second run has no environment to unlink");
}

#[test]
fn down_of_an_untracked_id_still_deletes() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    bootstrap::down(&boat, &t3, &tmp.store, "bx_orphan01", &WHY).unwrap();
    assert!(matches!(&boat.calls()[..], [Call::Delete(id)] if id == "bx_orphan01"));
}

#[test]
fn failed_unlink_still_deletes_and_keeps_the_entry() {
    let ev = events();
    let mut t3 = FakeT3::new(&ev);
    t3.unlink_error = Some("t3 is gone".into());
    let (boat, tmp) = (FakeBoat::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, Some(ENV_ID));
    let err = bootstrap::down(&boat, &t3, &tmp.store, SANDBOX_ID, &WHY).unwrap_err();
    assert!(err.to_string().contains("t3 is gone"), "{err}");
    assert_eq!(
        ev.lock().unwrap().last().map(String::as_str),
        Some("boat.delete")
    );
    assert_eq!(ids(&tmp), [SANDBOX_ID]);
}

#[test]
fn hostile_id_is_refused_before_any_call() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    for id in ["", "bx_../../x", "bx_1234567;", "all"] {
        let err = bootstrap::down(&boat, &t3, &tmp.store, id, &WHY).unwrap_err();
        assert!(matches!(err, Error::Usage(_)), "{id:?}: {err}");
    }
    assert!(boat.calls().is_empty());
}

fn mine(id: &str) -> (String, Option<String>) {
    (id.into(), Some(INSTALL_ID.into()))
}

#[test]
fn down_all_covers_state_and_labelled_orphans() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, "bx_tracked1", Some(ENV_ID));
    *boat.labelled.lock().unwrap() = vec![mine("bx_tracked1"), mine("bx_orphan02")];
    assert_eq!(
        down::run_with(&boat, &t3, &tmp.store, INSTALL_ID, "all", None).unwrap(),
        0
    );
    let mut deleted: Vec<String> = boat
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Delete(id) => Some(id),
            _ => None,
        })
        .collect();
    deleted.sort();
    assert_eq!(deleted, ["bx_orphan02", "bx_tracked1"]);
    assert!(ids(&tmp).is_empty());
}

#[test]
fn down_all_reports_a_failure_with_exit_one() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, SANDBOX_ID, None);
    boat.fail("delete");
    assert_eq!(
        down::run_with(&boat, &t3, &tmp.store, INSTALL_ID, "all", None).unwrap(),
        1
    );
    assert_eq!(ids(&tmp), [SANDBOX_ID]);
}

#[test]
fn down_all_leaves_other_installs_and_legacy_sandboxes() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    *boat.labelled.lock().unwrap() = vec![
        mine("bx_orphan02"),
        ("bx_theirs01".into(), Some("fedcba9876543210".into())),
        ("bx_legacy01".into(), None),
    ];
    assert_eq!(
        down::run_with(&boat, &t3, &tmp.store, INSTALL_ID, "all", None).unwrap(),
        0
    );
    let deleted: Vec<String> = boat
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Delete(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(deleted, ["bx_orphan02"]);
}

#[test]
fn down_all_with_no_install_id_deletes_only_tracked() {
    let ev = events();
    let (boat, t3, tmp) = (FakeBoat::new(&ev), FakeT3::new(&ev), TempStore::new());
    track(&tmp, "bx_tracked1", None);
    *boat.labelled.lock().unwrap() = vec![
        ("bx_legacy01".into(), None),
        ("bx_blank001".into(), Some(String::new())),
    ];
    assert_eq!(
        down::run_with(&boat, &t3, &tmp.store, "", "all", None).unwrap(),
        0
    );
    let deleted: Vec<String> = boat
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::Delete(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(deleted, ["bx_tracked1"]);
}

#[test]
fn exec_returns_the_remote_exit_code_and_refuses_bad_ids() {
    use kifune::commands::exec;
    let ev = events();
    let boat = FakeBoat::new(&ev);
    boat.on_exec("./...", failed(3, "out", "err"));
    let cmd = ["go".to_string(), "test".into(), "./...".into()];
    assert_eq!(exec::run_with(&boat, SANDBOX_ID, &cmd).unwrap(), 3);
    assert!(boat.exec_commands()[0].contains("./..."));
    let no_code = kifune::boat::ExecResult::default();
    boat.on_exec("true", no_code);
    assert_eq!(
        exec::run_with(&boat, SANDBOX_ID, &["true".into()]).unwrap(),
        1
    );
    boat.on_exec(
        "sleep",
        kifune::boat::ExecResult {
            timed_out: true,
            exit_code: Some(0),
            ..Default::default()
        },
    );
    assert_eq!(
        exec::run_with(&boat, SANDBOX_ID, &["sleep 1".into()]).unwrap(),
        124
    );
    let err = exec::run_with(&boat, "bx_;rm", &cmd).unwrap_err();
    assert!(matches!(err, Error::Usage(_)), "{err}");
}
