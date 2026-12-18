//! The local time zone's offset from UTC, for local calendar dates
//! (usage statistics count days and streaks in the user's own days).
//!
//! The only platform code for time: `localtime_r` on Linux, Windows'
//! `SystemTimeToTzSpecificLocalTime` (which applies the daylight saving rule
//! in force on that date). Unknown: 0 (UTC).

/// Seconds east of UTC that local time is at `unix` (seconds since the
/// epoch), daylight saving time included.
pub fn offset_at(unix: i64) -> i64 {
    imp::offset_at(unix).filter(|o| o.abs() <= 18 * 3600).unwrap_or(0)
}

#[cfg(unix)]
mod imp {
    pub fn offset_at(unix: i64) -> Option<i64> {
        // `time_t` is 32 bits on some Unix targets, so the conversion is kept.
        #[allow(clippy::useless_conversion)]
        let t: libc::time_t = unix.try_into().ok()?;
        // SAFETY: `tm` is plain data filled by localtime_r; both pointers are valid.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
        ok.then_some(tm.tm_gmtoff as i64)
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };

    /// 100 ns intervals between 1601-01-01 and 1970-01-01.
    const EPOCH_DIFF: i64 = 116_444_736_000_000_000;

    fn to_filetime(t: i64) -> FILETIME {
        let v = t as u64;
        FILETIME { dwLowDateTime: v as u32, dwHighDateTime: (v >> 32) as u32 }
    }

    fn from_filetime(f: &FILETIME) -> i64 {
        ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as i64
    }

    pub fn offset_at(unix: i64) -> Option<i64> {
        let utc_ft = to_filetime(unix.checked_mul(10_000_000)?.checked_add(EPOCH_DIFF)?);
        // SAFETY: plain structs, valid pointers; the time zone argument may be null (the current one).
        unsafe {
            let mut utc: SYSTEMTIME = std::mem::zeroed();
            if FileTimeToSystemTime(&utc_ft, &mut utc) == 0 {
                return None;
            }
            let mut local: SYSTEMTIME = std::mem::zeroed();
            if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
                return None;
            }
            let mut local_ft: FILETIME = std::mem::zeroed();
            if SystemTimeToFileTime(&local, &mut local_ft) == 0 {
                return None;
            }
            Some((from_filetime(&local_ft) - from_filetime(&utc_ft)) / 10_000_000)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_offset_is_whole_minutes_and_within_a_day() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        for t in [0, now, now - 180 * 86400] {
            let o = super::offset_at(t);
            assert!(o.abs() <= 14 * 3600 && o % 60 == 0, "{o}");
        }
    }
}
