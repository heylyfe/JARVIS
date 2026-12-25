//! One Notepad window at a time. Two would keep their tabs in the same place,
//! and the one closed last would write over the other's unsaved text.

use design_tokens::ui::win32::wide;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

pub(super) const CLASS: &str = "LyfeOSNotepadWindow";
pub(super) const WM_COPYDATA: u32 = ui::WM_COPYDATA;
/// Marks our own message: the full paths to open, with a NUL between them.
const OPEN_FILES: usize = 0x4E50_4F46;
/// Long enough for the other window to start, or to finish closing.
const PATIENCE: Duration = Duration::from_secs(10);

/// `true` when this process may open the window. Otherwise the window that is
/// already open has the files, or the user was told that it does not answer.
pub fn is_first(files: &[PathBuf]) -> bool {
    // The other window has its own current folder.
    let files: Vec<PathBuf> = files
        .iter()
        .map(|file| std::path::absolute(file).unwrap_or_else(|_| file.clone()))
        .collect();
    let start = Instant::now();
    loop {
        unsafe {
            // Kept open until this process ends, after the last text is written.
            let lock = CreateMutexW(null(), 0, wide("Local\\LyfeOS.Notepad.Window").as_ptr());
            if !lock.is_null() {
                if GetLastError() != ERROR_ALREADY_EXISTS {
                    return true;
                }
                CloseHandle(lock);
            }
            let open = ui::FindWindowW(wide(CLASS).as_ptr(), null());
            if !open.is_null() && send(open, &files) {
                return false;
            }
            if start.elapsed() > PATIENCE {
                ui::MessageBoxW(
                    null_mut(),
                    wide("Notepad is already open but does not answer. Nothing was opened.")
                        .as_ptr(),
                    wide("Notepad").as_ptr(),
                    ui::MB_ICONERROR,
                );
                return false;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

unsafe fn send(window: HWND, files: &[PathBuf]) -> bool {
    let paths: Vec<Vec<u16>> = files
        .iter()
        .map(|file| file.as_os_str().encode_wide().collect())
        .collect();
    let text = paths.join(&0);
    let data = COPYDATASTRUCT {
        dwData: OPEN_FILES,
        cbData: (text.len() * 2) as u32,
        lpData: text.as_ptr() as *mut _,
    };
    // Lets that window come to the front.
    ui::AllowSetForegroundWindow(ui::ASFW_ANY);
    let mut answer = 0;
    ui::SendMessageTimeoutW(
        window,
        WM_COPYDATA,
        0,
        &raw const data as isize,
        ui::SMTO_ABORTIFHUNG,
        3000,
        &mut answer,
    ) != 0
        && answer == 1
}

/// The files another Notepad asks to open, `None` for a message that is not ours.
pub(super) unsafe fn asked(lparam: isize) -> Option<Vec<PathBuf>> {
    let data = (lparam as *const COPYDATASTRUCT).as_ref()?;
    if data.dwData != OPEN_FILES {
        return None;
    }
    if data.cbData == 0 || data.lpData.is_null() {
        return Some(Vec::new());
    }
    let bytes = std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
    let text: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|two| u16::from_le_bytes([two[0], two[1]]))
        .collect();
    let paths = text.split(|unit| *unit == 0);
    Some(
        paths
            .map(|path| std::ffi::OsString::from_wide(path).into())
            .collect(),
    )
}

pub(super) unsafe fn bring_forward(window: HWND) {
    if ui::IsIconic(window) != 0 {
        ui::ShowWindow(window, ui::SW_RESTORE);
    }
    ui::SetForegroundWindow(window);
}
