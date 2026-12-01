//! Tests of the public boat API: `wait_ready` over a fake `BoatApi`, and one
//! live list call that runs only by hand with `cargo test -- --ignored live_`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use kifune::boat::{
    BoatApi, CreateSandbox, ExecRequest, ExecResult, HostedPort, HttpBoat, Sandbox, wait_ready,
};
use kifune::{Error, Result};

const ID: &str = "bx_example1";

/// Replays one scripted sandbox per `get`. The other methods are not used.
struct States(Mutex<VecDeque<Sandbox>>);

impl States {
    fn new(states: &[(&str, Option<&str>)]) -> Self {
        let list = states
            .iter()
            .map(|(state, error)| Sandbox {
                id: ID.to_string(),
                state: state.to_string(),
                error: error.map(|e| serde_json::Value::String(e.to_string())),
                ..Sandbox::default()
            })
            .collect();
        States(Mutex::new(list))
    }

    fn left(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl BoatApi for States {
    fn create(&self, _: &CreateSandbox) -> Result<Sandbox> {
        unreachable!()
    }
    fn get(&self, _: &str) -> Result<Sandbox> {
        let mut q = self.0.lock().unwrap();
        // The last state repeats, so a timeout test needs only one entry.
        if q.len() > 1 {
            Ok(q.pop_front().unwrap())
        } else {
            Ok(q.front().cloned().unwrap())
        }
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
}

fn run(api: &States, timeout: u64, poll: Duration) -> (Result<Sandbox>, Vec<Duration>) {
    let sleeps = RefCell::new(Vec::new());
    let out = wait_ready(api, ID, Duration::from_secs(timeout), poll, &|d| {
        sleeps.borrow_mut().push(d)
    });
    (out, sleeps.into_inner())
}

#[test]
fn wait_ready_returns_once_ready() {
    let api = States::new(&[("provisioning", None), ("cloning", None), ("idle", None)]);
    let (out, sleeps) = run(&api, 60, Duration::from_secs(2));
    assert_eq!(out.unwrap().state, "idle");
    assert_eq!(sleeps, vec![Duration::from_secs(2); 2]);
    assert_eq!(api.left(), 1);
}

#[test]
fn wait_ready_accepts_each_ready_state() {
    for state in ["ready", "idle", "running"] {
        let api = States::new(&[(state, None)]);
        assert_eq!(run(&api, 1, Duration::from_secs(1)).0.unwrap().state, state);
    }
}

#[test]
fn wait_ready_fails_on_error_state_with_text() {
    let api = States::new(&[("provisioning", None), ("error", Some("no machine"))]);
    let err = run(&api, 60, Duration::from_secs(1)).0.unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, Error::Step { .. }));
    assert!(text.contains("error"), "{text}");
    assert!(text.contains("no machine"), "{text}");
}

#[test]
fn wait_ready_fails_on_cancelled() {
    let api = States::new(&[("cancelled", None)]);
    let text = run(&api, 60, Duration::from_secs(1))
        .0
        .unwrap_err()
        .to_string();
    assert!(text.contains("cancelled"), "{text}");
}

#[test]
fn wait_ready_times_out_with_last_state() {
    let api = States::new(&[("provisioning", None)]);
    let (out, sleeps) = run(&api, 10, Duration::from_secs(3));
    let text = out.unwrap_err().to_string();
    assert!(text.contains("last state provisioning"), "{text}");
    assert_eq!(sleeps.len(), 4);
}

#[test]
fn wait_ready_zero_poll_still_ends() {
    let api = States::new(&[("provisioning", None)]);
    let (out, sleeps) = run(&api, 1, Duration::ZERO);
    assert!(out.is_err());
    assert!(sleeps.iter().all(|d| !d.is_zero()));
}

/// Reads the key from `BOAT_API_KEY`, else from `~/.kifune/api-key`.
fn live_key() -> String {
    if let Ok(key) = std::env::var("BOAT_API_KEY") {
        return key.trim().to_string();
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .expect("no home directory");
    let path = std::path::Path::new(&home).join(".kifune").join("api-key");
    std::fs::read_to_string(path)
        .expect("no boat key file")
        .trim()
        .to_string()
}

#[test]
#[ignore = "needs a real boat key and the network"]
fn live_list_kifune_sandboxes() {
    let boat = HttpBoat::new("https://boat.dev/api/v1".to_string(), live_key());
    let list = boat.list_labelled("kifune=1").expect("live list failed");
    for sb in &list {
        assert!(sb.id.starts_with("bx_"));
        assert_eq!(sb.labels.get("kifune").map(String::as_str), Some("1"));
    }
    eprintln!("live list: {} kifune sandboxes", list.len());
}
