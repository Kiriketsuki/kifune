//! Whether a standard stream is a Windows console.
//!
//! `GetConsoleMode` works only on a console handle. It fails on a pipe,
//! a file and the pseudo terminal of Git Bash (mintty).

#[cfg(windows)]
fn is_console(handle: std::os::windows::io::RawHandle) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
    }
    let mut mode = 0u32;
    // SAFETY: the handle comes from a live standard stream of this
    // process, and `mode` is a valid place for one u32. The call only
    // reads the mode.
    unsafe { GetConsoleMode(handle.cast(), &mut mode) != 0 }
}

/// True when stdin is a Windows console. Always false on other systems.
pub fn stdin_is_console() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        is_console(std::io::stdin().as_raw_handle())
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// True when stdout is a Windows console. Always false on other systems.
pub fn stdout_is_console() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        is_console(std::io::stdout().as_raw_handle())
    }
    #[cfg(not(windows))]
    {
        false
    }
}
