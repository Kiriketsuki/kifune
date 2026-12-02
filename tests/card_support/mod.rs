//! Shared helpers for the stats card tests: a fake `gh` and a report that
//! holds every kind of private data.

#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use kifune::Result;
use kifune::boat::{Limits, Me};
use kifune::commands::stats::import;
use kifune::commands::stats::merge;
use kifune::commands::stats::peers::PeerRead;
use kifune::commands::stats::publish::{CANNOT_RUN, GhOut, GhRunner};
use kifune::commands::stats::settings::StatsConfig;
use kifune::events::{self, Event};
use kifune::stats::peers::{PeerState, PeerStatus};
use kifune::stats::plan::{self, PlanSection};
use kifune::stats::{self, Clock, Filter, Report};

/// The token that the fake `gh` hands out.
pub const TOKEN: &str = "gho_fake_token_value_1234";

/// One `gh` call that the fake saw.
#[derive(Debug, Clone)]
pub struct Call {
    pub args: Vec<String>,
    pub token: Option<String>,
}

/// A fake `gh`. It answers by the shape of the call and records each
/// call and each request body.
#[derive(Debug, Default)]
pub struct FakeGh {
    /// The accounts that have a token.
    pub signed_in: Vec<String>,
    /// The login that `gh api user` returns.
    pub login: String,
    /// The owner of each existing gist.
    pub gists: Vec<(String, String)>,
    /// The id that a create returns.
    pub new_id: String,
    /// True makes every call fail as a `gh` that does not start.
    pub spawn_fails: bool,
    /// True makes each call after the token read fail as a `gh` that does
    /// not start. The error holds the token and is not `CANNOT_RUN`, so a
    /// test sees whether kifune passes the raw error on.
    pub api_spawn_fails: bool,
    pub calls: RefCell<Vec<Call>>,
    pub bodies: RefCell<Vec<String>>,
}

impl FakeGh {
    pub fn new(user: &str) -> FakeGh {
        FakeGh {
            signed_in: vec![user.to_string()],
            login: user.to_string(),
            new_id: "0123456789abcdef0123456789abcdef".to_string(),
            ..FakeGh::default()
        }
    }

    /// The calls that write a gist.
    pub fn writes(&self) -> Vec<Call> {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.args.iter().any(|a| a == "POST" || a == "PATCH"))
            .cloned()
            .collect()
    }
}

fn ok(stdout: &str) -> Option<GhOut> {
    Some(GhOut {
        ok: true,
        stdout: format!("{stdout}\n"),
        stderr: String::new(),
    })
}

fn fail(stderr: &str) -> Option<GhOut> {
    Some(GhOut {
        ok: false,
        stdout: String::new(),
        stderr: stderr.to_string(),
    })
}

impl GhRunner for FakeGh {
    fn run(
        &self,
        args: &[String],
        token: Option<&str>,
        input: Option<&[u8]>,
    ) -> Result<Option<GhOut>> {
        if self.spawn_fails {
            return Err(kifune::Error::Config(CANNOT_RUN.into()));
        }
        self.calls.borrow_mut().push(Call {
            args: args.to_vec(),
            token: token.map(str::to_string),
        });
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        if a.starts_with(&["auth", "token"]) {
            let user = a.last().copied().unwrap_or_default();
            return Ok(if self.signed_in.iter().any(|u| u == user) {
                ok(TOKEN)
            } else {
                fail("no oauth token found for github.com")
            });
        }
        if self.api_spawn_fails {
            return Err(kifune::Error::Http(format!("spawn failed with {TOKEN}")));
        }
        if token != Some(TOKEN) {
            return Ok(fail("HTTP 401: Bad credentials"));
        }
        if let Some(i) = a.iter().position(|x| *x == "--input") {
            assert_eq!(a[i + 1], "-", "the body goes on stdin");
            let body = String::from_utf8(input.expect("a body on stdin").to_vec()).unwrap();
            self.bodies.borrow_mut().push(body);
            let id = a
                .iter()
                .find_map(|x| x.strip_prefix("gists/"))
                .unwrap_or(&self.new_id);
            return Ok(ok(id));
        }
        if a.contains(&"user") {
            return Ok(ok(&self.login));
        }
        if let Some(id) = a.iter().find_map(|x| x.strip_prefix("gists/")) {
            return Ok(match self.gists.iter().find(|(g, _)| g == id) {
                Some((_, owner)) => ok(owner),
                None => fail("gh: Not Found (HTTP 404)"),
            });
        }
        Ok(fail("unexpected call"))
    }
}

