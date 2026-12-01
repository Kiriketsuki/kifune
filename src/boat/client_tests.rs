//! `HttpBoat` request and reply tests over the fake transport.

use std::collections::BTreeMap;

use super::account::Block;
use super::test_fake::*;
use super::{BoatApi, ExecRequest};
use crate::error::Error;

#[test]
fn get_parses_fixture_and_sends_auth() {
    let (fake, boat) = Fake::with(vec![reply(200, fixture!("get-ready.json"))]);
    let sb = boat.get(ID).unwrap();
    assert_eq!(sb.id, ID);
    assert_eq!(sb.state, "idle");
    assert_eq!(sb.labels.get("kifune").map(String::as_str), Some("1"));
    assert_eq!(sb.subdomain.as_deref(), Some("box-node-0000000000000001"));
    fake.req(0, |r| {
        assert_eq!(r.method, "GET");
        assert_eq!(r.url, format!("{BASE}/sandboxes/{ID}"));
        let auth = format!("Bearer {FAKE_KEY}");
        assert_eq!(r.header("authorization"), Some(auth.as_str()));
        assert!(r.body.is_none());
    });
}

#[test]
fn exec_parses_every_exec_fixture() {
    let fixtures = [
        fixture!("exec-clone-token.json"),
        fixture!("exec-clone.json"),
        fixture!("exec-install-t3.json"),
        fixture!("exec-probe.json"),
        fixture!("exec-project-add.json"),
        fixture!("exec-serve-wait.json"),
        fixture!("exec-thread-list.json"),
    ];
    for text in fixtures {
        let (_, boat) = Fake::with(vec![reply(200, text)]);
        let out = boat.exec(ID, &exec_req(60)).unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.timed_out);
        assert!(!out.stdout.is_empty());
        assert_eq!(out.process_id, None);
    }
}

#[test]
fn exec_sends_body_and_reads_output() {
    let (fake, boat) = Fake::with(vec![reply(200, fixture!("exec-probe.json"))]);
    let req = ExecRequest {
        cwd: Some("work".into()),
        env: BTreeMap::from([("A".to_string(), "b".to_string())]),
        ..exec_req(120)
    };
    let out = boat.exec(ID, &req).unwrap();
    assert!(out.stdout.contains("Ubuntu 24.04"));
    assert_eq!(
        fake.req(0, |r| r.url.clone()),
        format!("{BASE}/sandboxes/{ID}/commands")
    );
    let body = fake.body(0);
    assert_eq!(body["command"], "true");
    assert_eq!(body["timeoutSeconds"], 120);
    assert_eq!(body["detached"], false);
    assert_eq!(body["cwd"], "work");
    assert_eq!(body["env"]["A"], "b");
}

#[test]
fn exec_detached_reads_process_id() {
    let started = r#"{"ok":true,"type":"command.started","success":true,"processId":42,
"pid":1234,"command":"t3 serve","startedAt":"2026-12-01T03:18:00Z"}"#;
    let (fake, boat) = Fake::with(vec![reply(200, started)]);
    let req = ExecRequest {
        detached: true,
        ..exec_req(10)
    };
    let out = boat.exec(ID, &req).unwrap();
    assert_eq!(out.process_id, Some(42));
    assert_eq!(out.exit_code, None);
    assert_eq!(fake.body(0)["detached"], true);
}

#[test]
fn exec_timeout_zero_is_omitted_and_over_600_is_refused() {
    let (fake, boat) = Fake::with(vec![reply(200, fixture!("exec-clone.json"))]);
    boat.exec(ID, &exec_req(0)).unwrap();
    assert!(fake.body(0).get("timeoutSeconds").is_none());
    let err = boat.exec(ID, &exec_req(601)).unwrap_err();
    assert!(matches!(err, Error::Usage(_)));
    assert_eq!(fake.count(), 1);
}

#[test]
fn host_parses_public_and_private_fixtures() {
    let (fake, boat) = Fake::with(vec![
        reply(200, fixture!("host-public.json")),
        reply(200, fixture!("host-private.json")),
    ]);
    let public = boat.host(ID, 3773, true, true).unwrap();
    assert!(!public.is_protected);
    assert_eq!(
        public.url,
        "https://box-node-0000000000000001-3773.on.boat.dev"
    );
    let private = boat.host(ID, 3773, false, true).unwrap();
    assert!(private.is_protected);
    assert!(private.url.contains("?_token="));
    let body = fake.body(0);
    assert_eq!(body["port"], 3773);
    assert_eq!(body["public"], true);
    assert_eq!(body["localhost"], true);
}

