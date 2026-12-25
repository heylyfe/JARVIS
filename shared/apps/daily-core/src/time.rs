use crate::clock::ClockNow;
use chrono::NaiveDateTime;
use chrono_tz::Tz;
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeError(pub String);

impl fmt::Display for TimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TimeError {}

pub fn system_zone() -> Result<Tz, TimeError> {
    let name = iana_time_zone::get_timezone()
        .map_err(|error| TimeError(format!("could not determine local IANA time zone: {error}")))?;
    name.parse::<Tz>()
        .map_err(|_| TimeError(format!("unsupported local IANA time zone: {name}")))
}

pub fn parse_naive(input: &str) -> Result<NaiveDateTime, TimeError> {
    ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"]
        .into_iter()
        .find_map(|format| NaiveDateTime::parse_from_str(input, format).ok())
        .ok_or_else(|| TimeError("use YYYY-MM-DDTHH:MM[:SS]".into()))
}

pub fn system_now() -> ClockNow {
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    ClockNow {
        unix_ms,
        local_minute: local_minute(unix_ms),
    }
}

#[cfg(not(windows))]
fn local_minute(unix_ms: u64) -> u16 {
    ((unix_ms / 60_000) % 1440) as u16
}

#[cfg(windows)]
fn local_minute(_unix_ms: u64) -> u16 {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(time: *mut SystemTime);
    }
    let mut time = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe { GetLocalTime(&mut time) };
    time.hour.saturating_mul(60).saturating_add(time.minute)
}

pub fn parse_when(input: &str) -> Result<u64, TimeError> {
    if let Some(timestamp) = input.strip_prefix('@') {
        return timestamp
            .parse::<u64>()
            .map_err(|_| TimeError("timestamp after @ must be Unix milliseconds".into()));
    }
    let (date, time) = input
        .split_once('T')
        .ok_or_else(|| TimeError("use YYYY-MM-DDTHH:MM[:SS] or @<unix-ms>".into()))?;
    let mut date_parts = date.split('-');
    let year = parse_part(date_parts.next(), "year")?;
    let month = parse_part(date_parts.next(), "month")?;
    let day = parse_part(date_parts.next(), "day")?;
    if date_parts.next().is_some() {
        return Err(TimeError("invalid date".into()));
    }
    let mut time_parts = time.split(':');
    let hour = parse_part(time_parts.next(), "hour")?;
    let minute = parse_part(time_parts.next(), "minute")?;
    let second = match time_parts.next() {
        Some(value) => parse_part(Some(value), "second")?,
        None => 0,
    };
    if time_parts.next().is_some() {
        return Err(TimeError("invalid time".into()));
    }
    validate_datetime(year, month, day, hour, minute, second)?;
    platform_datetime(year, month, day, hour, minute, second)
}

fn parse_part(value: Option<&str>, name: &str) -> Result<i64, TimeError> {
    value
        .ok_or_else(|| TimeError(format!("missing {name}")))?
        .parse::<i64>()
        .map_err(|_| TimeError(format!("invalid {name}")))
}

fn validate_datetime(
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
) -> Result<(), TimeError> {
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
    {
        return Err(TimeError("invalid calendar date or time".into()));
    }
    Ok(())
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 400 == 0 || (year % 4 == 0 && year % 100 != 0) => 29,
        2 => 28,
        _ => 0,
    }
}

#[cfg(not(windows))]
fn platform_datetime(
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
) -> Result<u64, TimeError> {
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = days
        .checked_mul(86_400)
        .and_then(|value| value.checked_add(hour * 3600 + minute * 60 + second))
        .ok_or_else(|| TimeError("date is outside the supported range".into()))?;
    u64::try_from(seconds)
        .ok()
        .and_then(|value| value.checked_mul(1000))
        .ok_or_else(|| TimeError("date is outside the supported range".into()))
}

#[cfg(windows)]
fn platform_datetime(
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
) -> Result<u64, TimeError> {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn TzSpecificLocalTimeToSystemTime(
            time_zone: *const std::ffi::c_void,
            local: *const SystemTime,
            universal: *mut SystemTime,
        ) -> i32;
        fn SystemTimeToFileTime(system: *const SystemTime, file: *mut FileTime) -> i32;
    }
    let local = SystemTime {
        year: year as u16,
        month: month as u16,
        day_of_week: 0,
        day: day as u16,
        hour: hour as u16,
        minute: minute as u16,
        second: second as u16,
        milliseconds: 0,
    };
    let mut universal = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    if unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &local, &mut universal) } == 0 {
        return Err(TimeError("local time is invalid in this time zone".into()));
    }
    let mut file = FileTime { low: 0, high: 0 };
    if unsafe { SystemTimeToFileTime(&universal, &mut file) } == 0 {
        return Err(TimeError(
            "local time is outside the supported range".into(),
        ));
    }
    let ticks = ((u64::from(file.high) << 32) | u64::from(file.low)) as i128;
    let unix_100ns = ticks - 116_444_736_000_000_000i128;
    if unix_100ns < 0 || unix_100ns % 10_000 != 0 {
        return Err(TimeError(
            "local time is outside the supported range".into(),
        ));
    }
    u64::try_from(unix_100ns / 10_000)
        .map_err(|_| TimeError("local time is outside the supported range".into()))
}
