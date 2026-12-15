use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
pub fn utc_offset() -> Option<i64> {
    use std::mem::MaybeUninit;

    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8], // SYSTEMTIME contains eight WORD fields.
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }

    let mut info = MaybeUninit::uninit();
    // SAFETY: The pointer refers to writable storage matching the Win32 layout.
    let id = unsafe { GetTimeZoneInformation(info.as_mut_ptr()) };
    if id > 2 {
        return None;
    }
    // SAFETY: A successful return initializes the output structure.
    let info = unsafe { info.assume_init() };
    let adjustment = match id {
        1 => info.standard_bias,
        2 => info.daylight_bias,
        _ => 0,
    };
    Some(-(i64::from(info.bias) + i64::from(adjustment)) * 60)
}

#[cfg(not(windows))]
pub fn utc_offset() -> Option<i64> {
    None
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
    let suffix = if offset.is_some() { "" } else { " UTC" };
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
