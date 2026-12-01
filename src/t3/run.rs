//! The child process runner that `ProcessT3` and `GhCli` share, plus the
//! secret scrubber for its error text.

use std::io::Read;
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
pub fn run_captured(mut cmd: Command, timeout: Duration) -> std::io::Result<Option<RunOutput>> {
    let mut child = cmd.spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let Some(status) = wait_until(&mut child, timeout)? else {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(None);
    };
    Ok(Some(RunOutput {
        status,
        stdout: stdout.recv_timeout(PIPE_GRACE).unwrap_or_default(),
        stderr: stderr.recv_timeout(PIPE_GRACE).unwrap_or_default(),
    }))
}

fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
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
