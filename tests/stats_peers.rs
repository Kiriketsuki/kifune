//! Peers: the export, the merge, the cache and the notes for a peer that
//! is off or runs an older kifune. A fake `PeerSource` stands in for SSH,
//! so the tests run on every OS with no network.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use kifune::commands::stats::import::{self, Export};
use kifune::commands::stats::peers::{self, Fetch, PeerRead, PeerSource};
use kifune::commands::stats::settings::StatsConfig;
use kifune::commands::stats::{export, merge};
use kifune::events::{self, Body};
use kifune::stats::peers::{Note, NoteCode, PeerState, PeerStatus};

const LOCAL: &str = "aaaaaaaaaaaaaaaa";
const PEER: &str = "bbbbbbbbbbbbbbbb";
const NOW: u64 = 1_794_841_200;

pub fn down_line(install: &str, id: &str, at: u64) -> String {
    format!(
        r#"{{"v":1,"install_id":"{install}","at":{at},"tz_offset_min":0,"kind":"down","sandbox_id":"{id}","repo":"octo-user/app","reason":"user","cost_micros":100,"cost_source":"usage","lifetime_secs":60,"idle_secs":5}}"#
    )
}

const EXPLICIT: &str = r#"{"v":1,"install_id":"aaaaaaaaaaaaaaaa","at":5,"tz_offset_min":0,"kind":"explicit","repo":"example-org/secret","github_user":"example-user","reason":"the private words of a request"}"#;

