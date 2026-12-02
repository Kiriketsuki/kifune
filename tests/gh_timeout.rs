//! A `gh` that never returns a token, as with a locked keyring (#21).
//!
//! The fake `gh` is a small Rust program that the test builds with rustc,
//! because `Command::new("gh")` on Windows finds only `gh.exe`. For
//! `auth token` it starts a grandchild and then sleeps forever, so each
//! test also proves that the timeout kills the whole process tree. Every
//! other call prints `octo-user` and exits.

mod bootstrap_support;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use bootstrap_support::*;
use kifune::bootstrap::{self, Deps};
use kifune::github::{GhCli, GitHubToken};
use kifune::{Error, guard};

const FAKE_GH_SOURCE: &str = r#"
use std::time::Duration;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--grandchild") {
        loop { std::thread::sleep(Duration::from_secs(3600)); }
    }
    if !args.iter().any(|a| a == "token") {
        println!("octo-user");
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let child = std::process::Command::new(&exe).arg("--grandchild").spawn().unwrap();
    let tmp = exe.with_file_name("grandchild.pid.tmp");
    std::fs::write(&tmp, child.id().to_string()).unwrap();
    std::fs::rename(&tmp, exe.with_file_name("grandchild.pid")).unwrap();
    loop { std::thread::sleep(Duration::from_secs(3600)); }
}
"#;

/// The limit for the tests that check the tree kill. The fake must start
/// its grandchild and write the pid file before the kill. A loaded runner
/// can take more than 1 s for that (#23).
const TREE_LIMIT: Duration = Duration::from_secs(2);

const HINT: &str = "A locked keyring is a common cause. Unlock it, or store the token with gh auth login --insecure-storage.";

fn exe_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

/// Builds the fake once per test binary and returns its path.
fn built_fake() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("fake-gh-build-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("fake_gh.rs");
        std::fs::write(&src, FAKE_GH_SOURCE).unwrap();
        let out = dir.join(exe_name("gh"));
        let rustc = Path::new(env!("CARGO")).with_file_name(exe_name("rustc"));
        let rustc = if rustc.is_file() {
            rustc
        } else {
            PathBuf::from("rustc")
        };
        let status = Command::new(rustc)
            .args(["--edition", "2021", "-o"])
            .arg(&out)
            .arg(&src)
            .status()
            .expect("rustc runs");
        assert!(status.success(), "rustc built the fake gh");
        out
    })
}

/// Links the fake into a fresh `bin` dir, so each test owns its pid file.
/// A hard link opens no write handle. A copy does, and on Linux a fork in
/// a parallel test can inherit that handle, so the spawn of the copy then
/// fails with ETXTBSY.
fn fake_bin() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let bin = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("fake-gh-{}-{n}", std::process::id()))
        .join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::hard_link(built_fake(), bin.join(exe_name("gh"))).unwrap();
    bin
}

fn fake_gh(bin: &Path) -> PathBuf {
    bin.join(exe_name("gh"))
}

fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("tasklist runs");
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    } else {
        // A zombie still answers `kill -0`, so this reads the state too.
        let out = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .expect("ps runs");
        let stat = String::from_utf8_lossy(&out.stdout);
        out.status.success() && !stat.trim().is_empty() && !stat.trim().starts_with('Z')
    }
}

