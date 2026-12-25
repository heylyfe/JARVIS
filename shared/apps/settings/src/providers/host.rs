use super::ProviderError;
use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};

pub const JARVIS_HOST_PUSH_TO_TALK_HOTKEY: &str = "jarvis.host.push_to_talk_hotkey";
/// Lets a small second model guess ahead for LFM 3 on the graphics card.
pub const JARVIS_HOST_DFLASH2: &str = "jarvis.host.dflash2";
/// Looks for newer engines when JARVIS starts, and only tells.
pub const JARVIS_HOST_ENGINE_UPDATES: &str = "jarvis.host.engine_updates";
pub const DEFAULT_JARVIS_HOST_PUSH_TO_TALK_HOTKEY: &str = "Ctrl+Alt+J";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PushToTalkHotkey {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub windows: bool,
    key: HotkeyKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HotkeyKey {
    Ascii(u8),
    Function(u8),
    Named(&'static str, u32),
}

impl PushToTalkHotkey {
    pub fn parse(text: &str) -> Result<Self, ProviderError> {
        let mut hotkey = Self {
            control: false,
            alt: false,
            shift: false,
            windows: false,
            key: HotkeyKey::Ascii(0),
        };
        let mut key = None;
        for part in text.split('+') {
            let part = part.trim();
            if part.is_empty() {
                return Err(ProviderError::new("hotkey contains an empty component"));
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => set_modifier(&mut hotkey.control, "Ctrl")?,
                "alt" => set_modifier(&mut hotkey.alt, "Alt")?,
                "shift" => set_modifier(&mut hotkey.shift, "Shift")?,
                "win" | "windows" | "super" | "meta" => set_modifier(&mut hotkey.windows, "Win")?,
                _ => {
                    if key.is_some() {
                        return Err(ProviderError::new(
                            "hotkey must contain exactly one non-modifier key",
                        ));
                    }
                    key = Some(parse_key(part)?);
                }
            }
        }
        let modifiers = [hotkey.control, hotkey.alt, hotkey.shift, hotkey.windows]
            .into_iter()
            .filter(|present| *present)
            .count();
        if modifiers < 2 || (!hotkey.control && !hotkey.alt) {
            return Err(ProviderError::new(
                "push-to-talk hotkey requires at least two modifiers, including Ctrl or Alt",
            ));
        }
        hotkey.key = key.ok_or_else(|| ProviderError::new("hotkey is missing a key"))?;
        Ok(hotkey)
    }

    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.control {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.windows {
            parts.push("Win".to_string());
        }
        parts.push(match self.key {
            HotkeyKey::Ascii(key) => (key as char).to_string(),
            HotkeyKey::Function(number) => format!("F{number}"),
            HotkeyKey::Named(label, _) => label.to_string(),
        });
        parts.join("+")
    }

    pub fn virtual_key(&self) -> u32 {
        match self.key {
            HotkeyKey::Ascii(key) => key as u32,
            HotkeyKey::Function(number) => 0x70 + number as u32 - 1,
            HotkeyKey::Named(_, key) => key,
        }
    }
}

pub fn normalize_push_to_talk_hotkey(value: &str) -> Result<String, ProviderError> {
    PushToTalkHotkey::parse(value).map(|hotkey| hotkey.label())
}

pub struct JarvisHostSettingsProvider;

impl SettingsProvider for JarvisHostSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        [
            (
                JARVIS_HOST_PUSH_TO_TALK_HOTKEY,
                DEFAULT_JARVIS_HOST_PUSH_TO_TALK_HOTKEY.into(),
                SettingRule::String {
                    max_length: Some(64),
                },
            ),
            (JARVIS_HOST_DFLASH2, false.into(), SettingRule::Boolean),
            (
                JARVIS_HOST_ENGINE_UPDATES,
                true.into(),
                SettingRule::Boolean,
            ),
        ]
        .into_iter()
        .map(|(key, default, rule): (_, SettingValue, _)| {
            SettingSchema::new(key, default, rule).expect("JARVIS host schema is valid")
        })
        .collect()
    }
}

fn set_modifier(modifier: &mut bool, name: &str) -> Result<(), ProviderError> {
    if *modifier {
        return Err(ProviderError::new(format!("duplicate {name} modifier")));
    }
    *modifier = true;
    Ok(())
}

fn parse_key(text: &str) -> Result<HotkeyKey, ProviderError> {
    if text.len() == 1 && text.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Ok(HotkeyKey::Ascii(text.to_ascii_uppercase().as_bytes()[0]));
    }
    let lower = text.to_ascii_lowercase();
    if let Some(number) = lower.strip_prefix('f') {
        if let Ok(number) = number.parse::<u8>() {
            if (1..=24).contains(&number) {
                return Ok(HotkeyKey::Function(number));
            }
        }
    }
    let named = match lower.as_str() {
        "space" => ("Space", 0x20),
        "enter" | "return" => ("Enter", 0x0D),
        "escape" | "esc" => ("Escape", 0x1B),
        "tab" => ("Tab", 0x09),
        "backspace" => ("Backspace", 0x08),
        "delete" | "del" => ("Delete", 0x2E),
        "insert" | "ins" => ("Insert", 0x2D),
        "home" => ("Home", 0x24),
        "end" => ("End", 0x23),
        "pageup" => ("PageUp", 0x21),
        "pagedown" => ("PageDown", 0x22),
        "arrowleft" | "left" => ("ArrowLeft", 0x25),
        "arrowup" | "up" => ("ArrowUp", 0x26),
        "arrowright" | "right" => ("ArrowRight", 0x27),
        "arrowdown" | "down" => ("ArrowDown", 0x28),
        _ => {
            return Err(ProviderError::new(format!(
                "unsupported push-to-talk hotkey key: {text}"
            )))
        }
    };
    Ok(HotkeyKey::Named(named.0, named.1))
}
