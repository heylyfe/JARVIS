//! The only place in LyfeOS that takes a listed shortcut from Windows.

use crate::{Keys, Saved, Shortcut};
use std::ffi::c_void;
use std::sync::OnceLock;

type Window = *mut c_void;

const MOD_NOREPEAT: u32 = 0x4000;

#[link(name = "user32")]
extern "system" {
    fn RegisterHotKey(window: Window, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(window: Window, id: i32) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn PostMessageW(window: Window, message: u32, wparam: usize, lparam: isize) -> i32;
}

/// Takes the keys the person chose for `shortcut`. Pressing them then sends
/// `WM_HOTKEY` with `id` to `window`, or to this thread if it is null. A second
/// call with the same `id` lets the old keys go. The error is the keys that
/// Windows or another app has already.
pub fn take(window: Window, id: i32, shortcut: Shortcut) -> Result<Keys, Keys> {
    let keys = Saved::load().keys(shortcut);
    if take_keys(window, id, keys) {
        Ok(keys)
    } else {
        Err(keys)
    }
}

/// The same with keys that the app read already, such as from its command line.
// A window handle is passed through to Windows, not read here.
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn take_keys(window: Window, id: i32, keys: Keys) -> bool {
    // SAFETY: plain numbers, and a window that Windows checks itself.
    unsafe {
        UnregisterHotKey(window, id);
        RegisterHotKey(window, id, keys.modifiers | MOD_NOREPEAT, keys.key) != 0
    }
}

#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn let_go(window: Window, id: i32) {
    // SAFETY: as above.
    unsafe { UnregisterHotKey(window, id) };
}

/// Whether nothing on this PC has these keys. Only asks.
pub fn is_free(keys: Keys) -> bool {
    const ASKING: i32 = 0x4C59;
    let free = take_keys(std::ptr::null_mut(), ASKING, keys);
    let_go(std::ptr::null_mut(), ASKING);
    free
}

/// The message every open LyfeOS window gets when the person changed a
/// shortcut. Take yours again.
pub fn changed() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| {
        let name: Vec<u16> = "LyfeOS.Shortcuts.Changed\0".encode_utf16().collect();
        // SAFETY: the name ends in a zero.
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

pub fn tell_changed() {
    const EVERY_WINDOW: Window = 0xFFFF as Window;
    // SAFETY: carries no pointers.
    unsafe { PostMessageW(EVERY_WINDOW, changed(), 0, 0) };
}
