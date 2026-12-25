//! Reads the keys for a shortcut. While it waits, Windows shows every key to
//! this window first and to nothing else. So a shortcut that is taken already
//! does not open its app, and Alt or the Windows key does not open a menu.

use settings_app::capture::{Capture, Heard};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as keys;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

struct Waiting {
    hook: ui::HHOOK,
    window: HWND,
    message: u32,
    capture: Capture,
    heard: Option<Heard>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        unsafe { ui::UnhookWindowsHookEx(self.hook) };
    }
}

thread_local! {
    static WAITING: RefCell<Option<Waiting>> = const { RefCell::new(None) };
}

/// Until `stop`, posts `message` to `window` after each key. `heard` has more.
pub fn wait(window: HWND, message: u32) -> bool {
    stop();
    let hook = unsafe {
        let module = GetModuleHandleW(null());
        ui::SetWindowsHookExW(ui::WH_KEYBOARD_LL, Some(hear), module, 0)
    };
    if hook.is_null() {
        return false;
    }
    let enter = i32::from(keys::VK_RETURN);
    let down = unsafe { keys::GetAsyncKeyState(enter) } < 0;
    let before = down.then_some(enter as u32).into_iter().collect();
    let waiting = Waiting {
        hook,
        window,
        message,
        capture: Capture::new(before),
        heard: None,
    };
    WAITING.set(Some(waiting));
    true
}

pub fn stop() {
    WAITING.set(None);
}

pub fn waits() -> bool {
    WAITING.with_borrow(Option::is_some)
}

pub fn heard() -> Option<Heard> {
    WAITING.with_borrow(|waiting| waiting.as_ref()?.heard)
}

unsafe extern "system" fn hear(code: i32, wparam: usize, lparam: isize) -> isize {
    if code == ui::HC_ACTION as i32 {
        let event = &*(lparam as *const ui::KBDLLHOOKSTRUCT);
        let down = event.flags & ui::LLKHF_UP == 0;
        let ours = WAITING.with_borrow_mut(|waiting| {
            let waiting = waiting.as_mut()?;
            // Done, and the window is about to hear of it.
            if !matches!(waiting.heard, None | Some(Heard::Holding(_))) {
                return Some(());
            }
            waiting.heard = Some(waiting.capture.hear(event.vkCode, down)?);
            ui::PostMessageW(waiting.window, waiting.message, 0, 0);
            Some(())
        });
        if ours.is_some() {
            return 1;
        }
    }
    ui::CallNextHookEx(null_mut(), code, wparam, lparam)
}
