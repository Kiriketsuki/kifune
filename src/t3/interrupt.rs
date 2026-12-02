//! Kills the process groups of tree runs when kifune gets SIGINT (#23).
//!
//! `run_captured_tree` puts each child in a new process group, so a
//! timeout can kill every process that the child starts. That group is
//! not the terminal foreground group, so a Ctrl+C never reaches it. This
//! module keeps the group ids of the live tree runs. Its SIGINT handler
//! kills each group, then lets the default SIGINT end kifune.
//!
//! The handler uses only atomics, `kill`, `signal` and `raise`. All of
//! them are async-signal-safe.

#[cfg(unix)]
mod imp {
    use std::sync::Once;
    use std::sync::atomic::{AtomicI32, Ordering};

    /// The most tree runs that the handler tracks at once. kifune runs a
    /// few gh calls at a time, so 32 leaves room. A run that finds no free
    /// slot still runs. Ctrl+C then does not reach its group, as before.
    const SLOTS: usize = 32;
    /// Zero marks a free slot. Pid 0 and 1 never lead a tree run.
    const FREE: i32 = 0;

    static GROUPS: [AtomicI32; SLOTS] = [const { AtomicI32::new(FREE) }; SLOTS];
    static INSTALL: Once = Once::new();

    extern "C" fn on_sigint(_sig: libc::c_int) {
        for slot in &GROUPS {
            let pgid = slot.load(Ordering::SeqCst);
            // `kill(0)` and `kill(-1)` reach kifune's own group and every
            // process. Only a real group id passes this check.
            if pgid > 1 {
                // SAFETY: `kill` is async-signal-safe and takes integers.
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
        // SAFETY: `signal` and `raise` are async-signal-safe. The default
        // SIGINT ends kifune with the same status as before this handler.
        unsafe {
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::raise(libc::SIGINT);
        }
    }

    /// Installs the handler once. A process that started with SIGINT
    /// ignored keeps it ignored, so a `nohup` run does not change.
    fn install() {
        INSTALL.call_once(|| {
            let handler = on_sigint as extern "C" fn(libc::c_int) as libc::sighandler_t;
            // SAFETY: `signal` swaps a plain handler address. The handler
            // above is async-signal-safe.
            unsafe {
                let old = libc::signal(libc::SIGINT, handler);
                if old == libc::SIG_IGN {
                    libc::signal(libc::SIGINT, libc::SIG_IGN);
                }
            }
        });
    }

    /// Holds one group id in the table. Drop frees the slot.
    pub struct Guard(Option<usize>);

    /// Records the group that `pid` leads, until the guard drops.
    pub fn track(pid: u32) -> Guard {
        install();
        let Ok(pgid) = i32::try_from(pid) else {
            return Guard(None);
        };
        if pgid <= 1 {
            return Guard(None);
        }
        let index = GROUPS.iter().position(|slot| {
            slot.compare_exchange(FREE, pgid, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        });
        Guard(index)
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(i) = self.0 {
                GROUPS[i].store(FREE, Ordering::SeqCst);
            }
        }
    }
}

#[cfg(not(unix))]
mod imp {
    /// Windows does not need the table. `taskkill /T` handles timeouts,
    /// and Ctrl+C there stays out of scope for #23.
    pub struct Guard;

    pub fn track(_pid: u32) -> Guard {
        Guard
    }
}

pub use imp::track;
