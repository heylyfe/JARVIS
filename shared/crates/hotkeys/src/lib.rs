//! Every LyfeOS shortcut that works from any app: its name, its keys, and
//! where the person's own choice is saved. See README.md to add one.

mod keys;
#[cfg(windows)]
pub mod windows;

pub use keys::{held, Keys, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};

use serde_json::Value;
use std::path::{Path, PathBuf};

/// The setting for the Windows key pressed alone, one of [`WINDOWS_KEY_OPENS`].
pub const WINDOWS_KEY: &str = "hotkeys.windows_key";
/// The first one leaves the key to Windows.
pub const WINDOWS_KEY_OPENS: [&str; 3] = ["start", "search", "launcher"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Search,
    Launcher,
    ControlCentre,
    Clipboard,
    Terminal,
    Park,
    Parked,
    Screenshot,
    CopyText,
    LastScreenshot,
    PinScreenshot,
    PickColour,
    ScreenshotToNotepad,
    PasteNext,
    Jarvis,
    Dictation,
    QuickNote,
    CopyResult,
    RecordMacro,
    PlayMacro,
}

/// A card on the Shortcuts page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Open,
    Capture,
    Voice,
    /// Only while the app that has them is open.
    WhileOpen,
}

pub struct About {
    /// Its setting in the shared file.
    pub key: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    pub keys: &'static str,
    pub group: Group,
}

impl Shortcut {
    pub const ALL: [Self; 20] = [
        Self::Search,
        Self::Launcher,
        Self::ControlCentre,
        Self::Clipboard,
        Self::Terminal,
        Self::Park,
        Self::Parked,
        Self::Screenshot,
        Self::CopyText,
        Self::LastScreenshot,
        Self::PinScreenshot,
        Self::PickColour,
        Self::ScreenshotToNotepad,
        Self::PasteNext,
        Self::Jarvis,
        Self::Dictation,
        Self::QuickNote,
        Self::CopyResult,
        Self::RecordMacro,
        Self::PlayMacro,
    ];

    pub const fn about(self) -> About {
        const RESIDENT: &str = "While Screenshot runs in the background";
        const AUTOMATION: &str = "While Automation is open";
        let (key, name, hint, keys, group) = match self {
            Self::Search => ("hotkeys.search", "Search", "", "Alt+Space", Group::Open),
            Self::Launcher => (
                "hotkeys.launcher",
                "Launcher",
                "",
                "Ctrl+Space",
                Group::Open,
            ),
            Self::ControlCentre => (
                "hotkeys.control_centre",
                "Control Centre",
                "",
                "Ctrl+Alt+A",
                Group::Open,
            ),
            Self::Clipboard => (
                "clipboard.hotkey",
                "Clipboard history",
                "",
                "Ctrl+Alt+V",
                Group::Open,
            ),
            Self::Terminal => (
                "hotkeys.terminal",
                "Drop-down terminal",
                "Again to hide it",
                "Ctrl+Alt+Enter",
                Group::Open,
            ),
            Self::Park => (
                "hotkeys.park",
                "Park this window",
                "",
                "Ctrl+Alt+Down",
                Group::Open,
            ),
            Self::Parked => (
                "hotkeys.parked",
                "Parked windows",
                "",
                "Ctrl+Alt+Up",
                Group::Open,
            ),
            Self::Screenshot => (
                "screenshot.hotkey",
                "Take a screenshot",
                "",
                "PrintScreen",
                Group::Capture,
            ),
            Self::CopyText => (
                "hotkeys.copy_text",
                "Copy text from the screen",
                "",
                "Ctrl+Alt+T",
                Group::Capture,
            ),
            Self::LastScreenshot => (
                "hotkeys.last_screenshot",
                "Copy the last screenshot again",
                RESIDENT,
                "Ctrl+Alt+R",
                Group::Capture,
            ),
            Self::PinScreenshot => (
                "hotkeys.pin_screenshot",
                "Pin the last screenshot",
                RESIDENT,
                "Ctrl+Alt+P",
                Group::Capture,
            ),
            Self::PickColour => (
                "hotkeys.pick_colour",
                "Pick a colour from the screen",
                RESIDENT,
                "Ctrl+Alt+K",
                Group::Capture,
            ),
            Self::ScreenshotToNotepad => (
                "hotkeys.screenshot_to_notepad",
                "Screenshot into Notepad",
                RESIDENT,
                "Ctrl+Alt+N",
                Group::Capture,
            ),
            Self::PasteNext => (
                "hotkeys.paste_next",
                "Paste the next item",
                "While Clipboard has items waiting to paste in order",
                "Ctrl+Alt+B",
                Group::WhileOpen,
            ),
            Self::Jarvis => (
                "jarvis.host.push_to_talk_hotkey",
                "Talk to JARVIS",
                "Hold it while you speak. New keys count after JARVIS restarts",
                "Ctrl+Alt+J",
                Group::Voice,
            ),
            Self::Dictation => (
                "hotkeys.dictation",
                "Dictate text",
                "Hold it while you speak. New keys count after Dictation restarts",
                "Ctrl+Alt+D",
                Group::Voice,
            ),
            Self::QuickNote => (
                "hotkeys.quick_note",
                "New sticky note",
                "While Notes is open",
                "Ctrl+Alt+M",
                Group::WhileOpen,
            ),
            Self::CopyResult => (
                "hotkeys.copy_result",
                "Copy the result of Calculator",
                "While Calculator is open",
                "Ctrl+Alt+C",
                Group::WhileOpen,
            ),
            Self::RecordMacro => (
                "hotkeys.record_macro",
                "Record a macro, or stop",
                AUTOMATION,
                "Ctrl+Alt+F9",
                Group::WhileOpen,
            ),
            Self::PlayMacro => (
                "hotkeys.play_macro",
                "Play the chosen macro",
                AUTOMATION,
                "Ctrl+Alt+F10",
                Group::WhileOpen,
            ),
        };
        About {
            key,
            name,
            hint,
            keys,
            group,
        }
    }