/// Asserts that the grandchild of the fake `gh` is gone within 5 s.
fn assert_grandchild_dead(bin: &Path) {
    let pid: u32 = std::fs::read_to_string(bin.join("grandchild.pid"))
        .expect("the fake gh wrote the grandchild pid")
        .trim()
        .parse()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(
            Instant::now() < deadline,
            "grandchild {pid} outlived the timeout"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn token_times_out_with_the_issue_message_and_kills_the_tree() {
    let bin = fake_bin();
    let gh = GhCli::at(fake_gh(&bin), TREE_LIMIT);
    let started = Instant::now();
    let err = gh.token("octo-user").unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(err, Error::Timeout(_)), "{err:?}");
    let want = format!("gh did not return a token for octo-user within 2 s. {HINT}");
    assert_eq!(err.to_string(), want);
    assert_grandchild_dead(&bin);
}

#[test]
fn latched_gh_runs_no_more_gh_after_a_timeout() {
    let bin = fake_bin();
    let gh = GhCli::at(fake_gh(&bin), Duration::from_secs(1)).latched();
    assert!(gh.token("octo-user").is_err());
    let started = Instant::now();
    let err = gh.token("other-user").unwrap_err();
    assert!(started.elapsed() < Duration::from_millis(500));
    let want = format!(
        "kifune did not run gh for other-user, because an earlier gh call did not return within 1 s. {HINT}"
    );
    assert_eq!(err.to_string(), want);
    assert_eq!(gh.active_user(), None);
}

#[test]
fn unlatched_gh_tries_again_after_a_timeout() {
    let bin = fake_bin();
    let gh = GhCli::at(fake_gh(&bin), Duration::from_secs(1));
    assert!(gh.token("octo-user").is_err());
    assert_eq!(gh.active_user().as_deref(), Some("octo-user"));
}

fn up_with_gh(rig: &Rig, gh: &dyn GitHubToken) -> kifune::Result<bootstrap::UpOutcome> {
    let deps = Deps {
        boat: &rig.boat,
        t3: &rig.t3,
        gh,
        store: &rig.tmp.store,
    };
    let repo = guard::parse("octo-user/sample-repo")?;
    let progress = |s: &str| rig.steps.borrow_mut().push(s.to_string());
    bootstrap::up_with_progress(&deps, &rig.cfg, &repo, None, None, None, &progress)
}

#[test]
fn up_for_a_private_repo_fails_at_gh_token_and_rolls_back() {
    let rig = Rig::new(signin_off_config());
    rig.boat.on_exec(
        "ls-remote",
        failed(
            128,
            "",
            "fatal: could not read Username for 'https://github.com'",
        ),
    );
    let bin = fake_bin();
    let gh = GhCli::at(fake_gh(&bin), TREE_LIMIT);
    let (step, detail) = step_error(up_with_gh(&rig, &gh).unwrap_err());
    assert_eq!(step, "gh-token");
    let want = format!(
        "gh did not return a token for octo-user within 2 s. {HINT} The repo needs a token"
    );
    assert!(detail.starts_with(&want), "{detail}");
    assert!(rig.steps.borrow().contains(&"rollback".to_string()));
    assert_eq!(rig.deletes(), [SANDBOX_ID]);
    assert_grandchild_dead(&bin);
}

#[test]
fn up_with_gh_signin_fails_at_gh_token_before_create() {
    let cfg = kifune::config::Config {
        gh_signin: true,
        ..signin_off_config()
    };
    let rig = Rig::new(cfg);
    let bin = fake_bin();
    let gh = GhCli::at(fake_gh(&bin), TREE_LIMIT);
    let (step, detail) = step_error(up_with_gh(&rig, &gh).unwrap_err());
    assert_eq!(step, "gh-token");
    let want = format!("gh did not return a token for octo-user within 2 s. {HINT}");
    assert_eq!(detail, want);
    assert!(rig.deletes().is_empty(), "no sandbox was made");
    assert_grandchild_dead(&bin);
}

/// Starts a loopback HTTP server that answers 401 to every request, so the
/// boat check of `doctor` fails at once. A closed port is slow on Windows,
/// because the OS retries the connect.
fn refusing_boat() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = conn.read(&mut buf);
            let reply = "HTTP/1.1 401 Unauthorized
Content-Type: application/json
Content-Length: 2
Connection: close

{}";
            let _ = conn.write_all(reply.as_bytes());
        }
    });
    format!("http://{addr}")
}

/// Builds the real `kifune doctor` command with only the fake `gh` on PATH.
fn doctor_command(bin: &Path) -> Command {
    let home = bin.parent().unwrap().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let config = format!(
        r#"{{"api_base": "{}", "allowed_owners": ["octo-user"],
            "github_user": "octo-user", "gh_signin": true,
            "explicit_owners": [{{"owner": "other-org", "github_user": "other-user"}}]}}"#,
        refusing_boat()
    );
    std::fs::write(home.join("config.json"), config).unwrap();
    let fake_t3 = home.join("t3-not-run");
    std::fs::write(&fake_t3, "").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_kifune"));
    for (name, _) in std::env::vars_os() {
        let n = name.to_string_lossy().to_ascii_uppercase();
        if n.starts_with("KIFUNE_") || n.starts_with("BOAT_") {
            cmd.env_remove(&name);
        }
    }
    let key = concat!("boat", "_ghtimeoutkey000000000000000000000");
    cmd.arg("doctor")
        .env("KIFUNE_HOME", &home)
        .env("BOAT_API_KEY", key)
        .env("KIFUNE_T3_CLI", &fake_t3)
        .env("PATH", bin)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// Runs the real `kifune doctor` with only the fake `gh` on PATH. It uses
