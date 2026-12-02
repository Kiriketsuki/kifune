//! Drives `mcp::serve_with` with an in-memory reader and writer.

#[path = "mcp_fakes/mod.rs"]
mod fakes;

use std::io::{BufRead, Cursor, Read};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fakes::{FakeBoat, FakeT3, Log, TempDir, calls, entry};
use kifune::config::{Config, ExplicitOwner};
use kifune::github::GitHubToken;
use kifune::mcp::{Ctx, Options, serve_with};
use serde_json::{Value, json};

/// The sample owner and GitHub user for every test. The tests set both
/// fields, so they do not depend on the production defaults.
fn test_config() -> Config {
    Config {
        allowed_owners: vec!["octo-user".into()],
        github_user: "octo-user".into(),
        install_id: fakes::INSTALL_ID.into(),
        explicit_owners: vec![ExplicitOwner {
            owner: "example-org".into(),
            github_user: "example-user".into(),
        }],
        ..Config::default()
    }
}

const MODERN: &str = "2026-07-28";

/// Counts token reads, so a test can prove the guard ran first.
struct CountingGh(Log);

impl GitHubToken for CountingGh {
    fn token(&self, owner: &str) -> kifune::Result<String> {
        self.0.lock().unwrap().push(format!("gh.token {owner}"));
        Ok("tok".into())
    }
}

fn ctx(boat: FakeBoat, log: &Log, dir: &TempDir) -> Ctx {
    Ctx {
        boat: Box::new(boat),
        t3: Box::new(FakeT3 { log: log.clone() }),
        cfg: test_config(),
        store: dir.store(),
    }
}

fn opts(log: &Log, reap_every: Option<Duration>) -> Options {
    Options {
        gh: Box::new(CountingGh(log.clone())),
        reap_every,
    }
}

/// Sends `lines` and returns the replies. Every output line must parse as
/// exactly one JSON-RPC 2.0 message.
fn run(ctx: &Ctx, opts: &Options, lines: &[String]) -> Vec<Value> {
    let input = lines.join("\n") + "\n";
    let mut out = Vec::new();
    serve_with(Cursor::new(input), &mut out, ctx, opts).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.is_empty() || text.ends_with('\n'));
    text.lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"));
            assert_eq!(v["jsonrpc"], "2.0", "{l}");
            v
        })
        .collect()
}

fn session(boat: FakeBoat, log: &Log, lines: &[Value]) -> Vec<Value> {
    let dir = TempDir::new("mcp");
    let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
    run(&ctx(boat, log, &dir), &opts(log, None), &lines)
}

