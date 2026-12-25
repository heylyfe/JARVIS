#![allow(unsafe_code)]

//! What is in front right now. It asks Windows and never touches the other
//! program: the only thing it opens is the right to read a program's name.

use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

/// Anything Windows does not say counts as no game.
#[derive(Debug)]
pub struct Front {
    pub exe: Option<String>,
    pub full_screen: bool,
    /// Direct3D has a screen for itself.
    pub exclusive: bool,
}

impl Front {
    pub fn now() -> Self {
        let window = unsafe { ui::GetForegroundWindow() };
        let mut state = 0;
        let asked = unsafe { SHQueryUserNotificationState(&mut state) } >= 0;
        Self {
            exe: program(window),
            full_screen: covers_monitor(window),
            exclusive: asked && state == QUNS_RUNNING_D3D_FULL_SCREEN,
        }
    }

    /// Windows calls many full-screen games only "busy", as it does videos, so
    /// a game is also known by its folder, or because it is in Game Library.
    pub fn is_game(&self) -> bool {
        (self.exclusive || self.full_screen) && self.is_game_with(&Quiet::read())
    }

    fn is_game_with(&self, quiet: &Quiet) -> bool {
        let path = self.exe.as_deref().unwrap_or_default();
        let holds = |list: &[String]| list.iter().any(|place| is_in(place, path));
        if holds(&quiet.off) {
            return false;
        }
        let known = resource_engine::is_game_path(path) || holds(&quiet.on);
        self.exclusive || self.full_screen && known
    }
}

/// What Game Library says about the user's games: programs, and folders that end in
/// a backslash.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Quiet {
    on: Vec<String>,
    /// The user wants no quiet for these.
    off: Vec<String>,
}

impl Quiet {
    /// Empty without Game Library.
    fn read() -> Self {
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Saved {
            quiet: Quiet,
        }
        let file = std::env::var_os("APPDATA").and_then(|folder| {
            let file = std::path::Path::new(&folder).join(r"LyfeOS\GameLibrary\games.json");
            std::fs::read(file).ok()
        });
        let saved = file.and_then(|text| serde_json::from_slice::<Saved>(&text).ok());
        saved.unwrap_or_default().quiet
    }
}

fn is_in(place: &str, exe: &str) -> bool {
    let (place, exe) = (place.to_lowercase(), exe.to_lowercase());
    if place.ends_with('\\') {
        // One backslash alone would be every program.
        place.len() > 3 && exe.starts_with(&place)
    } else {
        exe == place
    }
}

fn program(window: HWND) -> Option<String> {
    let mut pid = 0;
    unsafe {
        ui::GetWindowThreadProcessId(window, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if pid == 0 || process.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(process);
        // The longest path Windows has.
        let mut path = vec![0_u16; 32 * 1024];
        let mut length = path.len() as u32;
        let handle = process.as_raw_handle();
        (QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut length) != 0)
            .then(|| String::from_utf16_lossy(&path[..length as usize]))
    }
}

fn covers_monitor(window: HWND) -> bool {
    unsafe {
        let mut own: RECT = zeroed();
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..zeroed()
        };
        let known = ui::GetWindowRect(window, &mut own) != 0
            && GetMonitorInfoW(
                MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) != 0;
        let whole = monitor.rcMonitor;
        let covers = |own: i32, whole: i32| i64::from(own) * 100 >= i64::from(whole) * 99;
        known
            && covers(own.right - own.left, whole.right - whole.left)
            && covers(own.bottom - own.top, whole.bottom - whole.top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_full_screen_game_counts() {
        let game = Some(r"D:\steamapps\common\a\a.exe".to_owned());
        let video = Some(r"C:\Program Files\VLC\vlc.exe".to_owned());
        let front = |exe: &Option<String>, full_screen, exclusive| Front {
            exe: exe.clone(),
            full_screen,
            exclusive,
        };
        let none = Quiet::default();
        assert!(front(&game, true, false).is_game_with(&none));
        assert!(!front(&game, false, false).is_game_with(&none));
        assert!(!front(&video, true, false).is_game_with(&none));
        // Anti-cheat may hide the path. Exclusive full screen is enough.
        assert!(front(&None, true, true).is_game_with(&none));
        assert!(!front(&None, true, false).is_game_with(&none));
        // Game Library knows more games, and which ones should not be quiet.
        let quiet = Quiet {
            on: vec![r"c:\program files\vlc\vlc.exe".into(), r"e:\gog\b\".into()],
            off: vec![r"d:\steamapps\common\a\".into()],
        };
        let gog = Some(r"E:\GOG\B\bin\b.exe".to_owned());
        let beside = Some(r"E:\GOG\Bits\b.exe".to_owned());
        assert!(front(&video, true, false).is_game_with(&quiet));
        assert!(front(&gog, true, false).is_game_with(&quiet));
        assert!(!front(&gog, false, false).is_game_with(&quiet));
        assert!(!front(&beside, true, false).is_game_with(&quiet));
        assert!(!front(&game, true, true).is_game_with(&quiet));
    }
}
