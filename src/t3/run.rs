//! The child process runner that `ProcessT3`, `GhCli` and the CLI clients
//! share, plus the secret scrubber for its error text.

use std::io::{Read, Write};
use std::process::{Child, Command, ExitStatus};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::error::redact;

const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// An exited child can leave a grandchild that holds the pipe open. The
/// reader gives up after this grace period, so a call never hangs.
const PIPE_GRACE: Duration = Duration::from_secs(5);
const MASK: &str = "***";
/// Stops a console window from flashing for each child process on Windows.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Stops a console window from opening for the child. It does nothing off Windows.
#[cfg(windows)]
pub fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub fn hide_window(_cmd: &mut Command) {}

/// Masks `secret` literally, then applies the crate redaction rules.
/// It skips an empty secret, because replacing "" masks every gap.
pub fn scrub(text: &str, secret: Option<&str>) -> String {
    match secret {
        Some(s) if !s.is_empty() => redact(&text.replace(s, MASK)),
        _ => redact(text),
    }
}

/// The captured result of one child run.
pub struct RunOutput {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

/// Runs `cmd` and returns `None` when it outlives `timeout`. The reader
/// threads drain both pipes while it waits, so a large output cannot block
/// the child.
pub fn run_captured(cmd: Command, timeout: Duration) -> std::io::Result<Option<RunOutput>> {
    run(cmd, timeout, false, None, None).map(|o| o.map(|(out, _)| out))
}

/// Runs `cmd` like `run_captured`, but a timeout kills the whole process
/// tree, not only the child. A helper that the child starts, such as a
/// keyring prompt, then cannot outlive kifune. On Unix the child leads a
/// new process group, so it no longer gets Ctrl+C from the terminal. A
/// SIGINT handler in kifune kills that group instead (#23). Use it only
/// for short calls that have a timeout.
pub fn run_captured_tree(
    mut cmd: Command,
    timeout: Duration,
) -> std::io::Result<Option<RunOutput>> {
    tree::own_group(&mut cmd);
    run(cmd, timeout, true, None, None).map(|o| o.map(|(out, _)| out))
}

/// Runs `cmd` like `run_captured_tree`, and writes `input` to its stdin.
/// A thread writes the input and then closes the pipe, so a large input
/// cannot block the wait. kifune uses it to pass data that must not go
/// through a temp file or argv.
pub fn run_captured_tree_input(
    mut cmd: Command,
    timeout: Duration,
    input: Vec<u8>,
) -> std::io::Result<Option<RunOutput>> {
    tree::own_group(&mut cmd);
    cmd.stdin(std::process::Stdio::piped());
    run(cmd, timeout, true, None, Some(input)).map(|o| o.map(|(out, _)| out))
}

/// Runs `cmd` like `run_captured_tree`, but keeps at most `cap` bytes of
/// stdout. The reader stops at the cap and closes the pipe, so a child
/// that keeps writing gets a broken pipe and stops. The flag is true when
/// stdout held more than the cap. Stderr has the same cap.
pub fn run_captured_tree_capped(
    mut cmd: Command,
    timeout: Duration,
    cap: usize,
) -> std::io::Result<Option<(RunOutput, bool)>> {
    tree::own_group(&mut cmd);
    run(cmd, timeout, true, Some(cap), None)
}

/// Runs a bounded child with input that must stay out of its arguments.
pub fn run_captured_tree_capped_input(
    mut cmd: Command,
    timeout: Duration,
    cap: usize,
    input: Vec<u8>,
) -> std::io::Result<Option<(RunOutput, bool)>> {
    tree::own_group(&mut cmd);
    cmd.stdin(std::process::Stdio::piped());
    run(cmd, timeout, true, Some(cap), Some(input))
}

fn run(
    mut cmd: Command,
    timeout: Duration,
    whole_tree: bool,
    cap: Option<usize>,
    input: Option<Vec<u8>>,
) -> std::io::Result<Option<(RunOutput, bool)>> {
    // The guard holds the group in the signal table until `run` returns,
    // or on a timeout until the group is dead. A Ctrl+C before then kills
    // the group of this child.
    let (mut child, group) = if whole_tree {
        let (child, guard) = super::interrupt::spawn_tracked(&mut cmd)?;
        (child, Some(guard))
    } else {
        (cmd.spawn()?, None)
    };
    if let (Some(bytes), Some(mut pipe)) = (input, child.stdin.take()) {
        // A child that exits before it reads all input breaks the pipe.
        // The exit status reports that case, so the write error is moot.
        std::thread::spawn(move || {
            let _ = pipe.write_all(&bytes);
        });
    }
    let stdout = drain(child.stdout.take(), cap);
    let stderr = drain(child.stderr.take(), cap);
    let Some(status) = wait_until(&mut child, timeout)? else {
        // The tree kill runs before `wait`, so the child id still names
        // the same process.
        if whole_tree {
            tree::kill(&child);
        }
        let _ = child.kill();
        // The group is dead now. After the reap below, the system can
        // give its id to a new group, so the guard must drop first.
        // The Windows guard holds nothing, so clippy sees no drop there.
        #[cfg_attr(not(unix), allow(clippy::drop_non_drop))]
        drop(group);
        let _ = child.wait();
        return Ok(None);
    };
    // `wait_until` has reaped the leader. The guard keeps the group id for
    // up to two `PIPE_GRACE` waits more, so a Ctrl+C still kills a child
    // that holds a pipe open. When no member is left, a signal in that
    // window reaches a reused id only if the pids wrap in that time.
    let (out, over) = stdout.recv_timeout(PIPE_GRACE).unwrap_or_default();
    let (err, _) = stderr.recv_timeout(PIPE_GRACE).unwrap_or_default();
    Ok(Some((
        RunOutput {
            status,
            stdout: out,
            stderr: err,
        },
        over,
    )))
}

/// Reads at most `cap` bytes, and one more to learn whether the source
/// holds more. The flag is true when it does. The caller then drops the
/// pipe, so a child that keeps writing gets a broken pipe and stops.
pub fn read_capped<R: Read>(r: R, cap: usize) -> (Vec<u8>, bool) {
    let limit = u64::try_from(cap).unwrap_or(u64::MAX).saturating_add(1);
    let mut buf = Vec::new();
    let _ = r.take(limit).read_to_end(&mut buf);
    let over = buf.len() > cap;
    buf.truncate(cap);
    (buf, over)
}

/// Reads a pipe to its end on a thread. With a cap, it keeps the first
/// `cap` bytes and stops there. The flag is true when the pipe held more.
fn drain<R: Read + Send + 'static>(
    pipe: Option<R>,
    cap: Option<usize>,
) -> mpsc::Receiver<(String, bool)> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut over = false;
        if let Some(p) = pipe {
            match cap {
                None => {
                    let mut p = p;
                    let _ = p.read_to_end(&mut buf);
                }
                Some(cap) => (buf, over) = read_capped(p, cap),
            }
        }
        let _ = tx.send((String::from_utf8_lossy(&buf).into_owned(), over));
    });
    rx
}

