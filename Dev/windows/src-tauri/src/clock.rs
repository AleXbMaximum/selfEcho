//! Local time, for the tray's words and the names of pasted images.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

pub fn now_ms() -> Result<i64, String> {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "The clock of this computer is set before 1970.".to_owned())?;
    i64::try_from(since.as_millis()).map_err(|_| "The clock of this computer is far off.".into())
}

pub fn local(ms: i64) -> Result<LocalTime, String> {
    imp::local(ms)
}

/// A time today, otherwise the month and day, as the Mac app's `Format.moment` words it.
pub fn moment(ms: i64, now_ms: i64) -> Result<String, String> {
    let then = local(ms)?;
    let now = local(now_ms)?;
    let today = (then.year, then.month, then.day) == (now.year, now.month, now.day);
    imp::moment(ms, today)
}

#[cfg(windows)]
mod imp {
    //! In the user's region format, as Windows shows times and dates elsewhere.

    use super::LocalTime;
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::Globalization::{
        GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, LOCALE_SMONTHDAY, TIME_NOSECONDS,
    };
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    /// From 1601, where `FILETIME` counts, to 1970.
    const FILETIME_EPOCH_MS: i64 = 11_644_473_600_000;

    fn system_time(ms: i64) -> Result<SYSTEMTIME, String> {
        let ticks = ms
            .checked_add(FILETIME_EPOCH_MS)
            .and_then(|ms| u64::try_from(ms).ok())
            .and_then(|ms| ms.checked_mul(10_000))
            .ok_or_else(|| format!("{ms} is not a time Windows can show."))?;
        let file_time =
            FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        let converted = unsafe {
            FileTimeToSystemTime(&file_time, &mut utc) != 0
                && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
        };
        if !converted {
            return Err(format!("Could not read the local time: {}", last_error()));
        }
        Ok(local)
    }

    fn last_error() -> std::io::Error {
        std::io::Error::last_os_error()
    }

    pub fn local(ms: i64) -> Result<LocalTime, String> {
        let time = system_time(ms)?;
        Ok(LocalTime {
            year: time.wYear,
            month: time.wMonth as u8,
            day: time.wDay as u8,
            hour: time.wHour as u8,
            minute: time.wMinute as u8,
            second: time.wSecond as u8,
        })
    }

    pub fn moment(ms: i64, today: bool) -> Result<String, String> {
        let time = system_time(ms)?;
        let words = if today {
            text(|buffer, length| unsafe {
                GetTimeFormatEx(
                    std::ptr::null(),
                    TIME_NOSECONDS,
                    &time,
                    std::ptr::null(),
                    buffer,
                    length,
                )
            })?
        } else {
            // `DATE_MONTHDAY` is refused with ERROR_INVALID_FLAGS; the region's own month and day
            // pattern is the same thing.
            let mut pattern = text(|buffer, length| unsafe {
                GetLocaleInfoEx(std::ptr::null(), LOCALE_SMONTHDAY, buffer, length)
            })?;
            pattern.push(0);
            text(|buffer, length| unsafe {
                GetDateFormatEx(
                    std::ptr::null(),
                    0,
                    &time,
                    pattern.as_ptr(),
                    buffer,
                    length,
                    std::ptr::null(),
                )
            })?
        };
        String::from_utf16(&words).map_err(|_| "Windows worded the time in invalid text.".into())
    }

    /// Asked with no buffer, each of these gives the length it needs, its terminator included.
    fn text(call: impl Fn(*mut u16, i32) -> i32) -> Result<Vec<u16>, String> {
        let failed = || format!("Could not word the time: {}", last_error());
        let length = call(std::ptr::null_mut(), 0);
        if length <= 0 {
            return Err(failed());
        }
        let mut buffer = vec![0u16; length as usize];
        let written = call(buffer.as_mut_ptr(), length);
        if written <= 0 {
            return Err(failed());
        }
        buffer.truncate(written as usize - 1);
        Ok(buffer)
    }
}

#[cfg(not(windows))]
mod imp {
    //! A test run on a Mac words times in a fixed English form.

    use super::LocalTime;

    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

    fn tm(ms: i64) -> Result<libc::tm, String> {
        let seconds = ms.div_euclid(1000) as libc::time_t;
        let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
        if unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
            return Err(format!(
                "Could not read the local time: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(tm)
    }

    pub fn local(ms: i64) -> Result<LocalTime, String> {
        let tm = tm(ms)?;
        Ok(LocalTime {
            year: (tm.tm_year + 1900) as u16,
            month: (tm.tm_mon + 1) as u8,
            day: tm.tm_mday as u8,
            hour: tm.tm_hour as u8,
            minute: tm.tm_min as u8,
            second: tm.tm_sec as u8,
        })
    }

    pub fn moment(ms: i64, today: bool) -> Result<String, String> {
        let tm = tm(ms)?;
        Ok(if today {
            format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
        } else {
            format!("{} {}", MONTHS[tm.tm_mon as usize], tm.tm_mday)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_worded() {
        let now = now_ms().expect("now");
        let today = moment(now, now).expect("a time today");
        assert!(today.chars().any(char::is_numeric), "a time today: {today}");
        let earlier = moment(now - 40 * 24 * 3600 * 1000, now).expect("a day before");
        assert!(earlier.chars().any(|c| c.is_alphabetic()), "a day before: {earlier}");
        assert_ne!(today, earlier, "today and a day before differ");
    }
}
