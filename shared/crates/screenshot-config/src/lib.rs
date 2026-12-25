use std::error::Error;
use std::fmt;
use std::str::FromStr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub message: String,
}

impl ConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for ConfigError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const ALT: Self = Self(1);
    pub const CTRL: Self = Self(2);
    pub const SHIFT: Self = Self(4);
    pub const WIN: Self = Self(8);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & 0x0f)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub modifiers: Modifiers,
    key: String,
}

impl Hotkey {
    pub fn new(modifiers: Modifiers, key: impl Into<String>) -> Result<Self, ConfigError> {
        let hotkey = Self {
            modifiers,
            key: normalize_key(&key.into())?,
        };
        hotkey.validate()?;
        Ok(hotkey)
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        normalize_key(&self.key)?;
        if self.modifiers.contains(Modifiers::WIN) {
            return Err(ConfigError::new(
                "Win shortcuts are reserved by Windows; use Ctrl or Alt",
            ));
        }
        if self.key == "ESC" {
            return Err(ConfigError::new("Esc is reserved to cancel a selection"));
        }
        if self.modifiers.contains(Modifiers::ALT)
            && matches!(self.key.as_str(), "F4" | "TAB" | "SPACE")
        {
            return Err(ConfigError::new(
                "Alt+F4, Alt+Tab, and Alt+Space are reserved by Windows",
            ));
        }
        if self.modifiers.contains(Modifiers::ALT)
            && !self.modifiers.contains(Modifiers::CTRL)
            && self.key == "PRINT_SCREEN"
        {
            return Err(ConfigError::new("Alt+PrintScreen is reserved by Windows"));
        }
        if self.modifiers.contains(Modifiers::CTRL)
            && self.modifiers.contains(Modifiers::ALT)
            && self.key == "DELETE"
        {
            return Err(ConfigError::new("Ctrl+Alt+Delete is reserved by Windows"));
        }
        if self.modifiers.contains(Modifiers::CTRL)
            && self.modifiers.contains(Modifiers::SHIFT)
            && self.key == "ESC"
        {
            return Err(ConfigError::new("Ctrl+Shift+Esc is reserved by Windows"));
        }
        if self.modifiers.is_empty()
            && self.key != "PRINT_SCREEN"
            && !function_key(&self.key).is_some_and(|number| number >= 13)
        {
            return Err(ConfigError::new(
                "an unmodified hotkey must be Print Screen or F13-F24",
            ));
        }
        if !self.modifiers.contains(Modifiers::CTRL)
            && !self.modifiers.contains(Modifiers::ALT)
            && !self.modifiers.is_empty()
        {
            return Err(ConfigError::new(
                "a modified hotkey must include Ctrl or Alt",
            ));
        }
        Ok(())
    }

    pub fn virtual_key(&self) -> Option<u32> {
        match self.key.as_str() {
            "PRINT_SCREEN" => Some(0x2c),
            "DELETE" => Some(0x2e),
            "SPACE" => Some(0x20),
            "TAB" => Some(0x09),
            "ESC" => Some(0x1b),
            key if key.len() == 1 && key.as_bytes()[0].is_ascii_uppercase() => {
                Some(u32::from(key.as_bytes()[0]))
            }
            key if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => {
                Some(u32::from(key.as_bytes()[0]))
            }
            key => other_key(key).or(function_key(key).map(|number| 0x70 + number - 1)),
        }
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (modifier, name) in [
            (Modifiers::CTRL, "Ctrl"),
            (Modifiers::ALT, "Alt"),
            (Modifiers::SHIFT, "Shift"),
            (Modifiers::WIN, "Win"),
        ] {
            if self.modifiers.contains(modifier) {
                write!(formatter, "{name}+")?;
            }
        }
        let key = match self.key.as_str() {
            "PRINT_SCREEN" => "PrintScreen",
            other => other,
        };
        formatter.write_str(key)
    }
}

impl FromStr for Hotkey {
    type Err = ConfigError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut modifiers = Modifiers::default();
        let mut key = None;
        for part in value.split('+') {
            let part = part.trim();
            if part.is_empty() {
                return Err(ConfigError::new("hotkey contains an empty component"));
            }
            let modifier = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => Some(Modifiers::CTRL),
                "alt" => Some(Modifiers::ALT),
                "shift" => Some(Modifiers::SHIFT),
                "win" | "windows" | "cmd" => Some(Modifiers::WIN),
                _ => None,
            };
            if let Some(modifier) = modifier {
                if key.is_some() {
                    return Err(ConfigError::new("hotkey modifiers must precede the key"));
                }
                modifiers.insert(modifier);
            } else if key.replace(part).is_some() {
                return Err(ConfigError::new("hotkey contains more than one key"));
            }
        }
        Self::new(
            modifiers,
            key.ok_or_else(|| ConfigError::new("hotkey has no key"))?,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureMode {
    #[default]
    Region,
    Monitor,
    ActiveWindow,
    Desktop,
}

impl CaptureMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Monitor => "monitor",
            Self::ActiveWindow => "active-window",
            Self::Desktop => "desktop",
        }
    }
}

