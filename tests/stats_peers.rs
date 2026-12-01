//! Peers: the export, the merge, the cache and the notes for a peer that
//! is off or runs an older kifune. A fake `PeerSource` stands in for SSH,
//! so the tests run on every OS with no network.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use kifune::commands::stats::peers::{self, Fetch, PeerRead, PeerSource};
use kifune::commands::stats::{export, merge};
use kifune::events::{self, Body, Event};
use kifune::stats::peers::PeerState;

const LOCAL: &str = "aaaaaaaaaaaaaaaa";
const PEER: &str = "bbbbbbbbbbbbbbbb";

fn down_line(install: &str, id: &str, at: u64) -> String {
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
            .map_or(Fetch::Failed("no answer".into()), |(_, f)| f.clone())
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

#[test]
fn export_drops_each_reason_and_keeps_the_line() {
    let log = events::parse(&format!("{EXPLICIT}\n{}", down_line(LOCAL, "bx_1", 9)));
    let text = export(&log).unwrap();
    assert!(!text.contains("private words"), "{text}");
    let back = events::parse(&text);
    assert_eq!(back.len(), 2, "an older reader still parses each line");
    let Body::Explicit(x) = &back[0].body else {
        panic!("the explicit line stays")
    };
    assert_eq!(
        (x.repo.as_str(), x.reason.as_str()),
        ("example-org/secret", "")
    );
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
    let got = peers::gather(&peers, &live, &dir, SystemTime::now(), false);
    assert_eq!(got[0].status.name, "kiwork");
    assert_eq!(got[0].status.state, PeerState::Live);
    assert_eq!(got[0].status.events, 2);

    let dead = fake(vec![(
        "kiwork.example.ts.net",
        Fetch::Failed("ssh to kiwork failed: timeout".into()),
    )]);
    let later = SystemTime::now() + Duration::from_secs(3_600);
    let got = peers::gather(&peers, &dead, &dir, later, false);
    let s = &got[0].status;
    assert_eq!(s.state, PeerState::Stale);
    assert!(s.age_secs.is_some_and(|a| a >= 3_599), "{s:?}");
    assert_eq!(s.events, 2);
    assert!(s.note.as_deref().unwrap().contains("ssh to kiwork failed"));
}

#[test]
fn offline_skips_ssh_and_a_peer_with_no_cache_is_missing() {
    let dir = temp_dir("offline");
    let src = fake(vec![]);
    let got = peers::gather(&["kiwork".to_string()], &src, &dir, SystemTime::now(), true);
    assert_eq!(*src.calls.lock().unwrap(), 0, "--offline makes no SSH call");
    assert_eq!(got[0].status.state, PeerState::Missing);
    assert_eq!(got[0].events.len(), 0);
}

#[test]
fn an_older_kifune_gives_a_note_not_a_failure() {
    let stderr = "kifune: usage error: invalid option '--export'\n\nUsage: ...";
    let f = peers::classify("kiwork", Some(2), String::new(), stderr);
    let Fetch::Failed(note) = f else {
        panic!("not a note")
    };
    assert!(note.contains("no stats --export"), "{note}");
    assert!(!note.contains('\n'));
    let f = peers::classify("kiwork", Some(127), String::new(), "kifune: not found");
    assert_eq!(
        f,
        Fetch::Failed(
            "kifune is not on the SSH PATH of kiwork. Link it into /usr/local/bin there".into()
        )
    );
    let f = peers::classify(
        "kiwork",
        Some(255),
        String::new(),
        "ssh: connect: refused\n",
    );
    assert_eq!(
        f,
        Fetch::Failed("ssh to kiwork failed: connect: refused".into())
    );
    let f = peers::classify("kiwork", Some(0), "x\n".into(), "");
    assert_eq!(f, Fetch::Lines("x\n".into()));
}

fn read(name: &str, lines: &[String]) -> PeerRead {
    let events: Vec<Event> = events::parse(&lines.join("\n"));
    PeerRead {
        status: kifune::stats::peers::PeerStatus {
            name: name.into(),
            state: PeerState::Live,
            age_secs: None,
            events: events.len() as u64,
            note: None,
        },
        events,
    }
}

#[test]
fn merge_names_machines_and_drops_lines_that_this_machine_owns() {
    let local = events::parse(&format!("{EXPLICIT}\n{}", down_line(LOCAL, "bx_1", 9)));
    let peer = read(
        "kiwork",
        &[down_line(PEER, "bx_2", 7), down_line(LOCAL, "bx_1", 9)],
    );
    let (all, ctx) = merge(&local, &[peer], None, true);
    assert_eq!(all.len(), 3, "the peer copy of a local line is dropped");
    assert_eq!(ctx.machine(PEER), "kiwork");
    assert_ne!(ctx.machine(LOCAL), "kiwork");
    assert!(ctx.private_owners.contains("example-org"));
    assert!(ctx.fold_private);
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