/// the production limit of 10 s, so this test takes about 10 s.
#[test]
fn doctor_ends_and_prints_every_line_when_gh_hangs() {
    let bin = fake_bin();
    let mut cmd = doctor_command(&bin);
    let started = Instant::now();
    let child = cmd.spawn().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait_with_output()));
    let out = rx
        .recv_timeout(Duration::from_secs(40))
        .expect("doctor ends within 40 s")
        .unwrap();
    let took = started.elapsed();
    // One gh wait of 10 s, then the latch skips the explicit owner line.
    assert!(took < Duration::from_secs(18), "doctor took {took:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let token_line = format!(
        "WARN gh token octo-user: gh did not return a token for octo-user within 10 s. {HINT} fix: unlock the keyring, or gh auth login --insecure-storage"
    );
    assert!(stdout.contains(&token_line), "{stdout}");
    assert!(
        stdout.contains("WARN explicit owner other-org: kifune did not run gh for other-user"),
        "{stdout}"
    );
    for name in [
        "config",
        "api key",
        "boat",
        "t3 cli",
        "state",
        "gh active account",
    ] {
        assert!(
            stdout
                .lines()
                .any(|l| l.split(':').next().unwrap_or("").ends_with(name)),
            "no {name} line: {stdout}"
        );
    }
    assert_grandchild_dead(&bin);
}

/// Starts `kifune doctor` with `sig` at the default or ignored, and
/// waits until the hung `gh` has started its grandchild.
#[cfg(unix)]
fn doctor_in_a_gh_wait(bin: &Path, sig: libc::c_int, ignored: bool) -> std::process::Child {
    use std::os::unix::process::CommandExt;

    let mut cmd = doctor_command(bin);
    let disposition = if ignored {
        libc::SIG_IGN
    } else {
        libc::SIG_DFL
    };
    // A runner can start the tests with a signal ignored, and kifune then
    // inherits that. This sets the disposition that the test needs.
    // SAFETY: `signal` is async-signal-safe and touches no Rust state.
    unsafe {
        cmd.pre_exec(move || {
            libc::signal(sig, disposition);
            Ok(())
        });
    }
    let child = cmd.spawn().unwrap();
    let pid_file = bin.join("grandchild.pid");
    let deadline = Instant::now() + Duration::from_secs(8);
    while !pid_file.is_file() {
        assert!(Instant::now() < deadline, "the fake gh never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    child
}

/// Sends `sig` to `kifune doctor` while it waits on the hung `gh`, as a
/// Ctrl+C, a `kill` or a closed terminal does. The `gh` leads its own
/// process group, so the signal never reaches it. kifune must kill that
/// group before it exits, or `gh` stays orphaned on the keyring (#23,
/// #59).
#[cfg(unix)]
fn signal_during_a_gh_wait_kills_the_gh_tree(sig: libc::c_int, name: &str) {
    use std::os::unix::process::ExitStatusExt;

    let bin = fake_bin();
    let child = doctor_in_a_gh_wait(&bin, sig, false);
    let sent = Command::new("kill")
        .args([format!("-{name}"), child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success(), "kill -{name} ran");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait_with_output()));
    let out = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("kifune ends within 5 s of the signal")
        .unwrap();
    assert_eq!(out.status.signal(), Some(sig), "{:?}", out.status);
    assert_grandchild_dead(&bin);
}

#[cfg(unix)]
#[test]
fn ctrl_c_during_a_gh_wait_kills_the_gh_tree() {
    signal_during_a_gh_wait_kills_the_gh_tree(libc::SIGINT, "INT");
}

#[cfg(unix)]
#[test]
fn sigterm_during_a_gh_wait_kills_the_gh_tree() {
    signal_during_a_gh_wait_kills_the_gh_tree(libc::SIGTERM, "TERM");
}

#[cfg(unix)]
#[test]
fn sighup_during_a_gh_wait_kills_the_gh_tree() {
    signal_during_a_gh_wait_kills_the_gh_tree(libc::SIGHUP, "HUP");
}

/// A `nohup` run starts with SIGHUP ignored. kifune must keep it ignored,
/// so a SIGHUP neither ends kifune nor kills the `gh` group early. The
/// doctor then ends on its own after the 10 s gh limit.
#[cfg(unix)]
#[test]
fn an_ignored_sighup_stays_ignored() {
    let bin = fake_bin();
    let child = doctor_in_a_gh_wait(&bin, libc::SIGHUP, true);
    let sent = Command::new("kill")
        .args(["-HUP", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success(), "kill -HUP ran");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(child.wait_with_output()));
    let out = rx
        .recv_timeout(Duration::from_secs(40))
        .expect("doctor ends within 40 s")
        .unwrap();
    assert!(out.status.code().is_some(), "{:?}", out.status);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("WARN gh token octo-user"), "{stdout}");
    assert_grandchild_dead(&bin);
}
