//! One whole `--json` report with clashing peer names: no full host name
//! may reach it, in the peer list, the machine rows or the notes.

use std::time::{Duration, UNIX_EPOCH};

use kifune::commands::stats::merge;
use kifune::commands::stats::peers::{self, Fetch, PeerSource};
use kifune::commands::stats::settings::StatsConfig;
use kifune::events;
use kifune::stats::calendar::parse_date;
use kifune::stats::peers::NoteCode;
use kifune::stats::{self, Clock, Filter, Report};

fn down(install: &str, id: &str, at: u64, cost: u64) -> String {
    format!(
        r#"{{"v":1,"install_id":"{install}","at":{at},"tz_offset_min":480,"kind":"down","sandbox_id":"{id}","repo":"octo-user/app","reason":"user","cost_micros":{cost},"cost_source":"usage","lifetime_secs":60,"idle_secs":5}}"#
    )
}

/// Answers each listed peer with its export text. Any other peer fails.
struct Table(Vec<(&'static str, String)>);

impl PeerSource for Table {
    fn fetch(&self, peer: &str) -> Fetch {
        self.0
            .iter()
            .find(|(p, _)| *p == peer)
            .map_or(Fetch::Failed(NoteCode::SshFailed), |(_, t)| {
                Fetch::Lines(t.clone())
            })
    }
}

#[test]
fn a_whole_json_report_with_clashing_peers_holds_no_full_host() {
    // Noon at UTC+8 on 2026-11-16.
    let at = u64::try_from(parse_date("2026-11-16").unwrap() * 86_400 + 4 * 3_600).unwrap();
    let dir = std::env::temp_dir().join(format!("kifune-json-peers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = Table(vec![
        ("box.one.ts.net", down("bbbbbbbbbbbbbbbb", "bx_2", at, 200)),
        ("box.two.ts.net", down("cccccccccccccccc", "bx_3", at, 300)),
        ("laptop.ts.net", down("dddddddddddddddd", "bx_4", at, 400)),
    ]);
    let list: Vec<String> = [
        "box.one.ts.net",
        "box.two.ts.net",
        "laptop.ts.net",
        "dead.ts.net",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let now = UNIX_EPOCH + Duration::from_secs(at + 60);
    let reads = peers::gather(&list, &src, &dir, now, false, "laptop");
    let local = events::parse(&down("aaaaaaaaaaaaaaaa", "bx_1", at, 100));
    let (all, ctx, statuses) = merge(&local, reads, &StatsConfig::default(), "laptop", true);
    let clock = Clock {
        now: at + 60,
        tz_offset_min: 480,
    };
    let r = Report {
        peers: statuses,
        ..stats::compute_with(&all, &Filter::default(), clock, &ctx)
    };
    let json = serde_json::to_string_pretty(&r).unwrap();
    assert!(!json.contains("ts.net"), "{json}");
    let machines: Vec<&str> = r.money.by_machine.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(machines, ["laptop-2", "box-2", "box-1", "laptop"]);
    let names: Vec<&str> = r.peers.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["box-1", "box-2", "laptop-2", "dead"]);
    assert!(json.contains("\"ssh_failed\""), "{json}");
    let _ = std::fs::remove_dir_all(&dir);
}