#[test]
fn write_file_puts_utf8_content() {
    let (fake, boat) = Fake::with(vec![reply(200, fixture!("put-settings.json"))]);
    let content = r#"{"linkedEnvironmentsEnabled": true}"#;
    boat.write_file(ID, ".t3/userdata/settings.json", content)
        .unwrap();
    fake.req(0, |r| {
        assert_eq!(r.method, "PUT");
        assert_eq!(r.url, format!("{BASE}/sandboxes/{ID}/files"));
        assert_eq!(r.header("content-type"), Some("application/json"));
    });
    let body = fake.body(0);
    assert_eq!(body["encoding"], "utf8");
    assert_eq!(body["content"], content);
}

#[test]
fn delete_sends_confirm_header() {
    let (fake, boat) = Fake::with(vec![reply(202, fixture!("delete.json"))]);
    boat.delete(ID).unwrap();
    fake.req(0, |r| {
        assert_eq!(r.method, "DELETE");
        assert_eq!(r.header("X-Ascii-Confirm-Delete"), Some(ID));
    });
}

#[test]
fn delete_treats_404_as_gone() {
    let (_, boat) = Fake::with(vec![reply(404, &boat_error(404, "not_found", ""))]);
    boat.delete(ID).unwrap();
}

#[test]
fn list_follows_two_pages() {
    let page1 = r#"{"ok":true,"type":"sandbox.list","sandboxes":[{"id":"bx_aaaaaaaa","state":"idle"}],
"pageInfo":{"nextCursor":"c/2","hasMore":true,"limit":200}}"#;
    let page2 = r#"{"ok":true,"type":"sandbox.list","sandboxes":[{"id":"bx_bbbbbbbb","state":"running",
"cost":{"dollars":0.1}}],"pageInfo":{"nextCursor":null,"hasMore":false,"limit":200}}"#;
    let (fake, boat) = Fake::with(vec![reply(200, page1), reply(200, page2)]);
    let all = boat.list_labelled("kifune=1").unwrap();
    let ids: Vec<&str> = all.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["bx_aaaaaaaa", "bx_bbbbbbbb"]);
    assert!(all[1].cost.is_some());
    let first = format!("{BASE}/sandboxes?label=kifune%3D1&limit=200&include=cost");
    assert_eq!(fake.req(0, |r| r.url.clone()), first);
    assert_eq!(
        fake.req(1, |r| r.url.clone()),
        format!("{first}&cursor=c%2F2")
    );
}

#[test]
fn list_without_page_info_is_one_page() {
    let only = r#"{"ok":true,"type":"sandbox.list","sandboxes":[]}"#;
    let (fake, boat) = Fake::with(vec![reply(200, only)]);
    assert!(boat.list_labelled("kifune=1").unwrap().is_empty());
    assert_eq!(fake.count(), 1);
}

#[test]
fn bad_id_is_refused_before_any_request() {
    let (fake, boat) = Fake::with(vec![]);
    for id in ["../x", "bx_example1/../..", "bx_EXAMPLE1", ""] {
        assert!(matches!(boat.get(id), Err(Error::Usage(_))));
        assert!(matches!(boat.delete(id), Err(Error::Usage(_))));
        assert!(matches!(boat.exec(id, &exec_req(1)), Err(Error::Usage(_))));
    }
    assert_eq!(fake.count(), 0);
}

#[test]
fn usage_sends_one_short_get_and_reads_dollars() {
    let body = r#"{"ok":true,"type":"sandbox.usage","seconds":108,"dollars":0.00108}"#;
    let (fake, boat) = Fake::with(vec![reply(200, body)]);
    let usage = boat.usage(ID).unwrap().unwrap();
    assert_eq!(usage["dollars"], 0.00108);
    fake.req(0, |r| {
        assert_eq!(r.method, "GET");
        assert_eq!(r.url, format!("{BASE}/sandboxes/{ID}/usage"));
        assert_eq!(r.timeout, Some(super::client::USAGE_TIMEOUT));
    });
}

