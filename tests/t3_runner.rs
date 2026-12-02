//! Tests for the child process runner that `ProcessT3` and `GhCli` share.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kifune::t3::{hide_window, run_captured, run_captured_tree_input, scrub};

fn piped(mut cmd: Command) -> Command {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    cmd
}

/// Returns a command that runs for about 30 s on either OS.
fn slow_command() -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "ping" } else { "sleep" });
    if cfg!(windows) {
        cmd.args(["-n", "30", "127.0.0.1"]);
    } else {
        cmd.arg("30");
    }
    piped(cmd)
}

fn echo_command(text: &str) -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "cmd" } else { "sh" });
    if cfg!(windows) {
        cmd.args(["/C", &format!("echo {text}")]);
    } else {
        cmd.args(["-c", &format!("echo {text}")]);
    }
    piped(cmd)
}

#[test]
fn kills_a_child_that_outlives_the_timeout() {
    let started = Instant::now();
    let out = run_captured(slow_command(), Duration::from_millis(300)).unwrap();
    assert!(out.is_none());
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn captures_stdout_and_status() {
    let out = run_captured(echo_command("hello"), Duration::from_secs(20))
        .unwrap()
        .expect("finished");
    assert!(out.status.success());
    assert_eq!(out.stdout.trim(), "hello");
}

/// Returns a command that copies stdin to stdout line by line, so it
/// writes while kifune still writes its input.
fn echo_stdin_command() -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "findstr" } else { "cat" });
    if cfg!(windows) {
        cmd.args(["/R", "^"]);
    }
    piped(cmd)
}

/// More than 64 KB, the pipe buffer on Linux and the largest one that
/// kifune targets. A runner that writes all input before it reads any
/// output then blocks.
fn large_input() -> String {
    (0..5_000)
        .map(|i| format!("line-{i:05} payload\n"))
        .collect()
}

#[test]
fn a_large_input_and_a_large_output_do_not_block() {
    let input = large_input();
    assert!(input.len() > 64 * 1024);
    let out = run_captured_tree_input(
        echo_stdin_command(),
        Duration::from_secs(60),
        input.clone().into_bytes(),
    )
    .unwrap()
    .expect("finished");
    assert!(out.status.success(), "{}", out.stderr);
    let got: Vec<&str> = out
        .stdout
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .collect();
    let want: Vec<&str> = input.lines().collect();
    assert_eq!(got.len(), want.len());
    assert!(got == want, "the output differs from the input");
}

#[test]
fn a_child_that_never_reads_its_input_times_out() {
    let input = vec![b'x'; 4 * 1024 * 1024];
    let started = Instant::now();
    let out = run_captured_tree_input(slow_command(), Duration::from_millis(300), input).unwrap();
    assert!(out.is_none());
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn spawn_failure_is_an_io_error() {
    let cmd = piped(Command::new("kifune-no-such-program-xyz"));
    assert!(run_captured(cmd, Duration::from_secs(5)).is_err());
}

#[test]
fn scrub_skips_an_empty_secret() {
    assert_eq!(scrub("abc", Some("")), "abc");
}
