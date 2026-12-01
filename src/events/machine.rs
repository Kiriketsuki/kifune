//! The state of the local machine when `up` starts: the load, the free RAM
//! and the busy slots of the heavy-job governor.
//!
//! Each read can fail, and a failed read gives `None`. A stats line must
//! never fail an `up`. Linux reads all three. macOS reads the load.
//! Windows reads the free RAM.

/// The governor dir under the home dir. It holds one lock file per slot,
/// and a heavy job holds a `flock` on its slot while it runs.
#[cfg(target_os = "linux")]
const GOVERNOR_DIR: &str = ".local/share/agent-governor";

/// The machine fields of one `up` line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Machine {
    /// The 1 minute load average, times 100. An integer keeps `Eq` on the
    /// event types and gives exact JSON.
    pub load_1m_x100: Option<u32>,
    /// The RAM that a new job can use, in MiB.
    pub free_ram_mib: Option<u64>,
    /// The governor slots that a heavy job holds. `None` when the governor
    /// dir does not exist or kifune cannot read the locks.
    pub governor_busy: Option<u32>,
}

impl Machine {
    /// Reads the machine state now.
    pub fn sample() -> Machine {
        Machine {
            load_1m_x100: load_1m_x100(),
            free_ram_mib: free_ram_mib(),
            governor_busy: governor_busy(),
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

#[cfg(target_os = "linux")]
fn governor_busy() -> Option<u32> {
    let home = std::env::var_os("HOME")?;
    let dir = std::path::Path::new(&home).join(GOVERNOR_DIR);
    busy_slots(&dir)
}

#[cfg(not(target_os = "linux"))]
fn governor_busy() -> Option<u32> {
    None
}

/// Counts the files in `dir` that a process holds a `flock` on. It reads
/// `/proc/locks` and takes no lock itself, so it never delays a job.
#[cfg(target_os = "linux")]
fn busy_slots(dir: &std::path::Path) -> Option<u32> {
    if !dir.is_dir() {
        return None;
    }
    let locks = std::fs::read_to_string("/proc/locks").ok()?;
    Some(count_locked(dir, &locked_inodes(&locks)))
}

/// Counts the regular files in `dir` whose inode is in `inodes`. It
/// matches the inode only. On btrfs the device in `/proc/locks` differs
/// from `st_dev`, so a device match would count nothing.
#[cfg(target_os = "linux")]
fn count_locked(dir: &std::path::Path, inodes: &[u64]) -> u32 {
    use std::os::unix::fs::MetadataExt;

    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let n = entries
        .filter_map(|e| e.ok()?.metadata().ok())
        .filter(|m| m.is_file() && inodes.contains(&m.ino()))
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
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
            assert_eq!(m.governor_busy, None);
        }
        if cfg!(target_os = "linux") {
            assert!(m.free_ram_mib.is_some());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn busy_slots_counts_held_flocks() {
        use std::os::unix::io::AsRawFd;

        let dir = std::env::temp_dir().join(format!("kifune-gov-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let held = std::fs::File::create(dir.join("slot.0")).unwrap();
        std::fs::File::create(dir.join("slot.1")).unwrap();
        assert_eq!(busy_slots(&dir), Some(0));
        // SAFETY: the fd is open for the life of `held`.
        let rc = unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        assert_eq!(rc, 0);
        assert_eq!(busy_slots(&dir), Some(1));
        drop(held);
        assert_eq!(busy_slots(&dir), Some(0));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(busy_slots(&dir), None);
    }
}
