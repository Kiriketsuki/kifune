//! The state of the local machine when `up` starts: the load, the free RAM
//! and the busy slots of the heavy-job governor.
//!
//! Each read can fail, and a failed read gives `None`. A stats line must
//! never fail an `up`. Linux reads all three. macOS reads the load.
//! Windows reads the free RAM.

/// The governor slot dir under the home dir. `heavy.sh` takes `flock -n`
/// on `slots/slot.<n>` while a heavy job runs. The governor dir also holds
/// other locks, such as `browser.lock.3`, which are not heavy slots.
#[cfg(target_os = "linux")]
const GOVERNOR_SLOTS_DIR: &str = ".local/share/agent-governor/slots";

/// The name of each slot file is this prefix plus a number.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const SLOT_PREFIX: &str = "slot.";

/// The machine fields of one `up` line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    /// The 1 minute load average, times 100. An integer keeps `Eq` on the
    /// event types and gives exact JSON.
    pub load_1m_x100: Option<u32>,
    /// The RAM that a new job can use, in MiB.
    pub free_ram_mib: Option<u64>,
    /// The governor slots that a heavy job holds. `None` when the slot dir
    /// does not exist or kifune cannot read the locks.
    pub governor_busy: Option<u32>,
    /// The governor slot files. `None` when the slot dir does not exist.
    pub governor_slots: Option<u32>,
}

impl Machine {
    /// Reads the machine state now.
    pub fn sample() -> Machine {
        let (governor_busy, governor_slots) = governor();
        Machine {
            load_1m_x100: load_1m_x100(),
            free_ram_mib: free_ram_mib(),
            governor_busy,
            governor_slots,
        }
    }
}

/// Converts a load average to hundredths. A bad value gives `None`.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn to_x100(load: f64) -> Option<u32> {
    if !load.is_finite() || load < 0.0 {
        return None;
    }
    // The cast saturates, and no real load comes near u32::MAX / 100.
    Some((load * 100.0).round() as u32)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn load_1m_x100() -> Option<u32> {
    let mut loads = [0.0f64; 1];
    // SAFETY: `loads` is a valid, writable array of one double, and the
    // call writes at most `nelem` values into it.
    let n = unsafe { libc::getloadavg(loads.as_mut_ptr(), 1) };
    if n < 1 {
        return None;
    }
    to_x100(loads[0])
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn load_1m_x100() -> Option<u32> {
    None
}

#[cfg(target_os = "linux")]
fn free_ram_mib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    parse_mem_available(&text)
}

#[cfg(windows)]
fn free_ram_mib() -> Option<u64> {
    windows::avail_phys_bytes().map(|b| b / (1024 * 1024))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn free_ram_mib() -> Option<u64> {
    None
}

/// Reads `MemAvailable` from `/proc/meminfo` text, in MiB.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_mem_available(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib / 1024)
}

/// Returns the busy slots and the total slots of the governor.
#[cfg(target_os = "linux")]
fn governor() -> (Option<u32>, Option<u32>) {
    let Some(home) = std::env::var_os("HOME") else {
        return (None, None);
    };
    governor_in(&std::path::Path::new(&home).join(GOVERNOR_SLOTS_DIR))
}

#[cfg(not(target_os = "linux"))]
fn governor() -> (Option<u32>, Option<u32>) {
    (None, None)
}

/// Returns the busy slots and the total slots in the slot dir `dir`. Both
/// are `None` when `dir` does not exist. The busy count is `None` when
/// kifune cannot read `/proc/locks`. It takes no lock itself, so it never
/// delays a job.
#[cfg(target_os = "linux")]
fn governor_in(dir: &std::path::Path) -> (Option<u32>, Option<u32>) {
    let Some(slots) = slot_inodes(dir) else {
        return (None, None);
    };
    let locks = std::fs::read_to_string("/proc/locks").ok();
    count_slots(&slots, locks.as_deref())
}

