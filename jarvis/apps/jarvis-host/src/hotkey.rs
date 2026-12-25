#![allow(unsafe_code)]

use crate::HostControl;
use settings::PushToTalkHotkey;
use std::sync::mpsc::Sender;

pub trait HotkeyBackend {
    fn pump(&mut self) -> Result<(), String>;
}

#[derive(Default)]
pub struct NoopHotkey;

impl HotkeyBackend for NoopHotkey {
    fn pump(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct PushToTalkGate {
    pressed: bool,
}

#[cfg(any(windows, test))]
impl PushToTalkGate {
    fn set(&mut self, pressed: bool) -> Option<bool> {
        if self.pressed == pressed {
            return None;
        }
        self.pressed = pressed;
        Some(pressed)
    }
}

pub fn platform_hotkey(
    hotkey: PushToTalkHotkey,
    sender: Sender<HostControl>,
) -> Result<Box<dyn HotkeyBackend>, String> {
    #[cfg(windows)]
    {
        Ok(Box::new(WindowsHotkey::new(hotkey, sender)?))
    }
    #[cfg(not(windows))]
    {
        // No global key on Linux yet. The console still toggles push-to-talk
        // with Enter, so the host starts instead of refusing to run.
        let _ = (hotkey, sender);
        Ok(Box::new(NoopHotkey))
    }
}

#[cfg(windows)]
pub struct WindowsHotkey {
    hotkey: PushToTalkHotkey,
    sender: Sender<HostControl>,
    gate: PushToTalkGate,
}

#[cfg(windows)]
impl WindowsHotkey {
    const ID: i32 = 0x4A52;
    const PANIC_ID: i32 = 0x4A53;
    /// The Echo panic key. It works from any app, like the talk key.
    const PANIC_HOTKEY: &'static str = "Ctrl+Alt+Shift+E";
    const WM_HOTKEY: u32 = 0x0312;
    const PM_REMOVE: u32 = 0x0001;

    pub fn new(hotkey: PushToTalkHotkey, sender: Sender<HostControl>) -> Result<Self, String> {
        let keys = hotkeys::Keys::parse(&hotkey.label())?;
        if !hotkeys::windows::take_keys(std::ptr::null_mut(), Self::ID, keys) {
            let error = std::io::Error::last_os_error();
            return Err(format!(
                concat!(
                    "cannot register push-to-talk hotkey {}; it may conflict with ",
                    "another application: {error}. Choose a different ",
                    "jarvis.host.push_to_talk_hotkey"
                ),
                hotkey.label(),
                error = error
            ));
        }
        if let Ok(keys) = hotkeys::Keys::parse(Self::PANIC_HOTKEY) {
            if !hotkeys::windows::take_keys(std::ptr::null_mut(), Self::PANIC_ID, keys) {
                eprintln!(
                    "jarvis-host: cannot register Echo panic key {}: {}",
                    Self::PANIC_HOTKEY,
                    std::io::Error::last_os_error()
                );
            }
        }
        Ok(Self {
            hotkey,
            sender,
            gate: PushToTalkGate::default(),
        })
    }

    fn keys_down(&self) -> bool {
        if !key_down(self.hotkey.virtual_key()) {
            return false;
        }
        if self.hotkey.control && !key_down(0x11) {
            return false;
        }
        if self.hotkey.alt && !key_down(0x12) {
            return false;
        }
        if self.hotkey.shift && !key_down(0x10) {
            return false;
        }
        if self.hotkey.windows && !key_down(0x5B) && !key_down(0x5C) {
            return false;
        }
        true
    }

    fn send(&self, pressed: bool) -> Result<(), String> {
        self.sender
            .send(HostControl::SetPushToTalk(pressed))
            .map_err(|_| "push-to-talk control receiver disconnected".to_string())
    }
}

#[cfg(windows)]
impl HotkeyBackend for WindowsHotkey {
    fn pump(&mut self) -> Result<(), String> {
        loop {
            let mut message = unsafe { std::mem::zeroed::<Msg>() };
            let available = unsafe {
                PeekMessageW(
                    &mut message,
                    std::ptr::null_mut(),
                    Self::WM_HOTKEY,
                    Self::WM_HOTKEY,
                    Self::PM_REMOVE,
                )
            };
            if available == 0 {
                break;
            }
            if message.message == Self::WM_HOTKEY && message.wparam == Self::ID as usize {
                if let Some(pressed) = self.gate.set(true) {
                    self.send(pressed)?;
                }
            } else if message.message == Self::WM_HOTKEY
                && message.wparam == Self::PANIC_ID as usize
            {
                self.sender
                    .send(HostControl::FreezeEcho)
                    .map_err(|_| "panic-key control receiver disconnected".to_string())?;
            }
        }
        if self.gate.pressed && !self.keys_down() {
            if let Some(pressed) = self.gate.set(false) {
                self.send(pressed)?;
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for WindowsHotkey {
    fn drop(&mut self) {
        hotkeys::windows::let_go(std::ptr::null_mut(), Self::ID);
        hotkeys::windows::let_go(std::ptr::null_mut(), Self::PANIC_ID);
    }
}

#[cfg(windows)]
fn key_down(key: u32) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

#[cfg(windows)]
#[repr(C)]
struct Msg {
    _hwnd: *mut std::ffi::c_void,
    message: u32,
    wparam: usize,
    _lparam: isize,
    _time: u32,
    _point: Point,
}

#[cfg(windows)]
#[repr(C)]
struct Point {
    _x: i32,
    _y: i32,
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn PeekMessageW(
        message: *mut Msg,
        hwnd: *mut std::ffi::c_void,
        minimum: u32,
        maximum: u32,
        remove: u32,
    ) -> i32;
    fn GetAsyncKeyState(key: i32) -> i16;
}

#[cfg(test)]
mod tests {
    use super::PushToTalkGate;

    #[test]
    fn gate_emits_only_real_press_and_release_edges() {
        let mut gate = PushToTalkGate::default();
        assert_eq!(gate.set(true), Some(true));
        assert_eq!(gate.set(true), None);
        assert_eq!(gate.set(false), Some(false));
        assert_eq!(gate.set(false), None);
        assert_eq!(gate.set(true), Some(true));
    }
}
