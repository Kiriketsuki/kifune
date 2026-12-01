//! `kifune self-update` end to end against a fake release on a loopback
//! HTTP server. The archive comes from the system `tar` (bsdtar makes the
//! zip on Windows), so the readers meet real archives. Each test runs a
//! copy of the built exe in a temp dir, never the installed kifune.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kifune::commands::self_update::release::{asset_name, sha256_hex};

const EXE: &str = env!("CARGO_BIN_EXE_kifune");
const EXE_NAME: &str = if cfg!(windows) {
    "kifune.exe"
} else {
    "kifune"
};

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir =
            std::env::temp_dir().join(format!("kifune-su-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// A loopback server: one request per connection, then close.
struct Server {
    base: String,
    files: Files,
    hits: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let files: Files = Arc::default();
        let hits: Arc<Mutex<Vec<String>>> = Arc::default();
        let (f, h) = (files.clone(), hits.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    continue;
                }
                loop {
                    let mut l = String::new();
                    if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                        break;
                    }
                }
                let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                h.lock().unwrap().push(path.clone());
                let body = f.lock().unwrap().get(&path).cloned();
                let mut s = stream;
                let (status, body) = match body {
                    Some(b) => ("200 OK", b),
                    None => ("404 Not Found", b"not found".to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&body);
            }
        });
        Server { base, files, hits }
    }

    fn put(&self, path: &str, body: Vec<u8>) {
        self.files.lock().unwrap().insert(path.to_string(), body);
    }

    fn downloads(&self) -> usize {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.starts_with("/dl/"))
            .count()
    }
}

/// Packs `exe` the way dist 0.34 does. A tarball holds one top-level
/// folder with `kifune`, LICENSE and README. A zip holds those files at
/// its root, because the dist PowerShell installer expects them there.
fn pack(work: &Path, asset: &str, exe: &[u8]) -> Vec<u8> {
    let folder = asset.trim_end_matches(".zip").trim_end_matches(".tar.gz");
    let stage = work.join("stage");
    let pkg = stage.join(folder);
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join(EXE_NAME), exe).unwrap();
    std::fs::write(pkg.join("LICENSE"), b"MIT").unwrap();
    std::fs::write(pkg.join("README.md"), b"readme").unwrap();
    let out = work.join(asset);
    let status = if asset.ends_with(".zip") {
        Command::new(r"C:\Windows\System32\tar.exe")
            .args(["-a", "-c", "-f"])
            .arg(&out)
            .arg("-C")
            .arg(&pkg)
            .args([EXE_NAME, "LICENSE", "README.md"])
            .status()
    } else {
        Command::new("tar")
            .arg("-czf")
            .arg(&out)
            .arg("-C")
            .arg(&stage)
            .arg(folder)
            .status()
    };
    assert!(status.unwrap().success(), "tar failed");
    std::fs::read(out).unwrap()
}

/// A fake release `tag`: the built exe plus overlay bytes, so the new exe
/// differs from the installed copy. It returns the new exe bytes.
fn publish(server: &Server, work: &Path, tag: &str, bad_sha: bool) -> Vec<u8> {
    let asset = asset_name().expect("a release target");
    let mut exe = std::fs::read(EXE).unwrap();
    exe.extend(format!("\nKIFUNE-TEST-OVERLAY {tag}\n").as_bytes());
    let archive = pack(work, asset, &exe);
    let sha = if bad_sha {
        "0".repeat(64)
    } else {
        sha256_hex(&archive)
    };
    server.put(&format!("/dl/{asset}"), archive);
    server.put(
        &format!("/dl/{asset}.sha256"),
        format!("{sha} *{asset}\n").into_bytes(),
    );
    let url = |n: &str| format!("{}/dl/{n}", server.base);
    let json = serde_json::json!({
        "tag_name": tag,
        "assets": [
            {"name": asset, "browser_download_url": url(asset)},
            {"name": format!("{asset}.sha256"), "browser_download_url": url(&format!("{asset}.sha256"))},
        ],
    });
    server.put("/api/releases/latest", json.to_string().into_bytes());
    exe
}