/// Returns the busy slots and the total slots for the slot inodes `slots`
/// and the `/proc/locks` text `locks`. The busy count is `None` when
/// `locks` is `None`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn count_slots(slots: &[u64], locks: Option<&str>) -> (Option<u32>, Option<u32>) {
    let total = u32::try_from(slots.len()).unwrap_or(u32::MAX);
    let busy = locks.map(|text| {
        let held = locked_inodes(text);
        let n = slots.iter().filter(|i| held.contains(i)).count();
        u32::try_from(n).unwrap_or(u32::MAX)
    });
    (busy, Some(total))
}

/// Returns the inode of each regular file `slot.<n>` in `dir`, or `None`
/// when kifune cannot read `dir`. It matches the inode only, because on
/// btrfs the device in `/proc/locks` differs from `st_dev`.
#[cfg(target_os = "linux")]
fn slot_inodes(dir: &std::path::Path) -> Option<Vec<u64>> {
    use std::os::unix::fs::MetadataExt;

    let entries = std::fs::read_dir(dir).ok()?;
    let inodes = entries
        .filter_map(Result::ok)
        .filter(|e| is_slot_name(&e.file_name().to_string_lossy()))
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.ino())
        .collect();
    Some(inodes)
}

/// True for `slot.<n>`, where `n` is one or more ASCII digits.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_slot_name(name: &str) -> bool {
    name.strip_prefix(SLOT_PREFIX)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Returns the inode of each held `FLOCK` line in `/proc/locks` text. A
/// line such as `1: FLOCK  ADVISORY  WRITE 1234 00:1a:5678 0 EOF` holds the
/// lock. A line with `->` waits for one, so it does not count.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn locked_inodes(text: &str) -> Vec<u64> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.get(1) != Some(&"FLOCK") {
                return None;
            }
            f.get(5)?.rsplit(':').next()?.parse().ok()
        })
        .collect()
}

/// Windows reports the free RAM through `GlobalMemoryStatusEx`.
#[cfg(windows)]
mod windows {
    /// The layout of the Win32 `MEMORYSTATUSEX` struct. kifune reads one
    /// field, and the rest only fill the layout.
    #[repr(C)]
    #[allow(dead_code)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }

