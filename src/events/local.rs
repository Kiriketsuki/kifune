//! The local UTC offset, with no time zone crate.
//!
//! std has no local time. kifune needs only the offset at one instant, so
//! it asks the OS directly: `localtime_r` on Unix and
//! `GetTimeZoneInformation` on Windows. A failed call gives 0, which reads
//! the time as UTC. A wrong hour on a punch card is harmless, and a stats
//! line must never fail an `up` or a `down`.

/// The largest real UTC offset is 14 hours. A larger value is a bad read.
const MAX_OFFSET_MIN: i32 = 14 * 60;

/// Returns the local UTC offset in minutes at unix time `at`. East of UTC
/// is positive.
pub fn utc_offset_minutes(at: u64) -> i32 {
    let raw = os_offset_minutes(at);
    if raw.abs() > MAX_OFFSET_MIN { 0 } else { raw }
}

#[cfg(unix)]
fn os_offset_minutes(at: u64) -> i32 {
    let Ok(t) = libc::time_t::try_from(at) else {
        return 0;
    };
    // SAFETY: `tm` is plain old data, so a zeroed value is valid.
    // `localtime_r` is the thread-safe form, and it writes only into `tm`.
    // It returns null on failure, which this code checks.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        i32::try_from(tm.tm_gmtoff / 60).unwrap_or(0)
    }
}

#[cfg(windows)]
fn os_offset_minutes(_at: u64) -> i32 {
    windows::current_offset_minutes()
}

#[cfg(not(any(unix, windows)))]
fn os_offset_minutes(_at: u64) -> i32 {
    0
}

/// Windows reports the zone bias, not the offset at an instant. kifune
/// writes each event at the time it happens, so the current bias is the
/// right one.
#[cfg(windows)]
mod windows {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        parts: [u16; 8],
    }

    /// The layout of the Win32 `TIME_ZONE_INFORMATION` struct.
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: SystemTime,
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: SystemTime,
        daylight_bias: i32,
    }

    const TIME_ZONE_ID_STANDARD: u32 = 1;
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    const TIME_ZONE_ID_INVALID: u32 = u32::MAX;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }

    /// UTC equals local time plus the bias, so the offset is minus the sum.
    pub fn current_offset_minutes() -> i32 {
        let mut info = TimeZoneInformation {
            bias: 0,
            standard_name: [0; 32],
            standard_date: SystemTime::default(),
            standard_bias: 0,
            daylight_name: [0; 32],
            daylight_date: SystemTime::default(),
            daylight_bias: 0,
        };
        // SAFETY: `info` is a valid, writable struct with the Win32 layout.
        // The call writes only into it.
        let id = unsafe { GetTimeZoneInformation(&mut info) };
        let extra = match id {
            TIME_ZONE_ID_INVALID => return 0,
            TIME_ZONE_ID_DAYLIGHT => info.daylight_bias,
            TIME_ZONE_ID_STANDARD => info.standard_bias,
            _ => 0,
        };
        -(info.bias + extra)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_is_in_the_real_range() {
        let off = utc_offset_minutes(1_700_000_000);
        assert!(off.abs() <= MAX_OFFSET_MIN, "{off}");
    }
}
