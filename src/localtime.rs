use std::time::{SystemTime, UNIX_EPOCH};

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