    pub fn avail_phys_bytes() -> Option<u64> {
        let mut status = MemoryStatusEx {
            // The struct is 64 bytes, so the cast never truncates.
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        // SAFETY: `status` is a valid, writable struct with the Win32
        // layout, and `length` holds its size as the call requires. The
        // call writes only into it.
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        (ok != 0).then_some(status.avail_phys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_hundredths() {
        assert_eq!(to_x100(1.234), Some(123));
        assert_eq!(to_x100(0.0), Some(0));
        assert_eq!(to_x100(-1.0), None);
        assert_eq!(to_x100(f64::NAN), None);
    }

    #[test]
    fn mem_available() {
        let text = "MemTotal:       32000000 kB\nMemFree:  100 kB\nMemAvailable:   2097152 kB\n";
        assert_eq!(parse_mem_available(text), Some(2048));
        assert_eq!(parse_mem_available("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn lock_lines() {
        let text = "\
1: FLOCK  ADVISORY  WRITE 1234 00:1a:5678 0 EOF
1: -> FLOCK  ADVISORY  WRITE 999 00:1a:5678 0 EOF
2: POSIX  ADVISORY  WRITE 4321 00:1a:91 0 EOF
3: FLOCK  ADVISORY  READ 77 fd:01:42 0 EOF
";
        assert_eq!(locked_inodes(text), vec![5678, 42]);
    }

    #[test]
    fn sample_never_panics() {
        let m = Machine::sample();
        if cfg!(windows) {
            assert_eq!(m.load_1m_x100, None);
            assert_eq!((m.governor_busy, m.governor_slots), (None, None));
        }
        if cfg!(target_os = "linux") {
            assert!(m.free_ram_mib.is_some());
        }
    }

    #[test]
    fn slot_names() {
        assert!(is_slot_name("slot.1"));
        assert!(is_slot_name("slot.12"));
        assert!(!is_slot_name("slot."));
        assert!(!is_slot_name("slot.1.bak"));
        assert!(!is_slot_name("browser.lock.3"));
        assert!(!is_slot_name(".git"));
    }

    #[test]
    fn count_slots_from_lock_text() {
        let text = "1: FLOCK  ADVISORY  WRITE 1234 00:1a:11 0 EOF
2: FLOCK  ADVISORY  WRITE 1235 00:1a:13 0 EOF
2: -> FLOCK  ADVISORY  WRITE 999 00:1a:10 0 EOF
3: POSIX  ADVISORY  WRITE 4321 00:1a:12 0 EOF
4: FLOCK  ADVISORY  WRITE 77 00:1a:99 0 EOF
";
        let slots = [10, 11, 12, 13, 14];
        assert_eq!(count_slots(&slots, Some(text)), (Some(2), Some(5)));
        assert_eq!(count_slots(&slots, Some("")), (Some(0), Some(5)));
        assert_eq!(count_slots(&slots, None), (None, Some(5)));
        assert_eq!(count_slots(&[], Some(text)), (Some(0), Some(0)));
    }

    /// Takes `flock -n` on `file`, as `heavy.sh` does.
    #[cfg(target_os = "linux")]
    fn hold(file: &std::fs::File) {
        flock(file, libc::LOCK_EX | libc::LOCK_NB);
    }

    /// Releases the lock on `file`. `LOCK_UN` removes the lock from the
    /// open file description. A child that another test forks in the same
    /// process holds a copy of the fd until it runs `exec`, so a plain
    /// close can leave the lock in place for a short time.
    #[cfg(target_os = "linux")]
    fn release(file: &std::fs::File) {
        flock(file, libc::LOCK_UN);
    }

    #[cfg(target_os = "linux")]
    fn flock(file: &std::fs::File, op: libc::c_int) {
        use std::os::unix::io::AsRawFd;

        // SAFETY: the fd is open for the life of `file`.
        let rc = unsafe { libc::flock(file.as_raw_fd(), op) };
        assert_eq!(rc, 0);
    }

    /// Returns the `/proc/locks` lines of this process only. A lock of
    /// another process on another file system can share an inode number
    /// with a test file, so the test drops those lines.
    #[cfg(target_os = "linux")]
    fn own_locks() -> String {
        let pid = std::process::id().to_string();
        std::fs::read_to_string("/proc/locks")
            .unwrap()
            .lines()
            .filter(|l| l.split_whitespace().nth(4) == Some(pid.as_str()))
            .map(|l| {
                format!(
                    "{l}
"
                )
            })
            .collect()
    }

    /// Builds the real layout: `slots/slot.1` to `slots/slot.5`, and a held
    /// browser lock and dot dirs in the governor dir. It reads the real
    /// locks of this process, so it checks the inode match end to end.
    #[cfg(target_os = "linux")]
    #[test]
    fn governor_counts_only_held_slot_files() {
        use std::fs::{File, create_dir_all, remove_dir_all};

        let gov = std::env::temp_dir().join(format!("kifune-gov-{}", std::process::id()));
        let slots = gov.join("slots");
        create_dir_all(&slots).unwrap();
        for d in [".git", ".codex", ".agents", ".aws"] {
            create_dir_all(gov.join(d)).unwrap();
        }
        let browser = File::create(gov.join("browser.lock.3")).unwrap();
        hold(&browser);
        let files: Vec<File> = (1..=5)
            .map(|i| File::create(slots.join(format!("slot.{i}"))).unwrap())
            .collect();
        let stray = File::create(slots.join("browser.lock.3")).unwrap();
        hold(&stray);
        let inodes = slot_inodes(&slots).unwrap();
        let count = || count_slots(&inodes, Some(own_locks().as_str()));
        assert_eq!(count(), (Some(0), Some(5)));
        for f in &files[..3] {
            hold(f);
        }
        assert_eq!(count(), (Some(3), Some(5)));
        for f in &files[..3] {
            release(f);
        }
        assert_eq!(count(), (Some(0), Some(5)));
        drop(files);
        remove_dir_all(&gov).unwrap();
        assert_eq!(governor_in(&slots), (None, None));
    }
}