fn wait_until(child: &mut Child, timeout: Duration) -> std::io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Kills a whole process tree. Each OS has its own way.
mod tree {
    use std::process::{Child, Command};

    /// Makes the child lead a new process group, so `kill` can reach every
    /// process that the child starts.
    #[cfg(unix)]
    pub fn own_group(cmd: &mut Command) {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    /// Windows needs no setup, because `taskkill /T` follows the parent ids.
    #[cfg(not(unix))]
    pub fn own_group(_cmd: &mut Command) {}

    /// Sends SIGKILL to the process group that the child leads.
    #[cfg(unix)]
    pub fn kill(child: &Child) {
        let Ok(pid) = libc::pid_t::try_from(child.id()) else {
            return;
        };
        // SAFETY: `kill` takes plain integers and touches no memory. The
        // child is not reaped yet, so its group id still belongs to it.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }

    /// Runs `taskkill /T /F` on the child. The path is absolute, because a
    /// caller can replace PATH. The wait is bounded, so the kill cannot hang.
    #[cfg(windows)]
    pub fn kill(child: &Child) {
        use std::time::Duration;
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let exe = std::path::Path::new(&root)
            .join("System32")
            .join("taskkill.exe");
        let mut cmd = Command::new(exe);
        cmd.args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        super::hide_window(&mut cmd);
        let Ok(mut k) = cmd.spawn() else {
            return;
        };
        let done = super::wait_until(&mut k, Duration::from_secs(5));
        if !matches!(done, Ok(Some(_))) {
            let _ = k.kill();
            let _ = k.wait();
        }
    }

    #[cfg(not(any(unix, windows)))]
    pub fn kill(_child: &Child) {}
}

#[cfg(test)]
mod tests {
    use super::read_capped;

    #[test]
    fn a_capped_read_stops_at_the_cap() {
        let (buf, over) = read_capped(std::io::repeat(b'x'), 10);
        assert_eq!((buf.len(), over), (10, true), "an endless source stops");
        let (buf, over) = read_capped(&b"abc"[..], 3);
        assert_eq!((buf.as_slice(), over), (&b"abc"[..], false));
        let (buf, over) = read_capped(&b"abcd"[..], 3);
        assert_eq!((buf.as_slice(), over), (&b"abc"[..], true));
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;

    /// A command that copies the lines of stdin that hold `kifune`.
    fn echo() -> Command {
        if cfg!(windows) {
            let mut c = Command::new("findstr");
            c.arg("kifune");
            c
        } else {
            let mut c = Command::new("grep");
            c.arg("kifune");
            c
        }
    }

    #[test]
    fn input_reaches_the_child_on_stdin() {
        let mut cmd = echo();
        cmd.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let body = b"kifune body on stdin
"
        .to_vec();
        let out = run_captured_tree_input(cmd, Duration::from_secs(10), body)
            .unwrap()
            .expect("the child exits");
        assert!(out.status.success());
        assert_eq!(out.stdout.trim(), "kifune body on stdin");
    }
}
