//! Kills the process groups of tree runs when kifune gets SIGINT, SIGTERM
//! or SIGHUP (#23, #59).
//!
//! `run_captured_tree` puts each child in a new process group, so a
//! timeout can kill every process that the child starts. That group is
//! not the terminal foreground group, so a Ctrl+C never reaches it. This
//! module keeps the group ids of the live tree runs. Its handler kills
//! each group, then lets the default action of the signal end kifune.
//!
//! The handler uses only atomics, `kill`, `signal` and `raise`. All of
//! them are async-signal-safe.

#[cfg(unix)]
mod imp {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};
    use std::sync::Once;
    use std::sync::atomic::{AtomicI32, Ordering};

    /// The most tree runs that the handler tracks at once. kifune runs a
    /// few gh calls at a time, so 32 leaves room. A run that finds no free
    /// slot still runs. A signal then does not reach its group, as before.
    const SLOTS: usize = 32;
    /// Zero marks a free slot. Pid 0 and 1 never lead a tree run.
    const FREE: i32 = 0;
    /// The signals that end kifune and must also end the tracked groups.
    const SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

    static GROUPS: [AtomicI32; SLOTS] = [const { AtomicI32::new(FREE) }; SLOTS];
    static INSTALL: Once = Once::new();

    extern "C" fn on_signal(sig: libc::c_int) {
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
        // action ends kifune with the same status as before this handler.
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
        }
    }

    /// Installs the handler for `sig`, unless `sig` is ignored. The old
    /// disposition is read before any change, so a `nohup` run never has
    /// a window in which the handler can end it. Returns true when the
    /// handler is now in place.
    fn install_for(sig: libc::c_int) -> bool {
        // SAFETY: an all-zero `sigaction` is a valid value. `sigaction`
        // with a null new action only reads the current one into `old`.
        let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
        if unsafe { libc::sigaction(sig, std::ptr::null(), &mut old) } != 0 {
            return false;
        }
        if old.sa_sigaction == libc::SIG_IGN {
            return false;
        }
        // SAFETY: as above. The handler is async-signal-safe. The empty
        // mask and zero flags give the plain `signal` behaviour, except
        // that SA_RESTART keeps a blocking read from failing with EINTR.
        unsafe {
            let mut new: libc::sigaction = std::mem::zeroed();
            new.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            libc::sigemptyset(&mut new.sa_mask);
            new.sa_flags = libc::SA_RESTART;
            libc::sigaction(sig, &new, std::ptr::null_mut()) == 0
        }
    }

    /// Installs the handler once for each signal in `SIGNALS`. A process
    /// that started with a signal ignored keeps it ignored.
    fn install() {
        INSTALL.call_once(|| {
            for sig in SIGNALS {
                install_for(sig);
            }
        });
    }

    /// Holds one group id in the table. Drop frees the slot.
    pub struct Guard(Option<usize>);

    /// Records the group that `pid` leads, until the guard drops.
    fn track(pid: u32) -> Guard {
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

    /// Spawns `cmd` and records the group of the child. The signals in
    /// `SIGNALS` stay blocked on this thread from before the spawn until
    /// the group is in the table. So a signal in that gap waits, and the
    /// handler then finds the group. The standard library keeps the
    /// parent signal mask in the child, so a `pre_exec` hook puts the old
    /// mask back in the child before `exec`. Without it, `gh` and every
    /// process it starts would block these signals.
    ///
    /// The block covers the calling thread only. `kifune mcp` also runs a
    /// reaper thread and pipe drain threads, and the kernel can give a
    /// process signal to one of them. Such a signal still lands in the
    /// gap, which lasts from the fork until `track` returns: a few
    /// microseconds. The handler then misses the new group.
    pub fn spawn_tracked(cmd: &mut Command) -> std::io::Result<(Child, Guard)> {
        install();
        // SAFETY: an all-zero `sigset_t` is valid storage, and
        // `sigemptyset` sets it up before use.
        let mut block: libc::sigset_t = unsafe { std::mem::zeroed() };
        let mut old: libc::sigset_t = unsafe { std::mem::zeroed() };
        // SAFETY: each call gets valid pointers to the sets above.
        let blocked = unsafe {
            libc::sigemptyset(&mut block);
            for sig in SIGNALS {
                libc::sigaddset(&mut block, sig);
            }
            libc::pthread_sigmask(libc::SIG_BLOCK, &block, &mut old) == 0
        };
        if blocked {
            let saved = old;
            // SAFETY: the hook runs in the child between fork and exec.
            // `pthread_sigmask` is async-signal-safe, and `saved` is a
            // plain copy that the hook owns.
            unsafe {
                cmd.pre_exec(move || {
                    libc::pthread_sigmask(libc::SIG_SETMASK, &saved, std::ptr::null_mut());
                    Ok(())
                });
            }
        }
        let spawned = cmd.spawn().map(|child| {
            let guard = track(child.id());
            (child, guard)
        });
        if blocked {
            // SAFETY: `old` holds the mask that the call above saved.
            unsafe {
                libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            }
        }
        spawned
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(i) = self.0 {
                GROUPS[i].store(FREE, Ordering::SeqCst);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn disposition(sig: libc::c_int) -> libc::sighandler_t {
            // SAFETY: a null new action only reads the current one.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(sig, std::ptr::null(), &mut old);
                old.sa_sigaction
            }
        }

        /// SIGUSR2 stands in for SIGHUP under `nohup`. No test sends it.
        #[test]
        fn an_ignored_signal_stays_ignored() {
            // SAFETY: `signal` swaps a plain disposition.
            unsafe { libc::signal(libc::SIGUSR2, libc::SIG_IGN) };
            assert!(!install_for(libc::SIGUSR2));
            assert_eq!(disposition(libc::SIGUSR2), libc::SIG_IGN);
            // SAFETY: as above.
            unsafe { libc::signal(libc::SIGUSR2, libc::SIG_DFL) };
            assert!(install_for(libc::SIGUSR2));
            let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            assert_eq!(disposition(libc::SIGUSR2), handler);
            // SAFETY: as above.
            unsafe { libc::signal(libc::SIGUSR2, libc::SIG_DFL) };
        }

        #[test]
        fn spawn_restores_the_signal_mask() {
            let mut cmd = Command::new("true");
            let (mut child, guard) = spawn_tracked(&mut cmd).unwrap();
            drop(guard);
            child.wait().unwrap();
            // SAFETY: a null new set only reads the current mask.
            let blocked = unsafe {
                let mut now: libc::sigset_t = std::mem::zeroed();
                libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut now);
                SIGNALS.map(|s| libc::sigismember(&now, s))
            };
            assert_eq!(blocked, [0, 0, 0]);
        }

        /// The child must get the old mask back. A child that kept the
        /// blocked mask would not get its own SIGTERM and would exit with 7.
        #[test]
        fn the_child_can_get_the_handled_signals() {
            use std::os::unix::process::ExitStatusExt;

            let mut cmd = Command::new("sh");
            cmd.args(["-c", "kill -TERM $$; exit 7"]);
            // A runner can start the tests with SIGTERM ignored, and the
            // child then inherits that. This resets it to the default.
            // SAFETY: `signal` is async-signal-safe and touches no Rust
            // state.
            unsafe {
                cmd.pre_exec(|| {
                    libc::signal(libc::SIGTERM, libc::SIG_DFL);
                    Ok(())
                });
            }
            let (mut child, guard) = spawn_tracked(&mut cmd).unwrap();
            let status = child.wait().unwrap();
            drop(guard);
            assert_eq!(status.signal(), Some(libc::SIGTERM), "{status:?}");
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use std::process::{Child, Command};

    /// Windows does not need the table. `taskkill /T` handles timeouts,
    /// and Ctrl+C there stays out of scope for #23.
    pub struct Guard;

    pub fn spawn_tracked(cmd: &mut Command) -> std::io::Result<(Child, Guard)> {
        cmd.spawn().map(|child| (child, Guard))
    }
}

pub use imp::spawn_tracked;
