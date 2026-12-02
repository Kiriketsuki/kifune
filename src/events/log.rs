//! The file side of the event log: append, rotate and read.
//!
//! Appends hold the state lock. A torn line from a crash never joins the
//! next line, and the reader skips any line that is not whole UTF-8 JSON.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{EVENT_VERSION, Event, utc_offset_minutes};
use crate::error::{Result, redact};
use crate::state::{self, Store};

/// The log file name in the data dir, next to `state.json`.
pub const EVENTS_FILE: &str = "events.jsonl";

/// The rotated log. `kifune stats` reads it before `events.jsonl`.
pub const OLD_EVENTS_FILE: &str = "events.jsonl.1";

/// The log rolls over to `events.jsonl.1` at this size. A line is about
/// 500 bytes, so the two files hold about 40,000 events.
pub const ROTATE_AT: u64 = 10 * 1024 * 1024;

/// How many times `record` tries one append.
const APPEND_TRIES: u32 = 3;
const APPEND_RETRY_WAIT: Duration = Duration::from_millis(100);

/// Returns the log path in the data dir of `store`.
pub fn path(store: &Store) -> PathBuf {
    store.dir().join(EVENTS_FILE)
}

/// Returns the rotated log path in the data dir of `store`.
pub fn old_path(store: &Store) -> PathBuf {
    store.dir().join(OLD_EVENTS_FILE)
}

/// Appends one line under the state lock. The caller must not hold the
/// lock, because the lock is not re-entrant.
///
/// The time stamp comes from inside the lock, so the order of the lines
/// matches the order of `at`. A reaper line can then never carry an
/// earlier `at` than a CLI line that it follows.
pub fn append(store: &Store, event: &Event) -> Result<()> {
    append_with_limit(store, event, ROTATE_AT)
}

fn append_with_limit(store: &Store, event: &Event, limit: u64) -> Result<()> {
    let file = path(store);
    let old = old_path(store);
    state::with_lock(&store.lock_path(), || {
        let at = crate::reaper::now_secs();
        let stamped = Event {
            at,
            tz_offset_min: utc_offset_minutes(at),
            ..event.clone()
        };
        let line = serde_json::to_string(&stamped)? + "\n";
        // On Windows an antivirus scan or the indexer can hold the file
        // open, and the rename then fails. The line still goes into the
        // current file, and the next append tries the rotation again.
        if let Err(e) = rotate_if_full(&file, &old, limit) {
            crate::stderr_line!(
                "kifune: cannot roll over the stats log, it keeps growing: {}",
                redact(&e.to_string())
            );
        }
        append_line(&file, line.as_bytes())
    })
}

/// Appends `event` and reports a failure on stderr. It tries three times,
/// because a lost line loses a cost for good. The caller has already
/// deleted the sandbox, so the retries never delay a delete. A lost stats
/// line must never stop a delete or an `up`, so this returns nothing.
pub fn record(store: &Store, event: &Event) {
    let mut last = None;
    for attempt in 1..=APPEND_TRIES {
        match append(store, event) {
            Ok(()) => return,
            Err(e) => last = Some(e),
        }
        if attempt < APPEND_TRIES {
            std::thread::sleep(APPEND_RETRY_WAIT);
        }
    }
    if let Some(e) = last {
        crate::stderr_line!(
            "kifune: cannot write the stats log: {}",
            redact(&e.to_string())
        );
    }
}

