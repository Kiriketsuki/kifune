//! The child process runner that `ProcessT3`, `GhCli` and the CLI clients
//! share, plus the secret scrubber for its error text.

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
pub fn run_captured(cmd: Command, timeout: Duration) -> std::io::Result<Option<RunOutput>> {
    run(cmd, timeout, false)
}

/// Runs `cmd` like `run_captured`, but a timeout kills the whole process
/// tree, not only the child. A helper that the child starts, such as a
/// keyring prompt, then cannot outlive kifune. On Unix the child leads a
/// new process group, so it no longer gets Ctrl+C from the terminal. Use it
/// only for short calls that have a timeout.
pub fn run_captured_tree(
    mut cmd: Command,
    timeout: Duration,
) -> std::io::Result<Option<RunOutput>> {
    tree::own_group(&mut cmd);
    run(cmd, timeout, true)
}

fn run(
    mut cmd: Command,
    timeout: Duration,
    whole_tree: bool,
) -> std::io::Result<Option<RunOutput>> {
    let mut child = cmd.spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let Some(status) = wait_until(&mut child, timeout)? else {
        // The tree kill runs before `wait`, so the child id still names
        // the same process.
        if whole_tree {
            tree::kill(&child);
        }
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