    /// The one whose setting this is.
    pub fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|it| it.about().key == key)
    }

    /// Whether it can have these keys, or why not.
    pub fn check(self, keys: Keys) -> Result<(), String> {
        keys.check()?;
        if self.about().group == Group::Voice && keys.modifiers.count_ones() < 2 {
            return Err(
                "You hold these while you speak, so use two of Ctrl, Alt and Shift.".into(),
            );
        }
        // Dictation types where you are, and Enter or Space would type along.
        if self == Self::Dictation && !matches!(keys.key, 0x30..=0x5A | 0x70..=0x87) {
            return Err("Dictation needs a letter, a number or an F key.".into());
        }
        Ok(())
    }

    pub fn default_keys(self) -> Keys {
        Keys::parse(self.about().keys).expect("a test reads every default")
    }
}

/// The person's choices, read once.
pub struct Saved {
    shared: Value,
    launcher: Option<Keys>,
    search: Option<Keys>,
}

impl Saved {
    /// This user's own. Whatever cannot be read counts as not chosen.
    pub fn load() -> Self {
        let folder = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let shared = folder("LOCALAPPDATA").map(|at| at.join("LyfeOS/Settings/config.json"));
        let apps = folder("APPDATA").map(|at| at.join("LyfeOS"));
        Self::read(
            &shared.unwrap_or_default(),
            &apps
                .clone()
                .unwrap_or_default()
                .join("Launcher/config.json"),
            &apps.unwrap_or_default().join("Search/config.txt"),
        )
    }

    /// Only the shared file at `path`.
    pub fn from_file(path: &Path) -> Self {
        Self::read(path, Path::new(""), Path::new(""))
    }

    /// Only the key/value pairs given, shaped like the shared settings file.
    pub fn from_strings<'a, I>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (&'a str, &'a str)>,
    {
        let mut values = serde_json::Map::new();
        for (key, value) in pairs {
            values.insert(key.to_string(), serde_json::json!({ "value": value }));
        }
        Self {
            shared: serde_json::json!({ "values": values }),
            launcher: None,
            search: None,
        }
    }

    /// `shared` is the settings file of all apps. The own files of Launcher and
    /// Search are where their keys were saved before.
    pub fn read(shared: &Path, launcher: &Path, search: &Path) -> Self {
        let json = |path: &Path| -> Value {
            let bytes = std::fs::read(path).unwrap_or_default();
            serde_json::from_slice(&bytes).unwrap_or_default()
        };
        let search = std::fs::read_to_string(search).unwrap_or_default();
        let search = search.lines().rev().find_map(|line| {
            let (key, keys) = line.split_once('=')?;
            (key.trim() == "hotkey").then(|| Keys::parse(keys).ok())?
        });
        Self {
            shared: json(shared),
            launcher: json(launcher)["hotkey"]
                .as_str()
                .and_then(|keys| Keys::parse(keys).ok()),
            search,
        }
    }

    pub fn keys(&self, shortcut: Shortcut) -> Keys {
        let own = match shortcut {
            Shortcut::Launcher => self.launcher,
            Shortcut::Search => self.search,
            _ => None,
        };
        self.shared["values"][shortcut.about().key]["value"]
            .as_str()
            .and_then(|keys| Keys::parse(keys).ok())
            .or(own)
            .unwrap_or_else(|| shortcut.default_keys())
    }

    /// Another shortcut that has these keys.
    pub fn clash(&self, shortcut: Shortcut, keys: Keys) -> Option<Shortcut> {
        let mut others = Shortcut::ALL.into_iter().filter(|other| *other != shortcut);
        others.find(|other| self.keys(*other) == keys)
    }

    /// What the Windows key alone opens instead of Start.
    pub fn windows_key(&self) -> Option<Shortcut> {
        match self.shared["values"][WINDOWS_KEY]["value"].as_str() {
            Some("search") => Some(Shortcut::Search),
            Some("launcher") => Some(Shortcut::Launcher),
            _ => None,
        }
    }
}