/// Moves a full log to `events.jsonl.1`. The move replaces an older
/// rotated file.
fn rotate_if_full(file: &Path, old: &Path, limit: u64) -> Result<()> {
    match fs::metadata(file) {
        Ok(m) if m.len() >= limit => Ok(fs::rename(file, old)?),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Appends `bytes`. When a crash left a torn last line with no newline,
/// this writes the newline first, so the new line stays whole.
fn append_line(file: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(file)?;
    if !ends_with_newline(&mut f)? {
        f.write_all(b"\n")?;
    }
    f.write_all(bytes)?;
    f.flush()?;
    Ok(())
}

/// True for an empty file or a file whose last byte is a newline.
fn ends_with_newline(f: &mut File) -> Result<bool> {
    if f.metadata()?.len() == 0 {
        return Ok(true);
    }
    f.seek(SeekFrom::End(-1))?;
    let mut last = [0u8; 1];
    f.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

/// How many times `read_dir` tries to read both files with no rotation
/// in between.
const READ_TRIES: u32 = 3;

/// The events of both log files, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRead {
    pub events: Vec<Event>,
    /// True when `events.jsonl.1` exists. The log has rolled over at least
    /// once, so a second roll-over can already have dropped older events.
    pub rotated: bool,
}

/// Reads the rotated log, then the current log, from the data dir `dir`.
///
/// It takes no lock, so a stats read never writes to a log file. A
/// rotation between the two reads would move the current file to `.1`
/// after `.1` was read, and its events would be lost from this read. The
/// rotation always changes the size or the time of `.1`, so `read_dir`
/// checks `.1` before and after and reads again when it changed.
pub fn read_dir(dir: &Path) -> Result<LogRead> {
    let old = dir.join(OLD_EVENTS_FILE);
    let mut last = None;
    for _ in 0..READ_TRIES {
        let before = file_stamp(&old);
        let events: Vec<Event> = read(&old)?
            .into_iter()
            .chain(read(&dir.join(EVENTS_FILE))?)
            .collect();
        let after = file_stamp(&old);
        let read = LogRead {
            events,
            rotated: after.is_some(),
        };
        if before == after {
            return Ok(read);
        }
        last = Some(read);
    }
    Ok(last.unwrap_or(LogRead {
        events: Vec::new(),
        rotated: false,
    }))
}

/// The size and the time of a file, or `None` when it does not exist.
fn file_stamp(file: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    fs::metadata(file)
        .ok()
        .map(|m| (m.len(), m.modified().ok()))
}

/// Reads every line that this kifune understands, one line at a time. A
/// missing file gives an empty list. A line that is not UTF-8, does not
/// parse, or has another version is skipped, so a torn line from a crash
/// never blocks the stats.
pub fn read(file: &Path) -> Result<Vec<Event>> {
    let f = match File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut events = Vec::new();
    for chunk in BufReader::new(f).split(b'\n') {
        if let Some(e) = std::str::from_utf8(&chunk?).ok().and_then(parse_line) {
            events.push(e);
        }
    }
    Ok(events)
}

/// Parses log text. See `read` for the lines it skips.
pub fn parse(text: &str) -> Vec<Event> {
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<Event> {
    if line.trim().is_empty() {
        return None;
    }
    serde_json::from_str::<Event>(line)
        .ok()
        .filter(|e| e.v == EVENT_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::tests::down_event;

    fn temp_store(tag: &str) -> (PathBuf, Store) {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "kifune-events-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        (dir.clone(), Store::open(&dir))
    }

    #[test]
    fn append_then_read_round_trips() {
        let (dir, store) = temp_store("round");
        append(&store, &down_event()).unwrap();
        append(&store, &down_event()).unwrap();
        assert_eq!(read(&path(&store)).unwrap().len(), 2);
        assert!(!store.lock_path().exists(), "the lock is released");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn append_after_a_torn_line_keeps_the_new_line() {
        let (dir, store) = temp_store("torn");
        let good = serde_json::to_string(&down_event()).unwrap();
        fs::write(path(&store), &good[..good.len() / 2]).unwrap();
        append(&store, &down_event()).unwrap();
        let got = read(&path(&store)).unwrap();
        assert_eq!(
            got.len(),
            1,
            "the torn half is skipped, the new line is whole"
        );
        assert_eq!(got[0].body, down_event().body);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_line_with_bad_utf8_is_skipped_not_fatal() {
        let (dir, store) = temp_store("utf8");
        let good = serde_json::to_string(&down_event()).unwrap();
        let mut bytes = good.as_bytes().to_vec();
        bytes.extend_from_slice(b"\n{\"v\":1,\"repo\":\"\xE2\x82\n");
        bytes.extend_from_slice(good.as_bytes());
        bytes.push(b'\n');
        fs::write(path(&store), bytes).unwrap();
        assert_eq!(read(&path(&store)).unwrap().len(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_full_log_rotates_and_read_dir_reads_both() {
        let (dir, store) = temp_store("rotate");
        for _ in 0..3 {
            append_with_limit(&store, &down_event(), 1).unwrap();
        }
        assert!(old_path(&store).exists());
        assert_eq!(read(&path(&store)).unwrap().len(), 1);
        let both = read_dir(&dir).unwrap();
        assert_eq!(both.events.len(), 2, "one rotated file is kept");
        assert!(both.rotated);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_rotation_still_appends() {
        let (dir, store) = temp_store("rotfail");
        append(&store, &down_event()).unwrap();
        // A non-empty directory in place of `events.jsonl.1` makes the
        // rename fail on every OS, like a file that another process holds.
        fs::create_dir_all(old_path(&store)).unwrap();
        fs::write(old_path(&store).join("held"), "x").unwrap();
        append_with_limit(&store, &down_event(), 1).unwrap();
        append_with_limit(&store, &down_event(), 1).unwrap();
        assert_eq!(read(&path(&store)).unwrap().len(), 3, "no line is lost");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_dir_without_a_rotation_is_not_rotated() {
        let (dir, store) = temp_store("norot");
        append(&store, &down_event()).unwrap();
        let got = read_dir(&dir).unwrap();
        assert_eq!((got.events.len(), got.rotated), (1, false));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn append_stamps_the_time_inside_the_lock() {
        let (dir, store) = temp_store("stamp");
        let before = crate::reaper::now_secs();
        append(&store, &down_event()).unwrap();
        let got = read(&path(&store)).unwrap();
        assert!(got[0].at >= before, "{} < {before}", got[0].at);
        fs::remove_dir_all(&dir).unwrap();
    }
}