/// Copies the built exe into `<dir>/bin`, as an installed kifune.
fn install_copy(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = bin.join(EXE_NAME);
    std::fs::copy(EXE, &path).unwrap();
    path
}

fn kifune(exe: &Path, home: &Path, server: &Server, args: &[&str]) -> Output {
    Command::new(exe)
        .args(args)
        .env("KIFUNE_HOME", home)
        .env("KIFUNE_UPDATE_BASE", format!("{}/api", server.base))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "status {:?}\n{}{}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn hash_of(path: &Path) -> String {
    sha256_hex(&std::fs::read(path).unwrap())
}

#[test]
fn update_replaces_the_exe_and_the_next_start_clears_the_old_one() {
    let t = Temp::new("update");
    let server = Server::start();
    let new_exe = publish(&server, &t.0, "v99.0.0", false);
    let exe = install_copy(&t.0);
    let old_hash = hash_of(&exe);
    let out = kifune(&exe, &t.0.join("home"), &server, &["self-update"]);
    let all = text(&out);
    assert!(out.status.success(), "{all}");
    assert!(all.contains("self-update: verify: SHA-256 "), "{all}");
    assert!(all.contains("self-update: replace: done"), "{all}");
    assert_eq!(
        hash_of(&exe),
        sha256_hex(&new_exe),
        "the new exe is in place"
    );
    let old = exe.with_file_name("kifune.old.exe");
    if cfg!(windows) {
        assert_eq!(hash_of(&old), old_hash, "the old exe moved aside");
        assert!(!exe.with_file_name("kifune.new.exe").exists());
        let v = kifune(&exe, &t.0.join("home"), &server, &["--version"]);
        assert!(v.status.success(), "{}", text(&v));
        assert!(!old.exists(), "the next start deletes kifune.old.exe");
    } else {
        assert!(!old.exists());
    }
}

#[test]
fn check_only_reports_and_same_version_is_a_no_op() {
    let t = Temp::new("check");
    let server = Server::start();
    publish(&server, &t.0, "v99.0.0", false);
    let exe = install_copy(&t.0);
    let before = hash_of(&exe);
    let out = kifune(
        &exe,
        &t.0.join("home"),
        &server,
        &["self-update", "--check"],
    );
    let all = text(&out);
    assert!(out.status.success(), "{all}");
    assert!(
        all.contains("kifune 99.0.0 is available (this is "),
        "{all}"
    );
    assert_eq!(server.downloads(), 0, "--check downloads nothing");
    assert_eq!(hash_of(&exe), before);

    let same = format!("v{}", env!("CARGO_PKG_VERSION"));
    publish(&server, &t.0.join("same"), &same, false);
    let out = kifune(&exe, &t.0.join("home"), &server, &["self-update"]);
    let all = text(&out);
    assert!(out.status.success(), "{all}");
    assert!(all.contains("is up to date"), "{all}");
    assert_eq!(server.downloads(), 0);
    assert_eq!(hash_of(&exe), before);
}

#[test]
fn a_bad_checksum_changes_nothing() {
    let t = Temp::new("badsha");
    let server = Server::start();
    publish(&server, &t.0, "v99.0.0", true);
    let exe = install_copy(&t.0);
    let before = hash_of(&exe);
    let out = kifune(&exe, &t.0.join("home"), &server, &["self-update"]);
    let all = text(&out);
    assert_eq!(out.status.code(), Some(1), "{all}");
    assert!(all.contains("does not match"), "{all}");
    assert_eq!(hash_of(&exe), before);
    let left: Vec<_> = std::fs::read_dir(exe.parent().unwrap()).unwrap().collect();
    assert_eq!(left.len(), 1, "no staged or old file stays");
}

