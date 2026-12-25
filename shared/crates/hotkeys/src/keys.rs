use std::fmt;

/// The numbers `RegisterHotKey` knows.
pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

const MODIFIERS: [(u32, &str); 4] = [
    (MOD_CONTROL, "Ctrl"),
    (MOD_ALT, "Alt"),
    (MOD_SHIFT, "Shift"),
    (MOD_WIN, "Win"),
];

/// The first name of a key is the one that is shown and saved.
const NAMED: &[(u32, &[&str])] = &[
    (0x08, &["Backspace"]),
    (0x09, &["Tab"]),
    (0x0D, &["Enter", "Return"]),
    (0x1B, &["Esc", "Escape"]),
    (0x20, &["Space"]),
    (0x21, &["PageUp"]),
    (0x22, &["PageDown"]),
    (0x23, &["End"]),
    (0x24, &["Home"]),
    (0x25, &["Left", "ArrowLeft"]),
    (0x26, &["Up", "ArrowUp"]),
    (0x27, &["Right", "ArrowRight"]),
    (0x28, &["Down", "ArrowDown"]),
    (0x2C, &["PrintScreen", "Print_Screen"]),
    (0x2D, &["Insert", "Ins"]),
    (0x2E, &["Delete", "Del"]),
];

/// One key with the ones held around it. Shown as `Ctrl+Alt+A`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keys {
    pub modifiers: u32,
    /// Its virtual key.
    pub key: u32,
}

impl Keys {
    pub fn parse(text: &str) -> Result<Self, String> {
        let (mut modifiers, mut key) = (0, None);
        for part in text.split('+').map(str::trim) {
            let modifier = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => MOD_CONTROL,
                "alt" => MOD_ALT,
                "shift" => MOD_SHIFT,
                "win" | "windows" | "super" | "meta" => MOD_WIN,
                _ => {
                    let read = key_of(part).ok_or(format!("There is no key called “{part}”."))?;
                    if key.replace(read).is_some() {
                        return Err("Only one key can go with Ctrl, Alt, Shift and Win.".into());
                    }
                    continue;
                }
            };
            modifiers |= modifier;
        }
        let key = key.ok_or("A key is missing after Ctrl, Alt, Shift or Win.")?;
        Ok(Self { modifiers, key })
    }

    /// Whether these keys can be a shortcut at all, or why not.
    pub fn check(self) -> Result<(), String> {
        const F4: u32 = 0x73;
        let Self { modifiers, key } = self;
        let ctrl_alt = MOD_CONTROL | MOD_ALT;
        let plain = matches!(key, 0x30..=0x39 | 0x41..=0x5A);
        if name_of(key).is_none() {
            return Err("LyfeOS cannot use that key. Try a letter, a number or an F key.".into());
        }
        if modifiers & MOD_WIN != 0 {
            return Err("Windows keeps the shortcuts with the Windows key for itself.".into());
        }
        let windows = match key {
            0x09 | 0x1B | F4 => modifiers & ctrl_alt != 0,
            0x2C => modifiers & ctrl_alt == MOD_ALT,
            0x2E => modifiers & ctrl_alt == ctrl_alt,
            _ => false,
        };
        if windows {
            return Err(format!("Windows keeps {self} for itself."));
        }
        // Print Screen and F13 to F24 do nothing else.
        let alone = key == 0x2C || (0x7C..=0x87).contains(&key);
        if !alone && modifiers & !MOD_SHIFT == 0 {
            return Err("Hold Ctrl or Alt with it, or it stops working for typing.".into());
        }
        if plain && modifiers & !MOD_SHIFT == MOD_CONTROL {
            return Err(format!(
                "{self} already does something inside most apps. Hold Alt with it too."
            ));
        }
        Ok(())
    }
}

impl fmt::Display for Keys {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&held(self.modifiers))?;
        to.write_str(&name_of(self.key).unwrap_or_default())
    }
}

/// `Ctrl+Alt+` while only those are held.
pub fn held(modifiers: u32) -> String {
    let names = MODIFIERS.iter().filter(|(bit, _)| modifiers & bit != 0);
    names.map(|(_, name)| format!("{name}+")).collect()
}

fn key_of(name: &str) -> Option<u32> {
    let same = |known: &&str| known.eq_ignore_ascii_case(name);
    if let Some((key, _)) = NAMED.iter().find(|(_, names)| names.iter().any(same)) {
        return Some(*key);
    }
    match name.as_bytes() {
        [key] if key.is_ascii_alphanumeric() => Some(u32::from(key.to_ascii_uppercase())),
        [b'f' | b'F', ..] => name[1..]
            .parse::<u32>()
            .ok()
            .filter(|number| (1..=24).contains(number))
            .map(|number| 0x6F + number),
        _ => None,
    }
}

fn name_of(key: u32) -> Option<String> {
    if let Some((_, names)) = NAMED.iter().find(|(known, _)| *known == key) {
        return Some(names[0].into());
    }
    match key {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(key).map(String::from),
        0x70..=0x87 => Some(format!("F{}", key - 0x6F)),
        _ => None,
    }
}