#[test]
fn usage_never_retries() {
    let (fake, boat) = Fake::with(vec![
        reply(503, r#"{"error":{"code":"busy","message":"x"}}"#),
        reply(200, "{}"),
    ]);
    assert!(boat.usage(ID).is_err());
    assert_eq!(fake.count(), 1, "a stats read must not delay the delete");
    assert!(fake.sleeps().is_empty());
}

#[test]
fn listed_with_cost_reads_one_page_once_with_a_short_timeout() {
    let page = format!(
        r#"{{"sandboxes":[{{"id":"{ID}","state":"idle","cost":{{"dollars":0.5}}}}],"pageInfo":{{"hasNextPage":true,"endCursor":"c2"}}}}"#
    );
    let (fake, boat) = Fake::with(vec![reply(200, &page), reply(200, "{}")]);
    let found = boat.listed_with_cost(ID).unwrap().unwrap();
    assert_eq!(found.cost, Some(serde_json::json!({"dollars": 0.5})));
    assert_eq!(fake.count(), 1, "one page, even with a next page");
    fake.req(0, |r| {
        assert!(r.url.contains("include=cost"), "{}", r.url);
        assert_eq!(r.timeout, Some(super::client::LIST_COST_TIMEOUT));
    });
}

#[test]
fn listed_with_cost_never_retries() {
    let (fake, boat) = Fake::with(vec![
        reply(503, r#"{"error":{"code":"busy","message":"x"}}"#),
        reply(200, "{}"),
    ]);
    assert!(boat.listed_with_cost(ID).is_err());
    assert_eq!(fake.count(), 1);
    assert!(fake.sleeps().is_empty());
}

#[test]
fn the_two_cost_reads_fit_the_delete_budget() {
    let total = super::client::USAGE_TIMEOUT + super::client::LIST_COST_TIMEOUT;
    assert!(total <= std::time::Duration::from_secs(5), "{total:?}");
}

#[test]
fn limits_reads_the_plan_once_with_a_short_timeout() {
    let (fake, boat) = Fake::with(vec![reply(200, fixture!("limits.json")), reply(200, "{}")]);
    let l = boat.limits().unwrap().unwrap();
    assert_eq!(l.sandbox_plan_key.as_deref(), Some("box_20"));
    assert_eq!(l.last_24h_usage_seconds, Some(14_475));
    assert_eq!(l.subscription_remaining_seconds, Some(1_971_121));
    let inc = l.plan_included.as_ref().unwrap();
    assert_eq!(inc.period_end.as_deref(), Some("2026-12-26T07:20:16.000Z"));
    assert_eq!(
        l.starts.as_ref().unwrap().day.as_ref().unwrap().used,
        Some(21)
    );
    assert_eq!(l.wallet.as_ref().unwrap().balance_dollars, Some(12.5));
    assert_eq!(l.keep_going.as_ref().unwrap().enabled, Some(true));
    assert_eq!(l.block(), None);
    assert_eq!(fake.count(), 1);
    fake.req(0, |r| {
        assert_eq!(r.method, "GET");
        assert_eq!(r.url, format!("{BASE}/limits"));
        assert_eq!(r.timeout, Some(super::LIMITS_TIMEOUT));
    });
}

#[test]
fn limits_reports_a_billing_block() {
    let (_, boat) = Fake::with(vec![reply(200, fixture!("limits-blocked.json"))]);
    let l = boat.limits().unwrap().unwrap();
    assert_eq!(
        l.block(),
        Some(Block::Billing {
            reason: "subscription_required".into()
        })
    );
    assert_eq!(l.plan_included, None);
    let only_flag = super::Limits {
        can_start: Some(false),
        ..super::Limits::default()
    };
    assert_eq!(
        only_flag.block(),
        Some(Block::Other {
            reason: "canStart is false".into()
        })
    );
}

#[test]
fn limits_never_retries() {
    let (fake, boat) = Fake::with(vec![
        reply(503, r#"{"error":{"code":"busy","message":"x"}}"#),
        reply(200, "{}"),
    ]);
    assert!(boat.limits().is_err());
    assert_eq!(fake.count(), 1);
    assert!(fake.sleeps().is_empty());
}

#[test]
fn me_reads_the_login() {
    let (fake, boat) = Fake::with(vec![reply(200, fixture!("me.json"))]);
    let me = boat.me().unwrap().unwrap();
    assert_eq!(me.login.as_deref(), Some("octo-user"));
    assert_eq!(me.name(), Some("octo-user"));
    fake.req(0, |r| {
        assert_eq!(r.url, format!("{BASE}/me"));
        assert_eq!(r.timeout, Some(super::ME_TIMEOUT));
    });
}

#[test]
fn a_scoped_key_without_account_read_gets_a_boat_error() {
    let (_, boat) = Fake::with(vec![reply(403, &boat_error(403, "forbidden", ""))]);
    let err = boat.limits().unwrap_err();
    assert!(matches!(err, Error::Boat { status: 403, .. }), "{err}");
}

#[test]
fn the_plan_reads_fit_the_stats_budget() {
    let total = super::LIMITS_TIMEOUT + super::ME_TIMEOUT;
    assert!(total <= std::time::Duration::from_secs(5), "{total:?}");
}
