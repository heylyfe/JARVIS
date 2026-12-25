//! This user's own choices in Windows that LyfeOS can change. The list is fixed
//! and reviewed here: nothing outside it can be read or written, nothing needs
//! administrator rights, and Defender, Windows Update, Secure Boot and the like
//! are never in it. All but `windows.ads.installs` and `windows.apps.background` are also in Windows' own Settings app.

use settings::{
    BackendError, BackendKind, PerUserConfigBackend, SafetyClass, SettingRule, SettingSchema,
    SettingValue, SettingsBackend, SettingsProvider,
};
use std::collections::HashMap;

/// Where Windows keeps one choice, as a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Where {
    /// Numbers under HKEY_CURRENT_USER that change together; the first counts.
    User(&'static str, &'static [&'static str]),
    /// A call that Microsoft documents for apps.
    Call(Call),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Call {
    PointerSpeed,
    PointerPrecision,
    WheelLines,
    ScrollUnderPointer,
    MainButton,
    DoubleClickTime,
    FindPointer,
    KeyboardDelay,
    KeyboardSpeed,
    StickyShortcut,
    NotificationTime,
    Animations,
    CaretWidth,
    Snap,
    FileEndings,
    HiddenFiles,
    HideDesktopIcons,
    HideTaskbar,
    LightOrDark,
    /// In minutes, on mains power.
    ScreenOff,
    Sleep,
    /// Balanced, saving or fast, on mains power.
    PowerMode,
    HybridSleep,
    UsbSleep,
    LinkSleep,
    WindowedGames,
}

/// Reads and writes the numbers. The real one is Windows.
pub trait Windows {
    /// `None` when nobody ever chose, so Windows does what it came with.
    fn get(&self, at: Where) -> Result<Option<u32>, String>;
    fn set(&mut self, at: Where, number: u32) -> Result<(), String>;
}

/// Stands in for Windows in tests.
#[derive(Default)]
pub struct Pretend(pub HashMap<Where, u32>);

impl Windows for Pretend {
    fn get(&self, at: Where) -> Result<Option<u32>, String> {
        Ok(self.0.get(&at).copied())
    }

    fn set(&mut self, at: Where, number: u32) -> Result<(), String> {
        self.0.insert(at, number);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    /// What Windows comes with, and the numbers for off and on.
    Switch(bool, [u32; 2]),
    /// What Windows comes with, and each choice with its number.
    Choice(&'static str, &'static [(&'static str, u32)]),
    /// What Windows comes with, the least and the most.
    Number(i64, i64, i64),
}

#[derive(Debug)]
pub struct Pref {
    pub key: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    /// Other words that find it.
    pub words: &'static str,
    kind: Kind,
    at: Where,
}

const ON: Kind = Kind::Switch(true, [0, 1]);
const OFF: Kind = Kind::Switch(false, [0, 1]);

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const DEVELOPER: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings";
const COLOURS: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const OFFERS: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";

const fn pref(
    key: &'static str,
    (name, hint): (&'static str, &'static str),
    words: &'static str,
    kind: Kind,
    at: Where,
) -> Pref {
    Pref {
        key,
        name,
        hint,
        words,
        kind,
        at,
    }
}

const fn user(folder: &'static str, names: &'static [&'static str]) -> Where {
    Where::User(folder, names)
}

/// Names and numbers from Microsoft's "Reference for Windows 11 settings" and
/// "Reference for common Windows settings" where they list them (read
/// 2026-12-23), otherwise as Windows 11's Settings app writes them.
pub const PREFS: &[Pref] = &[
    // The look.
    pref(
        "windows.look.mode",
        ("Light or dark", "Windows, its taskbar and LyfeOS"),
        "theme dark light mode sombre clair",
        Kind::Choice("Light", &[("Dark", 0), ("Light", 1)]),
        Where::Call(Call::LightOrDark),
    ),
    pref(
        "windows.look.transparency",
        (
            "See-through taskbar and menus",
            "Off is solid and a little lighter on the graphics card",
        ),
        "transparency glass blur acrylic",
        ON,
        user(COLOURS, &["EnableTransparency"]),
    ),
    // Taskbar.
    pref(
        "windows.taskbar.side",
        ("Taskbar buttons", ""),
        "alignment start left centre center middle barre",
        Kind::Choice("Middle", &[("Left", 0), ("Middle", 1)]),
        user(ADVANCED, &["TaskbarAl"]),
    ),
    pref(
        "windows.taskbar.search",
        ("Search on the taskbar", ""),
        "box icon hide",
        Kind::Choice(
            "Box",
            &[("Hidden", 0), ("Icon", 1), ("Icon and name", 3), ("Box", 2)],
        ),
        user(
            r"Software\Microsoft\Windows\CurrentVersion\Search",
            &["SearchboxTaskbarMode"],
        ),
    ),
    pref(
        "windows.taskbar.group",
        (
            "One button per app",
            "Never shows every window with its name",
        ),
        "combine labels group ungroup",
        Kind::Choice("Always", &[("Always", 0), ("When full", 1), ("Never", 2)]),
        user(ADVANCED, &["TaskbarGlomLevel"]),
    ),
    pref(
        "windows.taskbar.hide",
        (
            "Hide the taskbar",
            "It comes back when the pointer touches the edge",
        ),
        "autohide auto-hide automatically",
        OFF,
        Where::Call(Call::HideTaskbar),
    ),
    pref(
        "windows.taskbar.seconds",
        ("Seconds in the clock", ""),
        "time heure",
        OFF,
        user(ADVANCED, &["ShowSecondsInSystemClock"]),
    ),
    pref(
        "windows.taskbar.end_task",
        (
            "End task on a right click",
            "Closes an app that is stuck, from its taskbar button",
        ),
        "kill force close frozen",
        OFF,
        user(DEVELOPER, &["TaskbarEndTask"]),
    ),
    pref(
        "windows.taskbar.task_view",
        ("Task view button", "Shows all windows and desktops"),
        "virtual desktops",
        ON,
        user(ADVANCED, &["ShowTaskViewButton"]),
    ),
    pref(
        "windows.taskbar.badges",
        ("Numbers on app buttons", "Such as unread messages"),
        "badges unread",
        ON,
        user(ADVANCED, &["TaskbarBadges"]),
    ),
    pref(
        "windows.taskbar.flash",
        ("Buttons flash when an app needs you", ""),
        "flashing attention orange",
        ON,
        user(ADVANCED, &["TaskbarFlashing"]),
    ),
    // Files and the desktop.
    pref(
        "windows.files.endings",
        (
            "File name endings",
            "Such as .txt and .exe, which helps to spot fakes",
        ),
        "extensions show hide fichier",
        OFF,
        Where::Call(Call::FileEndings),
    ),
    pref(
        "windows.files.hidden",
        ("Hidden files", ""),
        "show invisible fichiers cachés",
        OFF,
        Where::Call(Call::HiddenFiles),
    ),
    pref(
        "windows.files.start",
        ("File Explorer opens", ""),
        "this pc home quick access launch",
        Kind::Choice("Home", &[("Home", 2), ("This PC", 1)]),
        user(ADVANCED, &["LaunchTo"]),
    ),
    pref(
        "windows.desktop.icons",
        ("Icons on the desktop", ""),
        "hide clean bureau",
        Kind::Switch(true, [1, 0]),
        Where::Call(Call::HideDesktopIcons),
    ),
    // Windows side by side.
    pref(
        "windows.snap.on",
        (
            "Windows stick to the edges",
            "Drag one to a side to fill half of the screen",
        ),
        "snap split screen",
        ON,
        Where::Call(Call::Snap),
    ),
    pref(
        "windows.snap.layouts",
        ("Layouts over the maximise button", ""),
        "snap maximize flyout",
        ON,
        user(ADVANCED, &["EnableSnapAssistFlyout"]),
    ),
    pref(
        "windows.snap.shake",
        ("Shake a window to hide the others", ""),
        "aero shake minimise",
        Kind::Switch(false, [1, 0]),
        user(ADVANCED, &["DisallowShaking"]),
    ),
    // Power.
    pref(
        "windows.power.screen",
        ("Screen turns off after", ""),
        "power monitor display timeout écran veille",
        Kind::Number(10, 0, 1440),
        Where::Call(Call::ScreenOff),
    ),
    pref(
        "windows.power.sleep",
        ("PC sleeps after", ""),
        "power standby hibernate veille",
        Kind::Number(30, 0, 1440),
        Where::Call(Call::Sleep),
    ),
    pref(
        "windows.tweaks.power_mode",
        (
            "Power mode of Windows",
            "Fastest can help a little in games, with more heat and noise",
        ),
        "best performance balanced efficiency cpu epp boost plan fps",
        Kind::Choice(
            "Balanced",
            &[("Saving", 1), ("Balanced", 0), ("Fastest", 2)],
        ),
        Where::Call(Call::PowerMode),
    ),
    pref(
        "windows.tweaks.hybrid_sleep",
        (
            "Keep a copy of my work when the PC sleeps",
            "Off writes less to the SSD, but a power cut then loses it",
        ),
        "hybrid sleep hibernate ssd wear veille",
        ON,
        Where::Call(Call::HybridSleep),
    ),
    pref(
        "windows.tweaks.usb_sleep",
        (
            "USB devices may sleep",
            "Try off if a mouse, headset or controller drops out",
        ),
        "selective suspend disconnect input lag controller",
        ON,
        Where::Call(Call::UsbSleep),
    ),
    pref(
        "windows.tweaks.link_sleep",
        (
            "Graphics card and SSD save power",
            "Try off for black screens or short freezes. Uses more power",
        ),
        "pcie aspm link state power management stutter gpu nvme",
        Kind::Choice("A little", &[("Off", 0), ("A little", 1), ("Most", 2)]),
        Where::Call(Call::LinkSleep),
    ),
    // Mouse and keyboard.
    pref(
        "windows.mouse.speed",
        ("Pointer speed", ""),
        "mouse sensitivity dpi souris",
        Kind::Number(10, 1, 20),
        Where::Call(Call::PointerSpeed),
    ),
    pref(
        "windows.mouse.precision",
        (
            "Speed up with fast moves",
            "Off makes aiming in games the same every time",
        ),
        "enhance pointer precision acceleration mouse game aim",
        ON,
        Where::Call(Call::PointerPrecision),
    ),
    pref(
        "windows.mouse.lines",
        ("Lines for each turn of the wheel", ""),
        "scroll mouse",
        Kind::Number(3, 1, 20),
        Where::Call(Call::WheelLines),
    ),
    pref(
        "windows.mouse.under",
        (
            "Scroll what the pointer is over",
            "Without clicking it first",
        ),
        "inactive windows hover mouse",
        Kind::Switch(true, [0, 2]),
        Where::Call(Call::ScrollUnderPointer),
    ),
    pref(
        "windows.mouse.button",
        ("Main button", ""),
        "left handed swap mouse gaucher",
        Kind::Choice("Left", &[("Left", 0), ("Right", 1)]),
        Where::Call(Call::MainButton),
    ),
    pref(
        "windows.mouse.double_click",
        ("Time for a double click", "In thousandths of a second"),
        "mouse speed",
        Kind::Number(500, 200, 900),
        Where::Call(Call::DoubleClickTime),
    ),
    pref(
        "windows.mouse.find",
        ("Ctrl shows where the pointer is", ""),
        "find mouse locate lost circle",
        OFF,
        Where::Call(Call::FindPointer),
    ),
    pref(
        "windows.keyboard.delay",
        ("A held key repeats after", ""),
        "repeat delay clavier",
        Kind::Choice(
            "Short",
            &[
                ("Very short", 0),
                ("Short", 1),
                ("Long", 2),
                ("Very long", 3),
            ],
        ),
        Where::Call(Call::KeyboardDelay),
    ),
    pref(
        "windows.keyboard.speed",
        ("Speed of a held key", ""),
        "repeat rate clavier",
        Kind::Number(31, 0, 31),
        Where::Call(Call::KeyboardSpeed),
    ),
    pref(
        "windows.keyboard.sticky",
        (
            "Shift five times asks for Sticky Keys",
            "Off stops it from popping up in games",
        ),
        "sticky keys shift game popup touches rémanentes",
        ON,
        Where::Call(Call::StickyShortcut),
    ),
    // Notifications.
    pref(
        "windows.notifications.on",
        ("Notifications from other apps", ""),
        "windows toast alerts",
        ON,
        user(
            r"Software\Microsoft\Windows\CurrentVersion\PushNotifications",
            &["ToastEnabled"],
        ),
    ),
    pref(
        "windows.notifications.time",
        ("A notification stays for", ""),
        "dismiss seconds duration",
        Kind::Number(5, 5, 300),
        Where::Call(Call::NotificationTime),
    ),
    // Copy and capture.
    pref(
        "windows.clipboard.history",
        (
            "Clipboard history of Windows",
            "LyfeOS Clipboard keeps its own, so you need only one",
        ),
        "copy paste win v",
        OFF,
        user(r"Software\Microsoft\Clipboard", &["EnableClipboardHistory"]),
    ),
    pref(
        "windows.capture.print_screen",
        (
            "Print Screen opens the Snipping Tool",
            "Off gives it to LyfeOS Screenshot, on some PCs at the next sign-in",
        ),
        "screenshot key capture",
        ON,
        user(
            r"Control Panel\Keyboard",
            &["PrintScreenKeyForSnippingEnabled"],
        ),
    ),
    // Games.
    pref(
        "windows.games.mode",
        (
            "Game Mode of Windows",
            "Holds back updates and background work while you play",
        ),
        "performance fps",
        ON,
        user(r"Software\Microsoft\GameBar", &["AutoGameModeEnabled"]),
    ),
    pref(
        "windows.games.controller",
        ("Controller button opens Game Bar", ""),
        "xbox guide nexus",
        ON,
        user(
            r"Software\Microsoft\GameBar",
            &["UseNexusForGameBarEnabled"],
        ),
    ),
    pref(
        "windows.games.record",
        (
            "Record in the background while I play",
            "Costs some speed and disk space",
        ),
        "dvr clip capture what happened",
        OFF,
        user(
            r"Software\Microsoft\Windows\CurrentVersion\GameDVR",
            &["HistoricalCaptureEnabled"],
        ),
    ),
    pref(
        "windows.tweaks.windowed_games",
        (
            "Less delay for games in a window",
            "For DirectX 10 and 11. Start the game again afterwards",
        ),
        "optimizations for windowed games borderless flip latency directflip",
        OFF,
        Where::Call(Call::WindowedGames),
    ),
    // Privacy.
    pref(
        "windows.ads.start",
        ("Suggested apps in Start", ""),
        "ads recommendations tips publicité",
        ON,
        user(ADVANCED, &["Start_IrisRecommendations"]),
    ),
    pref(
        "windows.ads.settings",
        ("Suggestions in Windows Settings", ""),
        "ads content publicité",
        ON,
        user(
            OFFERS,
            &[
                "SubscribedContent-338393Enabled",
                "SubscribedContent-353694Enabled",
                "SubscribedContent-353696Enabled",
            ],
        ),
    ),
    pref(
        "windows.ads.tips",
        ("Tips and offers as notifications", ""),
        "ads suggestions publicité",
        ON,
        user(OFFERS, &["SubscribedContent-338389Enabled"]),
    ),
    pref(
        "windows.ads.lock",
        (
            "Tips on the lock screen",
            "Only while your own picture is on it",
        ),
        "ads fun facts",
        ON,
        user(
            OFFERS,
            &[
                "SubscribedContent-338387Enabled",
                "RotatingLockScreenOverlayEnabled",
            ],
        ),
    ),
    pref(
        "windows.ads.files",
        ("OneDrive offers in File Explorer", ""),
        "ads sync provider",
        ON,
        user(ADVANCED, &["ShowSyncProviderNotifications"]),
    ),
    pref(
        "windows.ads.welcome",
        ("Welcome page after updates", ""),
        "ads whats new",
        ON,
        user(OFFERS, &["SubscribedContent-310093Enabled"]),
    ),
    pref(
        "windows.ads.finish",
        ("Reminders to finish setting up", ""),
        "ads scoobe nag",
        ON,
        user(
            r"Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement",
            &["ScoobeSystemSettingEnabled"],
        ),
    ),
    pref(
        "windows.ads.id",
        ("Apps may follow me with an ad number", ""),
        "advertising id tracking pistage",
        ON,
        user(
            r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
            &["Enabled"],
        ),
    ),
    pref(
        "windows.ads.personal",
        ("Offers based on how I use the PC", ""),
        "tailored experiences diagnostic data",
        ON,
        user(
            r"Software\Microsoft\Windows\CurrentVersion\Privacy",
            &["TailoredExperiencesWithDiagnosticDataEnabled"],
        ),
    ),
    pref(
        "windows.ads.installs",
        (
            "Apps that install themselves",
            "Games and offers that Microsoft picks",
        ),
        "ads silent candy crush publicité",
        ON,
        user(OFFERS, &["SilentInstalledAppsEnabled"]),
    ),
    pref(
        "windows.apps.background",
        (
            "Store apps run in the background",
            "Off saves memory, but their messages and alarms can be missed",
        ),
        "memory ram lighter notifications arrière-plan",
        // Windows counts whether it is forbidden.
        Kind::Switch(true, [1, 0]),
        user(
            r"Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications",
            &["GlobalUserDisabled"],
        ),
    ),
    pref(
        "windows.privacy.typing",
        (
            "Samples of what I type",
            "Microsoft uses them to improve its suggestions",
        ),
        "telemetry inking tracking keyboard clavier",
        ON,
        user(r"Software\Microsoft\Input\TIPC", &["Enabled"]),
    ),
    pref(
        "windows.privacy.dictionary",
        (
            "Learn my words and handwriting",
            "Windows keeps a list for its suggestions",
        ),
        "telemetry inking typing personal dictionary",
        Kind::Switch(true, [1, 0]),
        user(
            r"Software\Microsoft\InputPersonalization",
            &[
                "RestrictImplicitTextCollection",
                "RestrictImplicitInkCollection",
            ],
        ),
    ),
    pref(
        "windows.privacy.speech",
        (
            "Send my voice to Microsoft",
            "For Windows' own dictation. LyfeOS listens on this PC",
        ),
        "telemetry online speech recognition microphone voix",
        ON,
        user(
            r"Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy",
            &["HasAccepted"],
        ),
    ),
    pref(
        "windows.privacy.launches",
        (
            "Remember which apps I open",
            "Start uses it to show the ones you use most",
        ),
        "track app launches",
        ON,
        user(ADVANCED, &["Start_TrackProgs"]),
    ),
    pref(
        "windows.privacy.searches",
        (
            "Remember what I search for",
            "Windows Search keeps the list on this PC",
        ),
        "search history historique",
        ON,
        user(
            r"Software\Microsoft\Windows\CurrentVersion\SearchSettings",
            &["IsDeviceSearchHistoryEnabled"],
        ),
    ),
    pref(
        "windows.privacy.languages",
        ("Websites may see my languages", ""),
        "language list accept",
        Kind::Switch(true, [1, 0]),
        user(
            r"Control Panel\International\User Profile",
            &["HttpAcceptLanguageOptOut"],
        ),
    ),
    // Ease of use.
    pref(
        "windows.ease.animations",
        (
            "Movement in Windows",
            "Windows that slide and fade. Off feels faster",
        ),
        "animation effects motion",
        ON,
        Where::Call(Call::Animations),
    ),
    pref(
        "windows.ease.scroll_bars",
        ("Scroll bars hide until needed", ""),
        "always show scrollbars",
        ON,
        user(r"Control Panel\Accessibility", &["DynamicScrollbars"]),
    ),
    pref(
        "windows.ease.caret",
        ("Thickness of the typing line", ""),
        "text cursor caret width",
        Kind::Number(1, 1, 20),
        Where::Call(Call::CaretWidth),
    ),
];

/// The part of `DirectXUserGlobalSettings` that is [`Call::WindowedGames`]. The
/// text holds other switches of Windows too, as `Name=1;Other=0;`.
const WINDOWED: &str = "SwapEffectUpgradeEnable";

pub fn windowed_in(text: &str) -> u32 {
    let mut parts = text.split(';').filter_map(|part| part.split_once('='));
    u32::from(parts.any(|(name, value)| name.trim() == WINDOWED && value.trim() == "1"))
}

/// The same text with that switch set, and the others as they were.
pub fn with_windowed(text: &str, number: u32) -> String {
    let mut all: String = text
        .split(';')
        .filter(|part| !part.trim().is_empty() && !part.trim().starts_with(WINDOWED))
        .map(|part| format!("{part};"))
        .collect();
    all.push_str(&format!("{WINDOWED}={number};"));
    all
}

pub fn pref_of(key: &str) -> Option<&'static Pref> {
    PREFS.iter().find(|pref| pref.key == key)
}

impl Pref {
    fn schema(&self) -> SettingSchema {
        let (default, rule) = match self.kind {
            Kind::Switch(default, _) => (default.into(), SettingRule::Boolean),
            Kind::Choice(default, choices) => {
                let options = choices.iter().map(|(name, _)| (*name).to_owned()).collect();
                (default.into(), SettingRule::Choice { options })
            }
            Kind::Number(default, min, max) => {
                let (min, max) = (Some(min), Some(max));
                (default.into(), SettingRule::Integer { min, max })
            }
        };
        let schema = SettingSchema::new(self.key, default, rule).expect("a valid Windows choice");
        schema.with_safety(SafetyClass::WindowsPreference)
    }

    /// `None` for a number that Windows did not get from its own Settings.
    fn value(&self, number: u32) -> Option<SettingValue> {
        match self.kind {
            Kind::Switch(_, [off, on]) => [(off, false), (on, true)]
                .iter()
                .find(|(known, _)| *known == number)
                .map(|(_, value)| (*value).into()),
            Kind::Choice(_, choices) => choices
                .iter()
                .find(|(_, known)| *known == number)
                .map(|(name, _)| (*name).into()),
            Kind::Number(_, least, most) => {
                let number = i64::from(number);
                (least..=most).contains(&number).then(|| number.into())
            }
        }
    }

    fn number(&self, value: &SettingValue) -> Option<u32> {
        match (self.kind, value) {
            (Kind::Switch(_, numbers), SettingValue::Bool(on)) => Some(numbers[usize::from(*on)]),
            (Kind::Choice(_, choices), SettingValue::String(name)) => choices
                .iter()
                .find(|(known, _)| known == name)
                .map(|(_, number)| *number),
            (Kind::Number(..), SettingValue::Integer(number)) => u32::try_from(*number).ok(),
            _ => None,
        }
    }
}

pub(crate) struct WindowsProvider;

impl SettingsProvider for WindowsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        PREFS.iter().map(Pref::schema).collect()
    }
}

/// LyfeOS's settings file, and the list above.
pub struct Backend {
    pub(crate) file: PerUserConfigBackend,
    pub(crate) windows: Box<dyn Windows>,
}

impl SettingsBackend for Backend {
    fn kind(&self) -> BackendKind {
        self.file.kind()
    }

    fn kind_of(&self, key: &str) -> BackendKind {
        if pref_of(key).is_some() {
            BackendKind::WindowsPreferences
        } else {
            self.file.kind()
        }
    }

    fn refresh(&mut self) {
        self.file.refresh();
    }

    fn read(&mut self, key: &str) -> Result<Option<SettingValue>, BackendError> {
        let Some(pref) = pref_of(key) else {
            return self.file.read(key);
        };
        let number = self.windows.get(pref.at).map_err(BackendError::new)?;
        Ok(number.and_then(|number| pref.value(number)))
    }

    fn write(
        &mut self,
        key: &str,
        value: &SettingValue,
        privileged: bool,
    ) -> Result<(), BackendError> {
        let Some(pref) = pref_of(key) else {
            return self.file.write(key, value, privileged);
        };
        let number = pref.number(value).filter(|_| !privileged);
        let number = number.ok_or_else(|| BackendError::new(format!("not a value for {key}")))?;
        self.windows.set(pref.at, number).map_err(BackendError::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn windowed_games_leave_the_other_graphics_switches_alone() {
        assert_eq!(windowed_in(""), 0);
        assert_eq!(with_windowed("", 1), "SwapEffectUpgradeEnable=1;");
        let text = "VRROptimizeEnable=1;SwapEffectUpgradeEnable=1;AutoHDREnable=0;";
        assert_eq!(windowed_in(text), 1);
        let off = with_windowed(text, 0);
        assert_eq!(
            off,
            "VRROptimizeEnable=1;AutoHDREnable=0;SwapEffectUpgradeEnable=0;"
        );
        assert_eq!(windowed_in(&off), 0);
    }

    #[test]
    fn every_choice_has_its_own_place_and_reads_back() {
        let (mut keys, mut places) = (HashSet::new(), HashSet::new());
        for pref in PREFS {
            assert!(keys.insert(pref.key), "{}", pref.key);
            assert!(places.insert(pref.at), "{}", pref.key);
            assert!(!settings::is_protected_key(pref.key), "{}", pref.key);
            let schema = pref.schema();
            let number = pref.number(schema.default_value()).unwrap();
            assert_eq!(pref.value(number).as_ref(), Some(schema.default_value()));
        }
    }

    #[test]
    fn only_harmless_parts_of_the_registry_are_named() {
        for pref in PREFS {
            let Where::User(folder, names) = pref.at else {
                continue;
            };
            assert!(!names.is_empty() && !folder.starts_with('\\'));
            for word in ["policies", "defender", "windowsupdate", "\\run"] {
                assert!(!folder.to_lowercase().contains(word), "{}", pref.key);
            }
        }
    }
}