/// Writes a set-up config whose boat API points at a closed loopback
/// port, so the reaper of the held `kifune mcp` can reach nothing.
fn offline_home(dir: &Path) -> PathBuf {
    let home = dir.join("mcp-home");
    std::fs::create_dir_all(&home).unwrap();
    let cfg = serde_json::json!({
        "version": 2,
        "allowed_owners": ["octo-user"],
        "github_user": "octo-user",
        "api_base": "http://127.0.0.1:9/api/v1",
    });
    std::fs::write(home.join("config.json"), cfg.to_string()).unwrap();
    home
}

fn hold(exe: &Path, home: &Path, args: &[&str]) -> Child {
    Command::new(exe)
        .args(args)
        .env("KIFUNE_HOME", home)
        .env(
            "KIFUNE_BOAT_API_KEY",
            concat!("boat", "_dummy-not-a-real-key"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Starts a process that runs `exe` and stays up: `kifune mcp` when a
/// local T3 CLI exists. Without T3, `mcp` exits at once, so the holder is
/// `init --boat-api-key-stdin`, which blocks on the open stdin pipe before
/// it reads any dir, store or network.
fn hold_exe(exe: &Path, home: &Path) -> (Child, &'static str) {
    let mut mcp = hold(exe, home, &["mcp"]);
    std::thread::sleep(Duration::from_secs(2));
    if mcp.try_wait().unwrap().is_none() {
        return (mcp, "kifune mcp");
    }
    let mut err = String::new();
    let _ = mcp.stderr.take().unwrap().read_to_string(&mut err);
    eprintln!(
        "kifune mcp exited ({}), holding with init instead",
        err.trim()
    );
    let args = ["init", "--non-interactive", "--boat-api-key-stdin"];
    let mut init = hold(exe, home, &args);
    std::thread::sleep(Duration::from_secs(1));
    assert!(init.try_wait().unwrap().is_none(), "the init holder exited");
    (init, "kifune init")
}

fn old_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("kifune.old"))
        .collect();
    names.sort();
    names
}

/// Spec Open Question 3: update while another process runs the old exe,
/// then update again while that process still holds the renamed exe.
#[test]
fn update_works_while_another_process_runs_the_old_exe() {
    let t = Temp::new("held");
    let server = Server::start();
    let first = publish(&server, &t.0, "v99.0.0", false);
    let exe = install_copy(&t.0);
    let home = offline_home(&t.0);
    let (mut held, holder) = hold_exe(&exe, &home);
    let run = || kifune(&exe, &t.0.join("home"), &server, &["self-update"]);
    let out1 = run();
    let after1 = hash_of(&exe);
    let olds1 = old_files(exe.parent().unwrap());
    let second = publish(&server, &t.0.join("second"), "v100.0.0", false);
    let out2 = run();
    let olds2 = old_files(exe.parent().unwrap());
    let still_running = held.try_wait().unwrap().is_none();
    let _ = held.kill();
    let _ = held.wait();
    let all = format!(
        "{}
{}",
        text(&out1),
        text(&out2)
    );
    assert!(out1.status.success() && out2.status.success(), "{all}");
    assert!(still_running, "the held {holder} still runs: {all}");
    assert_eq!(after1, sha256_hex(&first), "the first new exe was in place");
    assert_eq!(
        hash_of(&exe),
        sha256_hex(&second),
        "the second new exe is in place"
    );
    if cfg!(windows) {
        assert_eq!(olds1, vec!["kifune.old.exe".to_string()], "{all}");
        assert_eq!(olds2.len(), 2, "{olds2:?}");
        assert!(
            olds2[0].starts_with("kifune.old-"),
            "the held exe moved to a unique name: {olds2:?}"
        );
        assert_eq!(olds2[1], "kifune.old.exe");
        let v = kifune(&exe, &t.0.join("home"), &server, &["--version"]);
        assert!(v.status.success(), "{}", text(&v));
        assert!(
            old_files(exe.parent().unwrap()).is_empty(),
            "the next start deletes both old files"
        );
    } else {
        assert!(olds2.is_empty(), "{olds2:?}");
    }
}
