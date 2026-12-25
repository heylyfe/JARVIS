#![allow(unsafe_code)]

use crate::HostControl;
use settings::PushToTalkHotkey;
use std::sync::mpsc::Sender;

/// The Echo panic key. It works from any app, like the talk key.
pub const ECHO_PANIC_HOTKEY: &str = "Ctrl+Alt+Shift+E";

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

/// Registers only the Echo panic key. Wake-word mode still needs it even
/// when push-to-talk is off. Linux has no global key yet.
pub fn platform_panic_hotkey(sender: Sender<HostControl>) -> Result<Box<dyn HotkeyBackend>, String> {
    #[cfg(windows)]
    {
        Ok(Box::new(WindowsHotkey::panic_only(sender)?))
    }
    #[cfg(not(windows))]
    {
        let _ = sender;
        Ok(Box::new(NoopHotkey))
    }
}

#[cfg(windows)]
pub struct WindowsHotkey {
    hotkey: Option<PushToTalkHotkey>,
    sender: Sender<HostControl>,
    gate: PushToTalkGate,
}

#[cfg(windows)]
impl WindowsHotkey {
    const ID: i32 = 0x4A52;
    const PANIC_ID: i32 = 0x4A53;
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
        if let Err(error) = Self::register_panic() {
            hotkeys::windows::let_go(std::ptr::null_mut(), Self::ID);
            return Err(error);
        }
        Ok(Self {
            hotkey: Some(hotkey),
            sender,
            gate: PushToTalkGate::default(),
        })
    }

    /// Only the panic key, for wake-word mode where push-to-talk is off.
    pub fn panic_only(sender: Sender<HostControl>) -> Result<Self, String> {
        Self::register_panic()?;
        Ok(Self {
            hotkey: None,
            sender,
            gate: PushToTalkGate::default(),
        })
    }

    /// A conflict here is reported instead of hidden: the panic key is a
    /// safety control and must not silently fail to register.
    fn register_panic() -> Result<(), String> {
        let keys = hotkeys::Keys::parse(ECHO_PANIC_HOTKEY).map_err(|error| {
            format!("Echo panic key {ECHO_PANIC_HOTKEY} is invalid: {error}")
        })?;
        if hotkeys::windows::take_keys(std::ptr::null_mut(), Self::PANIC_ID, keys) {
            Ok(())
        } else {
            Err(format!(
                concat!(
                    "cannot register Echo panic key {}; it may conflict with ",
                    "another application: {}. Close that app or change its shortcut, ",
                    "then start Jarvis again"
                ),
                ECHO_PANIC_HOTKEY,
                std::io::Error::last_os_error()
            ))
        }
    }

    fn keys_down(&self, hotkey: &PushToTalkHotkey) -> bool {
        if !key_down(hotkey.virtual_key()) {
            return false;
        }
        if hotkey.control && !key_down(0x11) {
            return false;
        }
        if hotkey.alt && !key_down(0x12) {
            return false;
        }
        if hotkey.shift && !key_down(0x10) {
            return false;
        }
        if hotkey.windows && !key_down(0x5B) && !key_down(0x5C) {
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
                if self.hotkey.is_some() {
                    if let Some(pressed) = self.gate.set(true) {
                        self.send(pressed)?;
                    }
                }
            } else if message.message == Self::WM_HOTKEY
                && message.wparam == Self::PANIC_ID as usize
            {
                self.sender
                    .send(HostControl::FreezeEcho)
                    .map_err(|_| "panic-key control receiver disconnected".to_string())?;
            }
        }
        if let Some(hotkey) = self.hotkey.as_ref() {
            if self.gate.pressed && !self.keys_down(hotkey) {
                if let Some(pressed) = self.gate.set(false) {
                    self.send(pressed)?;
                }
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
    use super::{PushToTalkGate, ECHO_PANIC_HOTKEY};

    #[test]
    fn gate_emits_only_real_press_and_release_edges() {
        let mut gate = PushToTalkGate::default();
        assert_eq!(gate.set(true), Some(true));
        assert_eq!(gate.set(true), None);
        assert_eq!(gate.set(false), Some(false));
        assert_eq!(gate.set(false), None);
        assert_eq!(gate.set(true), Some(true));
    }

    #[test]
    fn echo_panic_key_parses_back_to_the_same_name() {
        let keys = hotkeys::Keys::parse(ECHO_PANIC_HOTKEY).unwrap();
        assert_eq!(keys.key, b'E' as u32);
        assert_eq!(keys.to_string(), ECHO_PANIC_HOTKEY);
    }
}
