use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct Zone {
    bias: i32,
    standard_name: [u16; 32],
    standard_date: [u16; 8],
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight_date: [u16; 8],
    daylight_bias: i32,
    key: [[u16; 32]; 4],
    disabled: u8,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDynamicTimeZoneInformation(zone: *mut Zone) -> u32;
    fn SystemTimeToTzSpecificLocalTimeEx(
        zone: *const Zone,
        utc: *const [u16; 8],
        local: *mut [u16; 8],
    ) -> i32;
    fn FileTimeToSystemTime(file: *const u64, time: *mut [u16; 8]) -> i32;
    fn SystemTimeToFileTime(time: *const [u16; 8], file: *mut u64) -> i32;
}

#[cfg(windows)]
pub fn utc_offset(time: SystemTime) -> Option<i64> {
    let mut zone = Zone::default();
    // SAFETY: Zone matches DYNAMIC_TIME_ZONE_INFORMATION including its BOOLEAN.
    if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == u32::MAX {
        return None;
    }
    windows_offset(time, &zone)
}

#[cfg(windows)]
fn windows_offset(time: SystemTime, zone: &Zone) -> Option<i64> {
    let stamp = u64::try_from((seconds(time, None) + 11_644_473_600) * 10_000_000).ok()?;
    let mut utc = [0; 8];
    let mut local = [0; 8];
    let mut wall = 0;
    // SAFETY: SYSTEMTIME is eight WORDs and FILETIME two DWORDs on little-endian Windows.
    // Each conversion uses distinct, initialized input and output storage.
    unsafe {
        if FileTimeToSystemTime(&stamp, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(zone, &utc, &mut local) == 0
            || SystemTimeToFileTime(&local, &mut wall) == 0
        {
            return None;
        }
    }
    Some((wall / 10_000_000) as i64 - (stamp / 10_000_000) as i64)
}

#[cfg(all(
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "macos")
))]
pub fn utc_offset(time: SystemTime) -> Option<i64> {
    #[repr(C)]
    #[derive(Default)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        day: i32,
        month: i32,
        year: i32,
        weekday: i32,
        yearday: i32,
        dst: i32,
        gmtoff: i64,
        zone: *const std::ffi::c_char,
    }
    let stamp = i64::try_from(seconds(time, None)).ok()?;
    let mut local = Tm::default();
    {
        unsafe extern "C" {
            fn localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm;
        }
        // SAFETY: These 64-bit targets use time_t=i64 and the BSD tm extensions.
        if unsafe { localtime_r(&stamp, &mut local) }.is_null() {
            return None;
        }
        Some(local.gmtoff)
    }
}

#[cfg(not(any(
    windows,
    all(
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "macos")
    )
)))]
pub fn utc_offset(_: SystemTime) -> Option<i64> {
    None
}

pub fn formatted_time(time: SystemTime, today: Option<i128>, utc_offset: Option<i64>) -> String {
    let seconds = seconds(time, utc_offset);
    let day = seconds.div_euclid(86_400);
    let clock = clock(seconds, utc_offset);
    if today == Some(day) {
        return clock;
    }

    // Shift to a March-based Gregorian calendar so the leap day ends the year.
    let days = day + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let date = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = (march_month + 2) % 12 + 1;
    let year = era * 400 + year_of_era + i128::from(month <= 2);
    format!("{year:04}-{month:02}-{date:02} {clock}")
}

pub fn seconds(time: SystemTime, offset: Option<i64>) -> i128 {
    let utc = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i128::from(duration.as_secs()),
        Err(error) => {
            let duration = error.duration();
            -i128::from(duration.as_secs()) - i128::from(duration.subsec_nanos() > 0)
        }
    };
    utc + i128::from(offset.unwrap_or(0))
}

pub fn clock(seconds: i128, offset: Option<i64>) -> String {
    let clock = seconds.rem_euclid(86_400);
    let suffix = if offset.unwrap_or(0) != 0 { "" } else { " UTC" };
    format!(
        "{:02}:{:02}:{:02}{suffix}",
        clock / 3600,
        clock / 60 % 60,
        clock % 60
    )
}