/// A fresh temp dir under the cargo target dir.
pub fn temp_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{name}-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn rand_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// Private strings that the report below holds. None may reach the card.
pub const SECRETS: [&str; 10] = [
    "example-corp",
    "secret-app",
    "someone@example.com",
    "boat-login-x",
    "kiwork",
    "tail1234",
    "/home/someone",
    "id_ed25519",
    "aaaaaaaaaaaaaaaa",
    "ghp_",
];

const LOCAL: &str = "aaaaaaaaaaaaaaaa";
const PEER: &str = "bbbbbbbbbbbbbbbb";
pub const NOW: u64 = 1_794_841_200;

fn line(kind: &str, install: &str, at: u64, rest: &str) -> String {
    format!(
        r#"{{"v":1,"install_id":"{install}","at":{at},"tz_offset_min":480,"kind":"{kind}",{rest}}}"#
    )
}

fn up(install: &str, id: &str, repo: &str, at: u64) -> String {
    let rest = format!(
        r#""sandbox_id":"{id}","repo":"{repo}","git_ref":null,"sandbox_type":"default","steps":[{{"step":"create","ms":15000}},{{"step":"link","ms":15000}}],"total_ms":30000,"failed_step":null"#
    );
    line("up", install, at, &rest)
}

fn down(install: &str, id: &str, repo: &str, at: u64) -> String {
    let rest = format!(
        r#""sandbox_id":"{id}","repo":"{repo}","reason":"user","cost_micros":250000,"cost_source":"usage","lifetime_secs":600,"idle_secs":60"#
    );
    line("down", install, at, &rest)
}

/// A report through the real merge: a private repo, an explicit reason
/// with a path and a key, a peer with a full host name, and a live plan
/// whose account has an email and a login.
pub fn private_report() -> Report {
    let at = NOW - 3_600;
    let reason = r#""repo":"example-corp/secret-app","github_user":"work-user","reason":"read /home/someone/.ssh/id_ed25519 and ghp_secret""#;
    let local = [
        line("explicit", LOCAL, at - 10, reason),
        up(LOCAL, "bx_1", "example-corp/secret-app", at),
        down(LOCAL, "bx_1", "example-corp/secret-app", at + 600),
    ]
    .join("\n");
    let peer = format!(
        "{}{}\n{}\n",
        import::owners_line(&["example-corp".into()]).unwrap(),
        up(PEER, "bx_2", "example-corp/secret-app", at),
        down(PEER, "bx_2", "example-corp/secret-app", at + 600),
    );
    let read = PeerRead {
        status: PeerStatus {
            name: "kiwork.tail1234.ts.net".into(),
            state: PeerState::Live,
            age_secs: None,
            events: 0,
            notes: Vec::new(),
        },
        export: import::read(&peer, NOW),
    };
    let cfg = StatsConfig {
        explicit_owners: vec!["example-corp".into()],
        ..StatsConfig::default()
    };
    let local: Vec<Event> = events::parse(&local);
    let (all, ctx, peers) = merge(&local, vec![read], &cfg, "laptop-host", true);
    let clock = Clock {
        now: NOW,
        tz_offset_min: 480,
    };
    let limits: Limits = serde_json::from_str(&boat_fixture("limits.json")).unwrap();
    let me = Me {
        login: Some("boat-login-x".into()),
        email: Some("someone@example.com".into()),
    };
    Report {
        peers,
        plan: Some(PlanSection::Live(Box::new(plan::build(
            &limits,
            Some(&me),
            &local,
            clock,
        )))),
        ..stats::compute_with(&all, &Filter::default(), clock, &ctx)
    }
}

pub fn boat_fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/boat")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}