/// Answers each peer from a fixed table and counts the calls.
struct Fake {
    answers: Vec<(&'static str, Fetch)>,
    calls: Mutex<u32>,
}

impl PeerSource for Fake {
    fn fetch(&self, peer: &str) -> Fetch {
        *self.calls.lock().unwrap() += 1;
        self.answers
            .iter()
            .find(|(p, _)| *p == peer)
            .map_or(Fetch::Failed(NoteCode::SshFailed), |(_, f)| f.clone())
    }
}

fn fake(answers: Vec<(&'static str, Fetch)>) -> Fake {
    Fake {
        answers,
        calls: Mutex::new(0),
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("kifune-peers-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn private(owners: &[&str]) -> StatsConfig {
    StatsConfig {
        explicit_owners: owners.iter().map(|o| o.to_string()).collect(),
        ..StatsConfig::default()
    }
}

#[test]
fn export_drops_each_reason_and_names_the_private_owners() {
    let log = events::parse(&format!("{EXPLICIT}\n{}", down_line(LOCAL, "bx_1", 9)));
    let text = export(&log, &private(&["Other-Org"])).unwrap();
    assert!(!text.contains("private words"), "{text}");
    let back = events::parse(&text);
    assert_eq!(back.len(), 2, "an older reader still parses each event");
    let Body::Explicit(x) = &back[0].body else {
        panic!("the explicit line stays")
    };
    assert_eq!(
        (x.repo.as_str(), x.reason.as_str()),
        ("example-org/secret", "")
    );
    let read = import::read(&text, NOW);
    assert_eq!(read.private_owners, ["other-org"]);
}

#[test]
fn a_failed_config_exports_every_owner_outside_allowed_owners() {
    let log = events::parse(&down_line(LOCAL, "bx_1", 9).replace("octo-user", "work-org"));
    let cfg = StatsConfig {
        public_owners: Some(["octo-user".to_string()].into()),
        ..StatsConfig::default()
    };
    let read = import::read(&export(&log, &cfg).unwrap(), NOW);
    assert_eq!(read.private_owners, ["work-org"]);
}

#[test]
fn a_live_peer_fills_the_cache_and_a_dead_one_reads_it_stale() {
    let dir = temp_dir("cache");
    let lines = format!(
        "{}\n{}\n",
        down_line(PEER, "bx_2", 7),
        down_line(PEER, "bx_3", 8)
    );
    let live = fake(vec![("kiwork.example.ts.net", Fetch::Lines(lines))]);
    let peers = ["kiwork.example.ts.net".to_string()];
    let got = peers::gather(&peers, &live, &dir, SystemTime::now(), false, "laptop");
    assert_eq!(got[0].status.name, "kiwork");
    assert_eq!(got[0].status.state, PeerState::Live);
    assert_eq!(got[0].export.events.len(), 2);
    assert!(peers::cache_file(&dir, "kiwork.example.ts.net").is_file());

    let dead = fake(vec![(
        "kiwork.example.ts.net",
        Fetch::Failed(NoteCode::SshFailed),
    )]);
    let later = SystemTime::now() + Duration::from_secs(3_600);
    let got = peers::gather(&peers, &dead, &dir, later, false, "laptop");
    let s = &got[0].status;
    assert_eq!(s.state, PeerState::Stale);
    assert!(s.age_secs.is_some_and(|a| a >= 3_599), "{s:?}");
    assert_eq!(got[0].export.events.len(), 2);
    assert_eq!(s.notes[0].code, NoteCode::SshFailed);
}

#[test]
fn two_peers_with_one_short_name_get_an_index_and_two_caches() {
    let dir = temp_dir("names");
    let a = down_line(PEER, "bx_a", 7);
    let b = down_line("cccccccccccccccc", "bx_b", 8);
    let src = fake(vec![
        ("box.two.ts.net", Fetch::Lines(b)),
        ("box.one.ts.net", Fetch::Lines(a)),
    ]);
    let peers = ["box.two.ts.net".to_string(), "box.one.ts.net".to_string()];
    let got = peers::gather(&peers, &src, &dir, SystemTime::now(), false, "laptop");
    assert_eq!(
        got[0].status.name, "box-2",
        "the index follows the full names"
    );
    assert_eq!(got[1].status.name, "box-1");
    assert_ne!(
        peers::cache_file(&dir, &peers[0]),
        peers::cache_file(&dir, &peers[1])
    );
    let names = peers::display_names(&["laptop.ts.net".into()], "laptop");
    assert_eq!(names, ["laptop-2"], "this machine keeps index 1");
    let json = serde_json::to_string(&got[0].status).unwrap();
    assert!(!json.contains("ts.net"), "{json}");
}

#[test]
fn a_peer_named_twice_is_read_once() {
    let src = fake(vec![]);
    let peers = ["Kiwork".to_string(), "kiwork".to_string()];
    assert_eq!(peers::dedupe(&peers), ["Kiwork"]);
    let got = peers::gather(
        &peers,
        &src,
        &temp_dir("dupe"),
        SystemTime::now(),
        false,
        "laptop",
    );
    assert_eq!(got.len(), 1);
    assert_eq!(*src.calls.lock().unwrap(), 1);
}

/// A script that ignores its arguments and runs `yes` stands in for a peer
/// that prints more than the cap.
#[cfg(unix)]
#[test]
fn a_peer_over_the_cap_is_too_large_and_keeps_the_old_cache() {
    use kifune::commands::stats::peers::Ssh;
    let dir = temp_dir("cap");
    let old = format!("{}\n", down_line(PEER, "bx_old", 7));
    std::fs::write(peers::cache_file(&dir, "kiwork"), &old).unwrap();
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("fake-ssh");
    std::fs::write(&script, "#!/bin/sh\nexec yes x\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ssh = Ssh {
        exe: script,
        timeout: Duration::from_secs(10),
        max_bytes: 1_000,
    };
    let got = peers::gather(
        &["kiwork".to_string()],
        &ssh,
        &dir,
        SystemTime::now(),
        false,
        "laptop",
    );
    let s = &got[0].status;
    assert_eq!(s.notes[0].code, NoteCode::TooLarge, "{:?}", s.notes);
    assert_eq!(s.state, PeerState::Stale);
    assert_eq!(got[0].export.events.len(), 1);
    let kept = std::fs::read_to_string(peers::cache_file(&dir, "kiwork")).unwrap();
    assert_eq!(kept, old, "the old cache stays");
}

#[test]
fn offline_skips_ssh_and_a_peer_with_no_cache_is_missing() {
    let dir = temp_dir("offline");
    let src = fake(vec![]);
    let got = peers::gather(
        &["kiwork".to_string()],
        &src,
        &dir,
        SystemTime::now(),
        true,
        "laptop",
    );
    assert_eq!(*src.calls.lock().unwrap(), 0, "--offline makes no SSH call");
    assert_eq!(got[0].status.state, PeerState::Missing);
    assert_eq!(got[0].status.notes[0].code, NoteCode::Offline);
}

#[test]
fn an_older_kifune_gives_a_note_not_a_failure() {
    let stderr = "kifune: usage error: invalid option '--export'

Usage: ...";
    assert_eq!(
        peers::classify(Some(2), String::new(), stderr),
        Fetch::Failed(NoteCode::OldKifune)
    );
    assert_eq!(
        peers::classify(Some(127), String::new(), ""),
        Fetch::Failed(NoteCode::NotOnPath)
    );
    assert_eq!(
        peers::classify(Some(0), "x\n".into(), ""),
        Fetch::Lines("x\n".into())
    );
}

/// A peer that exits 0 with no output keeps its old cache. A real export
/// always starts with the owners line.
#[test]
fn empty_output_is_a_failed_read_and_keeps_the_cache() {
    assert_eq!(
        peers::classify(Some(0), " \n".into(), ""),
        Fetch::Failed(NoteCode::EmptyExport)
    );
    let empty_log = export(&[], &StatsConfig::default()).unwrap();
    assert!(
        !empty_log.trim().is_empty(),
        "an empty log still exports a line"
    );
    let dir = temp_dir("empty");
    let old = format!("{}\n", down_line(PEER, "bx_old", 7));
    std::fs::write(peers::cache_file(&dir, "kiwork"), &old).unwrap();
    let src = fake(vec![("kiwork", Fetch::Failed(NoteCode::EmptyExport))]);
    let got = peers::gather(
        &["kiwork".to_string()],
        &src,
        &dir,
        SystemTime::now(),
        false,
        "laptop",
    );
    assert_eq!(got[0].status.state, PeerState::Stale);
    let kept = std::fs::read_to_string(peers::cache_file(&dir, "kiwork")).unwrap();
    assert_eq!(kept, old);
}

/// The SSH error can name the full host. The note never quotes it.
#[test]
fn a_note_never_quotes_the_ssh_error() {
    let stderr =
        "ssh: Could not resolve hostname kiwork.tail1234.ts.net: Name or service not known";
    assert_eq!(
        peers::classify(Some(255), String::new(), stderr),
        Fetch::Failed(NoteCode::SshFailed)
    );
    let dir = temp_dir("leak");
    let src = fake(vec![(
        "kiwork.tail1234.ts.net",
        Fetch::Failed(NoteCode::SshFailed),
    )]);
    let peers = ["kiwork.tail1234.ts.net".to_string()];
    let got = peers::gather(&peers, &src, &dir, SystemTime::now(), false, "laptop");
    let text = &got[0].status.notes[0].text;
    assert_eq!(text, "ssh to kiwork failed");
    assert!(!text.contains("ts.net"));
}

#[test]
fn a_made_name_that_is_taken_moves_to_a_free_index() {
    let peers: Vec<String> = ["box.a", "box.b", "box-2.c"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        peers::display_names(&peers, "laptop"),
        ["box-1", "box-3", "box-2"]
    );
}

#[test]
fn json_prints_only_the_note_code() {
    let s = PeerStatus {
        name: "kiwork".into(),
        state: PeerState::Stale,
        age_secs: Some(5),
        events: 1,
        notes: vec![Note::new(
            NoteCode::SshFailed,
            "ssh to 10.0.0.7 failed: /home/someone",
        )],
    };
    let json = serde_json::to_string(&s).unwrap();
    assert!(json.contains(r#""notes":["ssh_failed"]"#), "{json}");
    assert!(
        !json.contains("10.0.0.7") && !json.contains("/home"),
        "{json}"
    );
}

fn read(name: &str, lines: &[String], owners: &[&str]) -> PeerRead {
    PeerRead {
        status: PeerStatus {
            name: name.into(),
            state: PeerState::Live,
            age_secs: None,
            events: 0,
            notes: Vec::new(),
        },
        export: Export {
            events: events::parse(&lines.join("\n")),
            private_owners: owners.iter().map(|o| o.to_string()).collect(),
        },
    }
}

#[test]
fn the_shared_install_id_note_counts_lines_in_the_plural() {
    let local = events::parse(&down_line(LOCAL, "bx_1", 9));
    let peer = read(
        "kiwork",
        &[down_line(LOCAL, "bx_1", 9), down_line(LOCAL, "bx_3", 8)],
        &[],
    );
    let (_, _, statuses) = merge(&local, vec![peer], &StatsConfig::default(), "laptop", true);
    assert_eq!(
        statuses[0].notes[0].text,
        "kiwork shares an install id with another machine. kifune dropped 2 lines"
    );
}

#[test]
fn merge_counts_events_after_dropping_lines_this_machine_owns() {
    let local = events::parse(&format!("{EXPLICIT}\n{}", down_line(LOCAL, "bx_1", 9)));
    let peer = read(
        "kiwork",
        &[down_line(PEER, "bx_2", 7), down_line(LOCAL, "bx_1", 9)],
        &["peer-org"],
    );
    let (all, ctx, statuses) = merge(&local, vec![peer], &StatsConfig::default(), "laptop", true);
    assert_eq!(all.len(), 3, "the peer copy of a local line is dropped");
    assert_eq!(statuses[0].events, 1);
    assert_eq!(statuses[0].notes[0].code, NoteCode::SharedInstallId);
    assert_eq!(
        statuses[0].notes[0].text,
        "kiwork shares an install id with another machine. kifune dropped 1 line"
    );
    assert_eq!(ctx.machine(PEER), "kiwork");
    assert_eq!(ctx.machine(LOCAL), "laptop");
    assert!(ctx.private_owners.contains("example-org"));
    assert!(
        ctx.private_owners.contains("peer-org"),
        "a peer names its owners"
    );
}

#[test]
fn peer_names_refuse_an_ssh_option() {
    use kifune::config::is_valid_peer;
    assert!(is_valid_peer("kiwork"));
    assert!(is_valid_peer("kiwork.example.ts.net"));
    assert!(!is_valid_peer("-oProxyCommand=sh"));
    assert!(!is_valid_peer(".hidden"));
    assert!(!is_valid_peer("a b"));
    assert!(!is_valid_peer(""));
}

/// boat can name the account email in a create error. The export masks
/// it, because the export leaves this machine.
#[test]
fn export_masks_an_email_in_a_boat_error() {
    let up = r#"{"v":1,"install_id":"aaaaaaaaaaaaaaaa","at":5,"tz_offset_min":0,"kind":"up","sandbox_id":null,"repo":"octo-user/sample-repo","git_ref":null,"sandbox_type":"default","steps":[],"total_ms":0,"failed_step":"create","error_code":"blocked_octo.user@example.com","error_message":"account octo.user@example.com is suspended"}"#;
    let log = events::parse(up);
    assert_eq!(log.len(), 1, "the fixture line parses");
    let text = export(&log, &StatsConfig::default()).unwrap();
    assert!(!text.contains("octo.user"), "{text}");
    let back = events::parse(&text);
    let Body::Up(u) = &back[0].body else {
        panic!("the up line stays")
    };
    assert_eq!(
        u.error_message.as_deref(),
        Some("account o***@example.com is suspended")
    );
    assert_eq!(u.error_code.as_deref(), Some("b***@example.com"));
}
