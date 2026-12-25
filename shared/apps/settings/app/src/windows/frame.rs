//! Small things the window asks Windows: who, what day, when it turns dark.

use design_tokens::ui::win32::{self, wide};
use settings::night::{self, Evening, Now, DARK_FROM, DARK_UNTIL, DARK_WHEN};
use settings::SettingValue;
use settings_app::Store;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Globalization as words;
use windows_sys::Win32::NetworkManagement::NetManagement as net;

/// "Wednesday 23 December", in the language of Windows.
pub fn today() -> String {
    let mut text = [0_u16; 80];
    let how = wide("dddd d MMMM");
    let length = unsafe {
        let (to, room) = (text.as_mut_ptr(), text.len() as i32);
        words::GetDateFormatEx(null(), 0, null(), how.as_ptr(), to, room, null())
    };
    String::from_utf16_lossy(&text[..(length - 1).max(0) as usize])
}

/// The first name on this Windows account.
pub fn first_name() -> Option<String> {
    let account = std::env::var("USERNAME").ok()?;
    let full = unsafe {
        let mut info: *mut u8 = null_mut();
        let code = net::NetUserGetInfo(null(), wide(&account).as_ptr(), 10, &mut info);
        if code != 0 || info.is_null() {
            String::new()
        } else {
            let name = (*info.cast::<net::USER_INFO_10>()).usri10_full_name;
            let mut length = 0;
            while !name.is_null() && *name.add(length) != 0 {
                length += 1;
            }
            let full = if length == 0 {
                String::new()
            } else {
                String::from_utf16_lossy(std::slice::from_raw_parts(name, length))
            };
            net::NetApiBufferFree(info.cast());
            full
        }
    };
    let name = if full.trim().is_empty() {
        account
    } else {
        full
    };
    let first = name.split_whitespace().next()?.to_owned();
    let mut letters = first.chars();
    let capital = letters.next()?.to_uppercase();
    Some(capital.chain(letters).collect())
}

fn hours(store: &mut Store) -> (Evening, Now) {
    let mut minute = |key: &str| match store.get(key) {
        Ok(SettingValue::Integer(minute)) => minute,
        _ => 0,
    };
    let (from, until) = (minute(DARK_FROM), minute(DARK_UNTIL));
    let when = store.get(DARK_WHEN).ok();
    let when = when.as_ref().and_then(SettingValue::as_str);
    let (day_of_year, minute, ahead_of_utc) = win32::wall_clock();
    let evening = Evening {
        when: when.unwrap_or("off").into(),
        from,
        until,
    };
    let now = Now {
        day_of_year,
        minute,
        ahead_of_utc,
    };
    (evening, now)
}

/// When it turns dark and light today, or `None` when that is done by hand.
pub fn evening(store: &mut Store) -> Option<(i64, i64)> {
    let (evening, now) = hours(store);
    evening.hours(now, night::saved_city())
}

pub fn is_dark(store: &mut Store) -> Option<bool> {
    let (evening, now) = hours(store);
    evening.is_dark(now, night::saved_city())
}
