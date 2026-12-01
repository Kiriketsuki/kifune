//! Swap the kifune exe on disk for a new one.
//!
//! Windows refuses to overwrite or delete a running exe, but it allows a
//! rename. So `swap` renames the running exe to `<stem>.old.exe`, then
//! renames the new file into place. The next kifune start deletes the old
//! file (see `cleanup_old`). Unix replaces the file with one atomic rename,
//! and a running process keeps its open inode.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::t3::{hide_window, run_captured};

/// A test run of the new exe prints only its version.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

fn stem(exe: &Path) -> String {
    exe.file_stem().map_or_else(
        || "kifune".to_string(),
        |s| s.to_string_lossy().into_owned(),
    )
}

fn sibling(exe: &Path, name: String) -> PathBuf {
    exe.with_file_name(name)
}

/// `<dir>/<stem>.old.exe`, the renamed exe on Windows.
pub fn old_path(exe: &Path) -> PathBuf {
    sibling(exe, format!("{}.old.exe", stem(exe)))
}

/// The staged new exe next to `exe`. Windows needs the `.exe` suffix to
/// run the test probe.
pub fn staged_path(exe: &Path) -> PathBuf {
    if cfg!(windows) {
        sibling(exe, format!("{}.new.exe", stem(exe)))
    } else {
        sibling(exe, format!(".{}.new-{}", stem(exe), std::process::id()))
    }
}

/// Writes the new exe next to `exe`, with mode 755 on Unix.
pub fn stage(exe: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let path = staged_path(exe);
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o755);
    }
    let written = options.open(&path).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = fs::remove_file(&path);
        return Err(Error::Config(format!(
            "self-update: cannot write {}: {e}. Check that you can write to {}",
            path.display(),
            exe.parent()
                .map_or_else(String::new, |p| p.display().to_string())
        )));
    }
    Ok(path)
}

/// Runs `staged --version` and checks that it prints `kifune <version>`.
/// It catches a broken download before the swap.
pub fn probe(staged: &Path) -> Result<String> {
    let mut cmd = std::process::Command::new(staged);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    hide_window(&mut cmd);
    let out = run_captured(cmd, PROBE_TIMEOUT)
        .map_err(|e| Error::Config(format!("self-update: the new exe does not run: {e}")))?
        .ok_or_else(|| Error::Config("self-update: the new exe did not answer --version".into()))?;
    let text = out.stdout.trim().to_string();
    if !out.status.success() || !text.starts_with("kifune ") {
        return Err(Error::Config(format!(
            "self-update: the new exe printed {text:?} for --version, not kifune <version>"
        )));
    }
    Ok(text)
}

/// Moves `staged` over `exe`. On Windows it returns the path of the old
/// exe, which the next start deletes.
pub fn swap(exe: &Path, staged: &Path) -> Result<Option<PathBuf>> {
    let fail = |what: &str, e: std::io::Error| {
        let _ = fs::remove_file(staged);
        Error::Config(format!(
            "self-update: cannot {what}: {e}. kifune changed nothing"
        ))
    };
    if !cfg!(windows) {
        fs::rename(staged, exe).map_err(|e| fail(&format!("replace {}", exe.display()), e))?;
        return Ok(None);
    }
    let old = old_path(exe);
    clear_old(&old).map_err(|e| fail(&format!("move {} out of the way", old.display()), e))?;
    fs::rename(exe, &old).map_err(|e| fail(&format!("rename {}", exe.display()), e))?;
    if let Err(e) = fs::rename(staged, exe) {
        // Put the old exe back, so kifune still starts.
        let back = fs::rename(&old, exe);
        let _ = fs::remove_file(staged);
        let note = match back {
            Ok(()) => "kifune changed nothing".to_string(),
            Err(b) => format!("the old exe is at {} ({b})", old.display()),
        };
        return Err(Error::Config(format!(
            "self-update: cannot move the new exe into {}: {e}. {note}",
            exe.display()
        )));
    }
    Ok(Some(old))
}

/// Removes an old exe from an earlier update. A process that still runs it
/// blocks the delete, so the file then moves to a unique name.
fn clear_old(old: &Path) -> std::io::Result<()> {
    if !old.exists() || fs::remove_file(old).is_ok() {
        return Ok(());
    }
    let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_nanos());
    let exe_stem = old
        .file_name()
        .map(|n| n.to_string_lossy().trim_end_matches(".old.exe").to_string())
        .unwrap_or_default();
    let unique = old.with_file_name(format!("{exe_stem}.old-{}-{nanos}.exe", std::process::id()));
    fs::rename(old, unique)
}

/// Deletes `<stem>.old.exe` and `<stem>.old-*.exe` next to `exe`. A file
/// that a running process holds stays until a later start. It prints
/// nothing, because stdout is the MCP channel of `kifune mcp`.
pub fn cleanup_old_next_to(exe: &Path) {
    let _ = fs::remove_file(old_path(exe));
    let (Some(dir), prefix) = (exe.parent(), format!("{}.old-", stem(exe))) else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix) && name.ends_with(".exe") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("kifune-replace-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_follow_the_exe_stem() {
        let exe = Path::new("/bin/kifune.exe");
        assert_eq!(old_path(exe), Path::new("/bin/kifune.old.exe"));
        if cfg!(windows) {
            assert_eq!(staged_path(exe), Path::new("/bin/kifune.new.exe"));
        }
    }

    #[test]
    fn swap_moves_the_new_file_in_and_cleanup_removes_the_old() {
        let dir = temp_dir("swap");
        let exe = dir.join(if cfg!(windows) {
            "kifune.exe"
        } else {
            "kifune"
        });
        fs::write(&exe, b"old").unwrap();
        fs::write(dir.join("kifune.old-1-2.exe"), b"older").unwrap();
        let staged = stage(&exe, b"new").unwrap();
        let old = swap(&exe, &staged).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert!(!staged.exists());
        if cfg!(windows) {
            let old = old.unwrap();
            assert_eq!(fs::read(&old).unwrap(), b"old");
            cleanup_old_next_to(&exe);
            assert!(!old.exists());
            assert!(!dir.join("kifune.old-1-2.exe").exists());
        } else {
            assert!(old.is_none());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