impl FromStr for CaptureMode {
    type Err = ConfigError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "region" => Ok(Self::Region),
            "monitor" => Ok(Self::Monitor),
            "active-window" => Ok(Self::ActiveWindow),
            "desktop" => Ok(Self::Desktop),
            _ => Err(ConfigError::new(
                "default mode must be region, monitor, active-window or desktop",
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotConfig {
    pub hotkey: Hotkey,
    pub default_mode: CaptureMode,
    pub save_folder: String,
    pub auto_save: bool,
    pub sound: bool,
    pub notification: bool,
    pub annotate: bool,
    pub notepad_vault: String,
}

impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            hotkey: Hotkey::new(Modifiers::default(), "PRINT_SCREEN")
                .expect("the default Screenshot hotkey is valid"),
            default_mode: CaptureMode::Region,
            save_folder: String::new(),
            auto_save: false,
            sound: true,
            notification: true,
            annotate: false,
            notepad_vault: String::new(),
        }
    }
}

impl ScreenshotConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.hotkey.validate()?;
        validate_save_folder(&self.save_folder)?;
        validate_save_folder(&self.notepad_vault)
    }
}

pub fn validate_save_folder(value: &str) -> Result<(), ConfigError> {
    if value.is_empty() {
        return Ok(());
    }
    if value.chars().any(char::is_control) {
        return Err(ConfigError::new("save folder contains a control character"));
    }
    if value.starts_with("\\\\") || value.starts_with("//") {
        return Err(ConfigError::new(
            "save folder must be a local absolute path, not a UNC or device path",
        ));
    }
    let bytes = value.as_bytes();
    let windows_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let unix_root = value.starts_with('/');
    if !windows_drive && !unix_root {
        return Err(ConfigError::new(
            "save folder must be an absolute local path",
        ));
    }
    if value == "/" || value == "\\" {
        return Err(ConfigError::new("save folder cannot be a drive root"));
    }
    let remainder = if windows_drive { &value[2..] } else { value };
    if remainder.contains(':') {
        return Err(ConfigError::new("save folder contains an invalid colon"));
    }
    for component in value.split(['/', '\\']).skip(1) {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.ends_with(['.', ' '])
            || reserved_windows_name(component)
        {
            return Err(ConfigError::new(format!(
                "save folder contains an unsafe component: {component:?}"
            )));
        }
    }
    Ok(())
}

fn reserved_windows_name(component: &str) -> bool {
    let base = component
        .split('.')
        .next()
        .unwrap_or(component)
        .to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
}

fn normalize_key(value: &str) -> Result<String, ConfigError> {
    let compact = value
        .trim()
        .chars()
        .filter(|character| !matches!(character, ' ' | '_' | '-'))
        .flat_map(char::to_uppercase)
        .collect::<String>();
    let key = match compact.as_str() {
        "PRINTSCREEN" => "PRINT_SCREEN".to_owned(),
        "ESCAPE" => "ESC".to_owned(),
        "DEL" => "DELETE".to_owned(),
        " " => "SPACE".to_owned(),
        other => other.to_owned(),
    };
    let valid = key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric()
        || matches!(
            key.as_str(),
            "PRINT_SCREEN" | "DELETE" | "SPACE" | "TAB" | "ESC"
        )
        || other_key(&key).is_some()
        || function_key(&key).is_some();
    if valid {
        Ok(key)
    } else {
        Err(ConfigError::new(format!(
            "unsupported hotkey key: {value:?}"
        )))
    }
}

fn other_key(value: &str) -> Option<u32> {
    const KEYS: [(&str, u32); 11] = [
        ("BACKSPACE", 0x08),
        ("ENTER", 0x0D),
        ("PAGEUP", 0x21),
        ("PAGEDOWN", 0x22),
        ("END", 0x23),
        ("HOME", 0x24),
        ("LEFT", 0x25),
        ("UP", 0x26),
        ("RIGHT", 0x27),
        ("DOWN", 0x28),
        ("INSERT", 0x2D),
    ];
    let known = KEYS.iter().find(|(name, _)| *name == value);
    known.map(|(_, key)| *key)
}

fn function_key(value: &str) -> Option<u32> {
    let number = value.strip_prefix('F')?.parse::<u32>().ok()?;
    (1..=24).contains(&number).then_some(number)
}