/// Parses an RFC 3339 timestamp such as `2026-12-13T12:00:00.25+01:00`.
pub fn parse_timestamp(value: &str) -> Option<SystemTime> {
    let (date, time) = value.split_once('T')?;
    let (year, date) = date.split_once('-')?;
    let (month, day) = date.split_once('-')?;
    let year = decimal(year, 4)?;
    let month = decimal(month, 2)?;
    let day = decimal(day, 2)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let months = [
        31,
        28 + i64::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let month_index = usize::try_from(month - 1).ok()?;
    if !(1..=*months.get(month_index)?).contains(&day) {
        return None;
    }

    let (clock, zone) = time.split_at(time.find(['Z', '+', '-'])?);
    let offset = match zone {
        "Z" => 0,
        _ if zone.starts_with('+') => clock_seconds(&zone[1..], false)?,
        _ if zone.starts_with('-') => -clock_seconds(&zone[1..], false)?,
        _ => return None,
    };
    let (clock, nanos) = if let Some((clock, fraction)) = clock.split_once('.') {
        if !(1..=9).contains(&fraction.len()) {
            return None;
        }
        let nanos = u32::try_from(decimal(fraction, fraction.len())?).ok()?
            * 10_u32.pow(9 - u32::try_from(fraction.len()).ok()?);
        (clock, nanos)
    } else {
        (clock, 0)
    };

    // Count days before this date in the Gregorian calendar.
    let days_before_year = |year: i64| {
        let prior = year - 1;
        365 * prior + prior.div_euclid(4) - prior.div_euclid(100) + prior.div_euclid(400)
    };
    let days = days_before_year(year) - days_before_year(1970)
        + months[..month_index].iter().sum::<i64>()
        + day
        - 1;
    let seconds = days * 86_400 + clock_seconds(clock, true)? - offset;
    let instant = if seconds < 0 {
        UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs()))?
    } else {
        UNIX_EPOCH.checked_add(Duration::from_secs(seconds.unsigned_abs()))?
    };
    instant.checked_add(Duration::from_nanos(u64::from(nanos)))
}

fn decimal(value: &str, digits: usize) -> Option<i64> {
    if value.len() == digits && value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

fn clock_seconds(value: &str, has_seconds: bool) -> Option<i64> {
    let (hour, rest) = value.split_once(':')?;
    let (minute, second) = if has_seconds {
        let (minute, second) = rest.split_once(':')?;
        (minute, decimal(second, 2)?)
    } else {
        (rest, 0)
    };
    let hour = decimal(hour, 2)?;
    let minute = decimal(minute, 2)?;
    (hour < 24 && minute < 60 && second < 60).then(|| hour * 3_600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budapest_offsets_cross_midnight_in_summer() {
        for (month, offset, expected) in [
            ("01", 3600, "2026-01-01 23:30:00"),
            ("07", 7200, "2026-07-02 00:30:00"),
        ] {
            let t = parse_timestamp(&format!("2026-{month}-01T22:30:00Z")).unwrap();
            #[cfg(unix)]
            if std::env::var("TZ").as_deref() == Ok("Europe/Budapest") {
                assert_eq!(utc_offset(t), Some(offset));
            }
            #[cfg(windows)]
            {
                let mut zone = Zone::default();
                // SAFETY: Only inspect the initialized key after a successful query.
                if unsafe { GetDynamicTimeZoneInformation(&mut zone) } != u32::MAX {
                    let key: Vec<_> = zone
                        .key
                        .into_iter()
                        .flatten()
                        .take_while(|&c| c != 0)
                        .collect();
                    if String::from_utf16_lossy(&key) == "Central Europe Standard Time"
                        && zone.disabled == 0
                    {
                        assert_eq!(utc_offset(t), Some(offset));
                        assert_eq!(
                            utc_offset(parse_timestamp("2026-03-15T22:30:00Z").unwrap()),
                            Some(3600)
                        );
                    }
                }
            }
            assert_eq!(formatted_time(t, None, Some(offset)), expected);
            assert!(formatted_time(t, None, None).ends_with(" UTC"));
            assert!(formatted_time(t, None, Some(0)).ends_with(" UTC"));
        }
    }

    #[test]
    fn parses_timestamp_offsets_and_fractional_seconds() {
        assert_eq!(
            parse_timestamp("1969-12-31T18:59:59.9999999-05:00"),
            UNIX_EPOCH.checked_sub(Duration::from_nanos(100))
        );
        assert_eq!(
            parse_timestamp("1970-01-01T01:00:00.02+01:00"),
            UNIX_EPOCH.checked_add(Duration::from_millis(20))
        );
        assert!(parse_timestamp("2026-02-29T12:00:00Z").is_none());
    }

    #[test]
    fn oversized_clock_fields_are_rejected_without_overflow() {
        assert!(parse_timestamp("2026-12-13T4294967295:00:00Z").is_none());
        assert!(parse_timestamp("2026-12-13T00:00:00+00:4294967295").is_none());
    }
}