fn req(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn modern_meta(version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

fn call(id: u64, name: &str, args: Value) -> Value {
    req(id, "tools/call", json!({"name": name, "arguments": args}))
}

fn text_of(reply: &Value) -> String {
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn legacy_handshake_then_tool_list() {
    let log = Log::default();
    let init = req(
        1,
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
    );
    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let out = session(
        FakeBoat::new(&log),
        &log,
        &[init, note, req(2, "tools/list", json!({}))],
    );
    assert_eq!(out.len(), 2, "a notification gets no reply");
    let r = &out[0]["result"];
    assert_eq!(r["protocolVersion"], "2025-11-25");
    assert_eq!(r["capabilities"], json!({"tools": {}}));
    assert_eq!(r["serverInfo"]["name"], "kifune");
    assert_eq!(r["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
    let text = r["instructions"].as_str().unwrap();
    assert!(
        text.contains("boat_up") && text.contains("delegate_task"),
        "{text}"
    );
    // The test config keeps the default gh_signin false, so the text must
    // not claim a sign-in.
    assert!(
        text.contains(
            "For the owners above, gh stays signed out on the sandbox (gh_signin is false), \
             so agents there cannot push or open PRs."
        ),
        "{text}"
    );
    assert!(!text.contains("signed in as"), "{text}");
    assert!(
        text.contains(
            "work only when the user asks for them in the current request: example-org. \
             For them, pass explicit_reason"
        ),
        "{text}"
    );
    assert!(!text.contains("  "), "no padded spaces: {text}");
    check_tool_list(&out[1]["result"]["tools"]);
    assert!(calls(&log).is_empty());
}

/// The gh sentence of the instructions follows gh_signin.
#[test]
fn instructions_name_the_gh_sign_in_only_when_it_is_on() {
    let on = Config {
        gh_signin: true,
        ..test_config()
    };
    let text = kifune::mcp::protocol::gh_note(&on);
    assert_eq!(
        text,
        "For the owners above, gh and git on the sandbox are signed in as octo-user. \
         Agents there can commit, push, and open PRs."
    );
    let off = kifune::mcp::protocol::gh_note(&test_config());
    assert!(off.contains("gh stays signed out"), "{off}");
    assert!(!off.contains("signed in as"), "{off}");
}

fn check_tool_list(tools: &Value) {
    let names: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["boat_up", "boat_list", "boat_down", "boat_exec"]);
    for t in tools.as_array().unwrap() {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert!(t["description"].is_string());
    }
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["repo"]));
    let reason = &tools[0]["inputSchema"]["properties"]["explicit_reason"];
    assert_eq!(reason["type"], "string");
    let doc = reason["description"].as_str().unwrap();
    assert!(
        doc.contains("own words") && doc.contains("Never infer"),
        "{doc}"
    );
    let job = &tools[0]["inputSchema"]["properties"]["job"];
    assert_eq!(job["type"], "string");
    let size = &tools[0]["inputSchema"]["properties"]["sandbox_type"];
    assert_eq!(size["enum"], json!(kifune::config::SANDBOX_TYPES));
    let doc = size["description"].as_str().unwrap();
    assert!(doc.contains("max_sandbox_type"), "{doc}");
    let outcome = &tools[2]["inputSchema"]["properties"]["outcome"];
    assert_eq!(outcome["enum"], json!(["pass", "fail", "cancel"]));
    assert_eq!(tools[2]["inputSchema"]["required"], json!(["sandbox_id"]));
    let timeout = &tools[3]["inputSchema"]["properties"]["timeout_seconds"];
    assert_eq!(timeout["type"], "integer");
    assert_eq!(
        (timeout["minimum"].clone(), timeout["maximum"].clone()),
        (json!(1), json!(600))
    );
}

#[test]
fn initialize_answers_a_supported_legacy_version() {
    let log = Log::default();
    let old = req(1, "initialize", json!({"protocolVersion": "2024-11-05"}));
    let mid = req(2, "initialize", json!({"protocolVersion": "2025-06-18"}));
    let modern = req(3, "initialize", json!({"protocolVersion": MODERN}));
    let out = session(FakeBoat::new(&log), &log, &[old, mid, modern]);
    let versions: Vec<&Value> = out
        .iter()
        .map(|r| &r["result"]["protocolVersion"])
        .collect();
    assert_eq!(
        versions,
        [
            &json!("2025-11-25"),
            &json!("2025-06-18"),
            &json!("2025-11-25")
        ]
    );
}

#[test]
fn refused_repo_is_a_tool_error_with_zero_boat_calls() {
    let log = Log::default();
    let c = call(7, "boat_up", json!({"repo": "other-user/x"}));
    let out = session(FakeBoat::new(&log), &log, &[c]);
    assert_eq!(out[0]["id"], 7);
    assert_eq!(out[0]["result"]["isError"], true);
    let text = text_of(&out[0]);
    assert!(
        text.contains("refused") && text.contains("other-user"),
        "{text}"
    );
    assert!(text.contains("octo-user"), "{text}");
    assert!(calls(&log).is_empty(), "{:?}", calls(&log));
}

#[test]
fn explicit_owner_without_a_reason_is_a_tool_error_with_zero_calls() {
    let want = format!(
        "refused: {}",
        kifune::guard::explicit_refusal("example-org")
    );
    let cases = [
        json!({"repo": "example-org/x"}),
        json!({"repo": "example-org/x", "explicit_reason": null}),
        json!({"repo": "example-org/x", "explicit_reason": "   "}),
    ];
    for args in cases {
        let log = Log::default();
        let out = session(FakeBoat::new(&log), &log, &[call(8, "boat_up", args)]);
        assert_eq!(out[0]["result"]["isError"], true);
        assert_eq!(text_of(&out[0]), want);
        assert!(calls(&log).is_empty(), "{:?}", calls(&log));
    }
    let log = Log::default();
    let bad = json!({"repo": "example-org/x", "explicit_reason": 5});
    let out = session(FakeBoat::new(&log), &log, &[call(9, "boat_up", bad)]);
    assert_eq!(text_of(&out[0]), "explicit_reason must be a string");
    assert!(calls(&log).is_empty());
}

/// A reason alone is not enough: the model must ask the user to run
/// `kifune approve`, and no boat call happens first.
#[test]
fn explicit_owner_without_a_grant_is_a_tool_error_with_zero_calls() {
    let log = Log::default();
    let args = json!({"repo": "example-org/x", "explicit_reason": "please run the tests on boat"});
    let out = session(FakeBoat::new(&log), &log, &[call(8, "boat_up", args)]);
    assert_eq!(out[0]["result"]["isError"], true);
    let text = text_of(&out[0]);
    assert!(
        text.contains("Ask the user to run `kifune approve example-org/x`"),
        "{text}"
    );
    assert!(calls(&log).is_empty(), "{:?}", calls(&log));
}

#[test]
fn protocol_faults_get_json_rpc_errors() {
    let log = Log::default();
    let dir = TempDir::new("mcp-faults");
    let lines = [
        "{not json".to_string(),
        req(1, "nope/method", json!({})).to_string(),
        call(2, "boat_fly", json!({})).to_string(),
        req(3, "tools/call", json!({"arguments": {}})).to_string(),
        json!({"id": 4, "method": "ping"}).to_string(),
        "[1, 2]".to_string(),
        req(
            5,
            "tools/call",
            json!({"name": "boat_list", "arguments": [1]}),
        )
        .to_string(),
        json!({"jsonrpc": "2.0", "method": "nope/notification"}).to_string(),
        json!({"jsonrpc": "2.0", "id": 9, "result": {}}).to_string(),
    ];
    let out = run(
        &ctx(FakeBoat::new(&log), &log, &dir),
        &opts(&log, None),
        &lines,
    );
    let codes: Vec<(Value, Value)> = out
        .iter()
        .map(|r| (r["id"].clone(), r["error"]["code"].clone()))
        .collect();
    assert_eq!(
        codes,
        [
            (Value::Null, json!(-32700)),
            (json!(1), json!(-32601)),
            (json!(2), json!(-32602)),
            (json!(3), json!(-32602)),
            (json!(4), json!(-32600)),
            (Value::Null, json!(-32600)),
            (json!(5), json!(-32602)),
        ]
    );
}

#[test]
fn modern_request_with_unsupported_version_gets_32022() {
    let log = Log::default();
    let r = req(1, "tools/list", json!({"_meta": modern_meta("1900-01-01")}));
    let out = session(FakeBoat::new(&log), &log, &[r]);
    let err = &out[0]["error"];
    assert_eq!(err["code"], -32022);
    assert_eq!(err["data"]["requested"], "1900-01-01");
    let supported = err["data"]["supported"].as_array().unwrap();
    assert!(supported.contains(&json!(MODERN)));
    assert!(supported.contains(&json!("2025-11-25")));
}

#[test]
fn modern_requests_need_no_handshake() {
    let log = Log::default();
    let meta = modern_meta(MODERN);
    let no_caps = json!({"io.modelcontextprotocol/protocolVersion": MODERN});
    let lines = [
        req(1, "server/discover", json!({"_meta": meta})),
        req(2, "tools/list", json!({"_meta": meta})),
        req(3, "tools/list", json!({"_meta": no_caps})),
        req(4, "ping", json!({"_meta": meta})),
    ];
    let out = session(FakeBoat::new(&log), &log, &lines);
    let discover = &out[0]["result"];
    assert!(
        discover["supportedVersions"]
            .as_array()
            .unwrap()
            .contains(&json!(MODERN))
    );
    assert_eq!(discover["resultType"], "complete");
    assert_eq!(discover["cacheScope"], "private");
    assert_eq!(out[1]["result"]["cacheScope"], "public");
    for r in [discover, &out[1]["result"]] {
        assert!(r["ttlMs"].as_u64().is_some(), "{r}");
    }
    let info = &out[1]["result"]["_meta"]["io.modelcontextprotocol/serverInfo"];
    assert_eq!(info["name"], "kifune");
    check_tool_list(&out[1]["result"]["tools"]);
    assert_eq!(out[2]["error"]["code"], -32602);
    assert_eq!(out[3]["result"]["resultType"], "complete");
}

#[test]
fn list_exec_and_down_act_only_on_kifune_sandboxes() {
    let log = Log::default();
    let key = concat!("boat", "_leakedkeyvalue000000000000000000");
    let boat = FakeBoat::new(&log)
        .with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z")
        .with_exec("bx_aaaa0001", &format!("ok\nkey={key}\n"));
    let lines = [
        call(1, "boat_list", json!({})),
        call(
            2,
            "boat_exec",
            json!({"sandbox_id": "bx_zzzz9999", "command": "ls"}),
        ),
        call(
            3,
            "boat_exec",
            json!({"sandbox_id": "bx_aaaa0001", "command": "ls"}),
        ),
        call(
            4,
            "boat_exec",
            json!({"sandbox_id": "bx_aaaa0001", "command": "ls", "timeout_seconds": 0}),
        ),
        call(5, "boat_down", json!({"sandbox_id": "all"})),
    ];
    let out = session(boat, &log, &lines);
    let flags: Vec<&Value> = out.iter().map(|r| &r["result"]["isError"]).collect();
    assert_eq!(
        flags,
        [
            &json!(false),
            &json!(true),
            &json!(false),
            &json!(true),
            &json!(false)
        ]
    );
    assert!(text_of(&out[0]).contains("\"sandboxId\": \"bx_aaaa0001\""));
    let exec = text_of(&out[2]);
    assert!(exec.contains("ok") && !exec.contains(key), "{exec}");
    assert_eq!(
        calls(&log)
            .iter()
            .filter(|c| c.starts_with("boat.exec"))
            .count(),
        1
    );
    assert!(calls(&log).contains(&"boat.delete bx_aaaa0001".to_string()));
}

/// A `boat_exec` call counts as activity, so the reaper does not read an
/// exec-only sandbox as never used. It is not a T3 thread, so `ever_busy`
/// stays false.
#[test]
fn boat_exec_marks_the_sandbox_active() {
    let log = Log::default();
    let dir = TempDir::new("mcp-exec-active");
    dir.store()
        .update(|_| kifune::state::State {
            version: 1,
            sandboxes: vec![entry("bx_aaaa0001", 1_000, None, false)],
        })
        .unwrap();
    let before = kifune::reaper::now_secs();
    let during = std::sync::Arc::new(Mutex::new(None));
    let seen = during.clone();
    let store = dir.store();
    let boat = FakeBoat::new(&log)
        .with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z")
        .with_exec("bx_aaaa0001", "ok\n")
        .with_exec_hook(move || {
            *seen.lock().unwrap() = Some(store.load().unwrap().sandboxes[0].clone());
        });
    let lines = [call(
        1,
        "boat_exec",
        json!({"sandbox_id": "bx_aaaa0001", "command": "ls", "timeout_seconds": 300}),
    )
    .to_string()];
    let out = run(&ctx(boat, &log, &dir), &opts(&log, None), &lines);
    assert_eq!(out[0]["result"]["isError"], false);
    let mid = during.lock().unwrap().clone().expect("the exec ran");
    assert!(mid.last_busy_at.is_some_and(|t| t >= before), "{mid:?}");
    assert_eq!(mid.exec_holds.len(), 1, "the start mark adds a hold");
    let until = mid.exec_holds[0].until;
    assert!(
        until >= before + 300 && until <= before + 300 + 120,
        "{mid:?}"
    );
    let e = dir.store().load().unwrap().sandboxes.remove(0);
    assert!(e.last_busy_at.is_some_and(|t| t >= before), "{e:?}");
    assert!(e.exec_holds.is_empty(), "the end mark removes the hold");
    assert!(!e.ever_busy);
    assert_eq!((e.first_busy_at, e.last_thread_at), (None, None));
}

/// The instructions tell the agent to delete the sandbox when the job ends,
/// and name the short window for a sandbox that never gets used.
#[test]
fn instructions_ask_for_boat_down_when_the_task_ends() {
    let log = Log::default();
    let dir = TempDir::new("mcp-instructions");
    let text = kifune::mcp::protocol::instructions(&ctx(FakeBoat::new(&log), &log, &dir));
    assert!(
        text.contains("Call boat_down as soon as the delegated task ends"),
        "{text}"
    );
    assert!(text.contains("within 10 minutes of boat_up"), "{text}");
    assert!(!text.contains("Leave the sandbox"), "{text}");
}

/// The instructions name the default size and the cap, so the agent knows
/// which sizes it can pass.
#[test]
fn instructions_name_the_default_type_and_the_cap() {
    let log = Log::default();
    let dir = TempDir::new("mcp-instructions-type");
    let mut c = ctx(FakeBoat::new(&log), &log, &dir);
    c.cfg.sandbox_type = "small".into();
    c.cfg.max_sandbox_type = "default".into();
    let text = kifune::mcp::protocol::instructions(&c);
    assert!(
        text.contains("boat_up starts a small sandbox") && text.contains("at most default"),
        "{text}"
    );
}

#[test]
fn boat_down_logs_the_outcome_and_refuses_an_unknown_word() {
    let log = Log::default();
    let boat = FakeBoat::new(&log).with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z");
    let dir = TempDir::new("mcp-outcome");
    let lines: Vec<String> = [
        call(
            1,
            "boat_down",
            json!({"sandbox_id": "all", "outcome": "ok"}),
        ),
        call(
            2,
            "boat_down",
            json!({"sandbox_id": "all", "outcome": "fail"}),
        ),
    ]
    .iter()
    .map(Value::to_string)
    .collect();
    let out = run(&ctx(boat, &log, &dir), &opts(&log, None), &lines);
    assert_eq!(out[0]["result"]["isError"], true);
    assert!(text_of(&out[0]).contains("pass, fail or cancel"));
    assert_eq!(out[1]["result"]["isError"], false);
    let deletes = calls(&log)
        .iter()
        .filter(|c| c.starts_with("boat.delete"))
        .count();
    assert_eq!(deletes, 1, "the refused call deletes nothing");
    let store = dir.store();
    let lines = kifune::events::read(&kifune::events::path(&store)).unwrap();
    let outcomes: Vec<_> = lines
        .iter()
        .filter_map(|e| match &e.body {
            kifune::events::Body::Down(d) => Some(d.outcome),
            _ => None,
        })
        .collect();
    assert_eq!(outcomes, [Some(kifune::events::Outcome::Fail)]);
}

/// The `create` lines that the fake boat saw, such as `boat.create large`.
fn creates(log: &Log) -> Vec<String> {
    calls(log)
        .into_iter()
        .filter(|c| c.starts_with("boat.create"))
        .collect()
}

/// The `sandbox_type` of each `up` line in the stats log.
fn up_types(dir: &TempDir) -> Vec<String> {
    let lines = kifune::events::read(&kifune::events::path(&dir.store())).unwrap();
    lines
        .iter()
        .filter_map(|e| match &e.body {
            kifune::events::Body::Up(u) => Some(u.sandbox_type.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn boat_up_creates_the_requested_type_and_logs_it() {
    for (args, want) in [
        (json!({"repo": "octo-user/x"}), "default"),
        (
            json!({"repo": "octo-user/x", "sandbox_type": null}),
            "default",
        ),
        (
            json!({"repo": "octo-user/x", "sandbox_type": "large"}),
            "large",
        ),
        (
            json!({"repo": "octo-user/x", "sandbox_type": "small"}),
            "small",
        ),
    ] {
        let log = Log::default();
        let dir = TempDir::new("mcp-type");
        let lines = [call(1, "boat_up", args.clone()).to_string()];
        run(
            &ctx(FakeBoat::new(&log), &log, &dir),
            &opts(&log, None),
            &lines,
        );
        assert_eq!(creates(&log), [format!("boat.create {want}")], "{args}");
        assert_eq!(up_types(&dir), [want], "{args}");
    }
}

#[test]
fn boat_up_refuses_a_type_above_the_cap_before_any_call() {
    let log = Log::default();
    let args = json!({"repo": "octo-user/x", "sandbox_type": "xlarge"});
    let out = session(FakeBoat::new(&log), &log, &[call(1, "boat_up", args)]);
    assert_eq!(out[0]["result"]["isError"], true);
    let text = text_of(&out[0]);
    assert!(
        text.contains("\"xlarge\" is above max_sandbox_type \"large\""),
        "{text}"
    );
    assert!(calls(&log).is_empty(), "{:?}", calls(&log));
}

#[test]
fn boat_up_allows_xlarge_when_the_cap_allows_it() {
    let log = Log::default();
    let dir = TempDir::new("mcp-type-cap");
    let mut c = ctx(FakeBoat::new(&log), &log, &dir);
    c.cfg.max_sandbox_type = "xlarge".into();
    let args = json!({"repo": "octo-user/x", "sandbox_type": "xlarge"});
    run(
        &c,
        &opts(&log, None),
        &[call(1, "boat_up", args).to_string()],
    );
    assert_eq!(creates(&log), ["boat.create xlarge"]);
}

#[test]
fn boat_up_refuses_an_unknown_type_before_any_call() {
    for (bad, want) in [
        (json!("huge"), "small, default, large, xlarge"),
        (json!(""), "small, default, large, xlarge"),
        (json!(5), "sandbox_type must be a string"),
    ] {
        let log = Log::default();
        let args = json!({"repo": "octo-user/x", "sandbox_type": bad});
        let out = session(FakeBoat::new(&log), &log, &[call(1, "boat_up", args)]);
        assert_eq!(out[0]["result"]["isError"], true);
        let text = text_of(&out[0]);
        assert!(text.contains(want), "{bad}: {text}");
        assert!(calls(&log).is_empty(), "{:?}", calls(&log));
    }
}

#[test]
fn boat_up_refuses_a_job_that_is_not_a_string_before_any_call() {
    let log = Log::default();
    let args = json!({"repo": "octo-user/x", "job": 5});
    let out = session(FakeBoat::new(&log), &log, &[call(1, "boat_up", args)]);
    assert_eq!(out[0]["result"]["isError"], true);
    assert!(text_of(&out[0]).contains("job must be a string"));
    assert!(calls(&log).is_empty(), "{:?}", calls(&log));
}

#[test]
fn tools_leave_other_installs_and_show_legacy_in_the_list() {
    let log = Log::default();
    let old = "2026-12-01T11:00:00Z";
    let boat = FakeBoat::new(&log)
        .with_sandbox("bx_aaaa0001", old)
        .with_install("bx_theirs01", old, Some("fedcba9876543210"))
        .with_install("bx_legacy01", old, None);
    let lines = [
        call(1, "boat_list", json!({})),
        call(
            2,
            "boat_exec",
            json!({"sandbox_id": "bx_theirs01", "command": "ls"}),
        ),
        call(3, "boat_down", json!({"sandbox_id": "bx_theirs01"})),
        call(4, "boat_down", json!({"sandbox_id": "all"})),
    ];
    let out = session(boat, &log, &lines);
    let list = text_of(&out[0]);
    assert!(list.contains("bx_aaaa0001"), "{list}");
    assert!(!list.contains("bx_theirs01"), "{list}");
    let rows: Value = serde_json::from_str(&list).unwrap();
    let legacy = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["sandboxId"] == "bx_legacy01")
        .unwrap();
    assert_eq!(legacy["legacy"], true);
    assert_eq!(out[1]["result"]["isError"], true);
    assert_eq!(out[2]["result"]["isError"], true);
    assert_eq!(out[3]["result"]["isError"], false);
    let deletes: Vec<String> = calls(&log)
        .into_iter()
        .filter(|c| c.starts_with("boat.delete"))
        .collect();
    assert_eq!(deletes, ["boat.delete bx_aaaa0001"]);
}

/// A reader that waits before it reports EOF, so the reaper thread gets
/// time to tick.
struct SlowEof {
    wait: Duration,
    done: Mutex<bool>,
}

impl Read for SlowEof {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Ok(0)
    }
}

impl BufRead for SlowEof {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        let mut done = self.done.lock().unwrap();
        if !*done {
            std::thread::sleep(self.wait);
            *done = true;
        }
        Ok(&[])
    }

    fn consume(&mut self, _amt: usize) {}
}

#[test]
fn reaper_thread_ticks_and_stops_at_eof() {
    let log = Log::default();
    let dir = TempDir::new("mcp-reaper");
    let c = ctx(FakeBoat::new(&log), &log, &dir);
    let input = SlowEof {
        wait: Duration::from_millis(300),
        done: Mutex::new(false),
    };
    let start = Instant::now();
    serve_with(
        input,
        Vec::new(),
        &c,
        &opts(&log, Some(Duration::from_millis(20))),
    )
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(calls(&log).contains(&"boat.list kifune=1".to_string()));
}

#[test]
fn reaper_waits_one_interval_before_the_first_pass() {
    let log = Log::default();
    let dir = TempDir::new("mcp-reaper-wait");
    let c = ctx(FakeBoat::new(&log), &log, &dir);
    let start = Instant::now();
    let o = opts(&log, Some(Duration::from_secs(3600)));
    serve_with(Cursor::new(""), Vec::new(), &c, &o).unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "EOF stops the reaper"
    );
    assert!(calls(&log).is_empty());
}

/// One huge delete error must not cut the `boat_down` report. The report
/// stays valid JSON and names every id (#71).
#[test]
fn a_huge_down_error_keeps_the_report_whole() {
    let log = Log::default();
    let token = format!("ghp_{}", "a".repeat(36));
    let hidden = format!("{}\u{200B}{}", &token[..10], &token[10..]);
    let boat = FakeBoat {
        fail_delete: vec!["bx_aaaa0001".into()],
        delete_message: Some(format!("{hidden} \u{202E}{}", "word ".repeat(2000))),
        ..FakeBoat::new(&log)
    }
    .with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z")
    .with_sandbox("bx_bbbb0002", "2026-12-01T11:00:00Z");
    let out = session(
        boat,
        &log,
        &[call(1, "boat_down", json!({"sandbox_id": "all"}))],
    );
    assert_eq!(out[0]["result"]["isError"], true);
    let text = text_of(&out[0]);
    let report: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    let ids: Vec<&str> = report
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["sandboxId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["bx_aaaa0001", "bx_bbbb0002"]);
    let error = report[0]["error"].as_str().unwrap();
    assert!(error.starts_with("http error: *** word"), "{error}");
    assert!(!error.contains('\u{202E}'), "{error}");
    assert!(!text.contains(&token[10..]));
}

/// A failed exec returns its output as the error reply. That output must
/// keep its form, its length and its end.
#[test]
fn a_failed_exec_reply_keeps_its_whole_output() {
    let log = Log::default();
    let token = format!("ghp_{}", "a".repeat(36));
    let hidden = format!("{}\u{200B}{}", &token[..10], &token[10..]);
    let long = |tok: &str| format!("{}tok {tok}\nlast line", "line\n".repeat(2000));
    let boat = FakeBoat::new(&log).with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z");
    boat.exec_replies.lock().unwrap().insert(
        "bx_aaaa0001".into(),
        Ok(kifune::boat::ExecResult {
            exit_code: Some(1),
            stdout: long(&hidden),
            ..Default::default()
        }),
    );
    let out = session(
        boat,
        &log,
        &[call(
            1,
            "boat_exec",
            json!({"sandbox_id": "bx_aaaa0001", "command": "ls"}),
        )],
    );
    assert_eq!(out[0]["result"]["isError"], true);
    let text = text_of(&out[0]);
    let reply: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    assert_eq!(reply["stdout"], long("***"));
}

/// Sandbox output that quotes a pairing code as JSON must be masked
/// before kifune escapes it into the reply (#77).
#[test]
fn a_json_quoted_pairing_code_in_exec_output_is_masked() {
    let log = Log::default();
    let boat = FakeBoat::new(&log)
        .with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z")
        .with_exec(
            "bx_aaaa0001",
            "{\"pairing_code\": \"AB12CD34\"}\npairing_code=\"EF56GH78\"\n",
        );
    let out = session(
        boat,
        &log,
        &[call(
            1,
            "boat_exec",
            json!({"sandbox_id": "bx_aaaa0001", "command": "ls"}),
        )],
    );
    let text = text_of(&out[0]);
    assert!(!text.contains("AB12CD34"), "{text}");
    assert!(!text.contains("EF56GH78"), "{text}");
    let reply: Value = serde_json::from_str(&text).unwrap();
    assert!(
        reply["stdout"]
            .as_str()
            .unwrap()
            .contains("\"pairing_code\": \"***\""),
        "{text}"
    );
}

/// A marker followed by a line feed or a tab must not break the JSON
/// escape of the reply (#78 review).
#[test]
fn a_marker_before_a_line_feed_or_a_tab_keeps_the_reply_valid() {
    for (out_text, secret) in [
        ("pairing_code:\nAB12CD34\n", "AB12CD34"),
        ("pairing_code:\tEF56GH78\n", "EF56GH78"),
        ("GH_token=\nfoo\n", "foo"),
    ] {
        let log = Log::default();
        let boat = FakeBoat::new(&log)
            .with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z")
            .with_exec("bx_aaaa0001", out_text);
        let out = session(
            boat,
            &log,
            &[call(
                1,
                "boat_exec",
                json!({"sandbox_id": "bx_aaaa0001", "command": "ls"}),
            )],
        );
        let text = text_of(&out[0]);
        let reply: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
        let stdout = reply["stdout"].as_str().unwrap();
        assert!(!stdout.contains(secret), "{stdout:?}");
    }
}

/// An ANSI escape inside a token must not split it.
#[test]
fn an_escape_inside_a_token_in_exec_output_is_masked() {
    let log = Log::default();
    let token = format!("ghp_{}", "a".repeat(36));
    let split = format!("{}\u{1b}[0m{}\n", &token[..14], &token[14..]);
    let boat = FakeBoat::new(&log)
        .with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z")
        .with_exec("bx_aaaa0001", &split);
    let out = session(
        boat,
        &log,
        &[call(
            1,
            "boat_exec",
            json!({"sandbox_id": "bx_aaaa0001", "command": "ls"}),
        )],
    );
    let text = text_of(&out[0]);
    assert!(!text.contains(&token[14..]), "{text}");
    let reply: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(reply["stdout"], "***\n");
}

/// An error reply can hold boat text. An invisible character must not
/// hide a token from the mask, and a bidi mark must not reach the client
/// (#71).
#[test]
fn an_error_reply_drops_invisible_characters_before_the_mask() {
    let log = Log::default();
    let token = format!("ghp_{}", "a".repeat(36));
    let hidden = format!("{}\u{200B}{}", &token[..10], &token[10..]);
    let boat = FakeBoat::new(&log).with_sandbox("bx_aaaa0001", "2026-12-01T11:00:00Z");
    boat.exec_replies.lock().unwrap().insert(
        "bx_aaaa0001".into(),
        Err(format!("bad {hidden} \u{202E}end")),
    );
    let out = session(
        boat,
        &log,
        &[call(
            1,
            "boat_exec",
            json!({"sandbox_id": "bx_aaaa0001", "command": "ls"}),
        )],
    );
    assert_eq!(out[0]["result"]["isError"], true);
    let text = text_of(&out[0]);
    assert!(text.contains("bad *** end"), "{text}");
    assert!(!text.contains(&token[10..]), "{text}");
    assert!(!text.contains('\u{202E}'), "{text}");
}

/// A refused id is caller input. It must still pass the mask, because the
/// reply sink skips its own mask for `boat_exec`.
#[test]
fn a_refused_exec_id_is_masked() {
    let log = Log::default();
    let token = format!("ghp_{}", "a".repeat(36));
    let out = session(
        FakeBoat::new(&log),
        &log,
        &[call(
            1,
            "boat_exec",
            json!({"sandbox_id": token, "command": "ls"}),
        )],
    );
    assert_eq!(out[0]["result"]["isError"], true);
    let text = text_of(&out[0]);
    assert_eq!(text, "*** is not a kifune sandbox");
}
