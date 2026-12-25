//! A stand-in game for `tests/session.rs`: a window without a border over the
//! whole screen, until a file called `leave` appears beside the program.
#![allow(unsafe_code)]

#[cfg(windows)]
fn main() {
    use design_tokens::ui::win32::wide;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::WindowsAndMessaging as ui;

    let leave = std::env::current_exe().unwrap().with_file_name("leave");
    unsafe {
        let (width, height) = (
            ui::GetSystemMetrics(ui::SM_CXSCREEN),
            ui::GetSystemMetrics(ui::SM_CYSCREEN),
        );
        let window = ui::CreateWindowExW(
            0,
            wide("Static").as_ptr(),
            wide("Fake game").as_ptr(),
            ui::WS_POPUP | ui::WS_VISIBLE,
            0,
            0,
            width,
            height,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!window.is_null());
        ui::SetForegroundWindow(window);
        while !leave.exists() {
            let mut message = std::mem::zeroed();
            while ui::PeekMessageW(&mut message, null_mut(), 0, 0, ui::PM_REMOVE) != 0 {
                ui::DispatchMessageW(&message);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

#[cfg(not(windows))]
fn main() {}
