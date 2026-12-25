use crate::prefs::pref_of;
use hotkeys::Shortcut;
use notifications_core::settings as notifications;
use settings::night;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    None,
    Bytes,
    Seconds,
    /// Minutes after midnight.
    ClockMinutes,
    Minutes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    /// One line below the name, or nothing.
    pub hint: &'static str,
    /// Other words that find it.
    pub words: &'static str,
    pub unit: Unit,
}

const NAMES: &[(&str, &str, &str, Unit)] = &[
    (
        hotkeys::WINDOWS_KEY,
        "Windows key opens",
        "start menu search launcher shortcut hotkey keyboard raccourci touche",
        Unit::None,
    ),
    (
        "accessibility.reduced_motion",
        "Less motion in LyfeOS apps",
        "animation accessibility mouvement",
        Unit::None,
    ),
    (
        settings::STARTUP_SETTING,
        "Startup picture",
        "welcome animation bloom rose dream moon cat ascii accueil chat lune",
        Unit::None,
    ),
    (
        "appearance.theme",
        "Theme of LyfeOS apps",
        "dark light mode colour color contrast sombre clair",
        Unit::None,
    ),
    (
        night::DARK_WHEN,
        "Turn dark",
        "automatic sunset night schedule light evening coucher du soleil",
        Unit::None,
    ),
    (
        night::DARK_FROM,
        "Dark from",
        "schedule evening night hours",
        Unit::ClockMinutes,
    ),
    (
        night::DARK_UNTIL,
        "Light from",
        "schedule morning day hours",
        Unit::ClockMinutes,
    ),
    (
        "clipboard.excluded_apps",
        "Clipboard: apps it never records",
        "password privacy history",
        Unit::None,
    ),
    (
        "clipboard.retention.max_age_seconds",
        "Clipboard: forget items after",
        "history retention days",
        Unit::Seconds,
    ),
    (
        "clipboard.retention.max_entries",
        "Clipboard: how many items to keep",
        "history retention",
        Unit::None,
    ),
    (
        "clipboard.retention.max_entry_bytes",
        "Clipboard: largest item to keep",
        "history size",
        Unit::Bytes,
    ),
    (
        "clipboard.retention.max_total_bytes",
        "Clipboard: space for all items",
        "history size storage",
        Unit::Bytes,
    ),
    (
        "clipboard.sensitive_filter",
        "Clipboard: skip passwords and other secrets",
        "privacy sensitive",
        Unit::None,
    ),
    (
        "echo.agents",
        "Echo: Claude Code and Codex may ask to use my PC",
        "agent ai mcp claude codex program control",
        Unit::None,
    ),
    (
        "echo.big_engine",
        "Echo: bigger model",
        "agent ai model llm engine llama unsloth strata magnitude radiance claude codex chatgpt openai mistral api cloud",
        Unit::None,
    ),
    (
        "echo.big_model",
        "Echo: bigger model's name",
        "agent ai model llm loyal haiku sonnet opus fable luna terra sol astra mistral",
        Unit::None,
    ),
    (
        "echo.big_url",
        "Echo: bigger model's address",
        "agent ai model llm engine url port",
        Unit::None,
    ),
    (
        "echo.cloud_sees_screen",
        "Echo: cloud models may see my screen",
        "agent ai model claude codex chatgpt openai mistral api privacy",
        Unit::None,
    ),
    (
        "echo.clis",
        "Echo: other AI programs",
        "agent ai model cli acp command opencode vibe gemini copilot cursor qwen",
        Unit::None,
    ),
    (
        "echo.drive_enabled",
        "Echo: may use mouse and keyboard, after asking each time",
        "agent drive control ai",
        Unit::None,
    ),
    (
        "echo.engine",
        "Echo: quick model",
        "agent ai model llm engine llama unsloth strata magnitude radiance claude codex chatgpt openai mistral api cloud",
        Unit::None,
    ),
    (
        "echo.engines",
        "Echo: other engines",
        "agent ai model local cuda nvidia vllm lm studio tabby exllama add own",
        Unit::None,
    ),
    (
        "echo.engine_url",
        "Echo: quick model's address",
        "agent ai model llm engine url port",
        Unit::None,
    ),
    (
        "echo.favorite_models",
        "Echo: starred models",
        "agent ai model favourite star",
        Unit::None,
    ),
    (
        "echo.model",
        "Echo: quick model's name",
        "agent ai model llm lfm haiku sonnet opus fable luna terra sol astra mistral",
        Unit::None,
    ),
    (
        "echo.show_outline",
        "Echo: outline around the screen while it acts",
        "agent ai",
        Unit::None,
    ),
    (
        "echo.show_pill",
        "Echo: status pill while it acts",
        "agent ai",
        Unit::None,
    ),
    (
        "echo.voice_drive",
        "Echo: do what I say, asking only before risky steps",
        "agent voice drive control ai skydive jarvis",
        Unit::None,
    ),
    (
        "echo.words",
        "Echo: names and words I often say",
        "agent ai voice misheard vocabulary",
        Unit::None,
    ),
    (
        "performance.mode",
        "Performance mode",
        "power battery saver minimal light ai gaming speed memory fast slow",
        Unit::None,
    ),
    (
        "gaming.mode",
        "Game mode",
        "game gaming quiet jeu fps",
        Unit::None,
    ),
    (
        "helper.record_clipboard",
        "Save everything I copy",
        "helper clipboard history record",
        Unit::None,
    ),
    (
        "jarvis.host.dflash2",
        "JARVIS: DFlash2 for LFM 3",
        "ai model llm quicker faster speed vram draft speculative",
        Unit::None,
    ),
    (
        "jarvis.host.engine_updates",
        "JARVIS: look for newer AI engines",
        "llm llama.cpp strata unsloth update version speed",
        Unit::None,
    ),
    (
        "jarvis.pill.companion",
        "JARVIS: your companion",
        "pet cat sprite pixel animal compagnon chat",
        Unit::None,
    ),
    (
        "jarvis.pill.enabled",
        "JARVIS: status pill",
        "voice ai",
        Unit::None,
    ),
    (
        "jarvis.pill.my_pets",
        "JARVIS: pets you added",
        "companion code sprite pixel compagnon",
        Unit::None,
    ),
    (
        "jarvis.pill.reduced_motion",
        "JARVIS: less motion in the pill",
        "animation",
        Unit::None,
    ),
    (
        "jarvis.pill.show_over_fullscreen",
        "JARVIS: pill over full-screen apps",
        "game",
        Unit::None,
    ),
    (
        "screenshot.annotate",
        "Screenshot: draw on it before saving",
        "annotate edit",
        Unit::None,
    ),
    (
        "screenshot.auto_save",
        "Screenshot: save to a file by itself",
        "capture",
        Unit::None,
    ),
    (
        "screenshot.default_mode",
        "Screenshot: what it captures",
        "region window monitor desktop",
        Unit::None,
    ),
    (
        "screenshot.notepad_vault",
        "Screenshot: notes folder it can add to",
        "vault notepad",
        Unit::None,
    ),
    (
        "screenshot.notification",
        "Screenshot: notification after a capture",
        "",
        Unit::None,
    ),
    (
        "screenshot.save_folder",
        "Screenshot: folder to save in",
        "path pictures dossier",
        Unit::None,
    ),
    (
        "screenshot.sound",
        "Screenshot: shutter sound",
        "audio",
        Unit::None,
    ),
    (
        "updates.automatic",
        "LyfeOS updates: install by themselves",
        "automatic update",
        Unit::None,
    ),
    (
        "updates.channel",
        "LyfeOS updates: channel",
        "beta stable pinned",
        Unit::None,
    ),
    (
        "updates.pinned_version",
        "LyfeOS updates: version to stay on",
        "pinned",
        Unit::None,
    ),
    (
        "vault_mcp.exclude",
        "AI and your notes: folders it never reads",
        "vault mcp privacy",
        Unit::None,
    ),
    (
        "vault_mcp.root",
        "AI and your notes: notes folder",
        "vault mcp path",
        Unit::None,
    ),
    (
        "vault_mcp.writes.enabled",
        "AI and your notes: may change notes",
        "vault mcp write",
        Unit::None,
    ),
    (
        notifications::ENABLED,
        "Notifications from LyfeOS apps",
        "alerts toast",
        Unit::None,
    ),
    (
        notifications::QUIET_HOURS_ENABLED,
        "Notifications: quiet hours",
        "night do not disturb silence",
        Unit::None,
    ),
    (
        notifications::QUIET_HOURS_START,
        "Notifications: quiet hours start",
        "night",
        Unit::ClockMinutes,
    ),
    (
        notifications::QUIET_HOURS_END,
        "Notifications: quiet hours end",
        "morning",
        Unit::ClockMinutes,
    ),
    (
        notifications::SILENCE_WHILE_GAMING,
        "Notifications: silent while you play a game",
        "gaming",
        Unit::None,
    ),
    (
        notifications::CRITICAL_BREAKS_THROUGH,
        "Notifications: critical ones always show",
        "important",
        Unit::None,
    ),
    (
        notifications::RATE_LIMIT_PER_MINUTE,
        "Notifications: most per minute",
        "limit",
        Unit::None,
    ),
    (
        notifications::DEDUP_WINDOW_SECONDS,
        "Notifications: hide repeats for",
        "duplicate",
        Unit::Seconds,
    ),
    (
        notifications::HISTORY_MAX_ENTRIES,
        "Notifications: how many to keep in history",
        "",
        Unit::None,
    ),
    (
        notifications::HISTORY_MAX_AGE_DAYS,
        "Notifications: days to keep in history",
        "",
        Unit::None,
    ),
];

/// What a name alone does not say.
const HINTS: &[(&str, &str)] = &[
    (
        night::DARK_WHEN,
        "Sunset is worked out from your city in Weather",
    ),
    (
        night::DARK_FROM,
        "For set hours, and for sunset without a city",
    ),
    (
        "appearance.theme",
        "Only if LyfeOS should differ from Windows",
    ),
    ("clipboard.excluded_apps", "Put ; between apps"),
    (
        "clipboard.retention.max_age_seconds",
        "Such as 30 days. 0 is never",
    ),
    ("echo.agents", "You say yes on screen to each request"),
    ("echo.big_engine", "For long requests"),
    ("echo.big_url", "Empty is the usual one"),
    ("echo.cloud_sees_screen", "Names, text and a picture"),
    ("echo.clis", "OpenCode, Mistral Vibe or your own"),
    ("echo.engine", "For short requests"),
    ("echo.engines", "Your own on this PC, such as one for CUDA"),
    ("echo.engine_url", "Empty is the usual one"),
    ("echo.words", "Put ; between words"),
    ("gaming.mode", "LyfeOS goes quiet while a game runs"),
    ("performance.mode", "Control Centre says what each one does"),
    (
        "jarvis.host.dflash2",
        "Guesses ahead. Adds about 0.5 GB of graphics memory",
    ),
    (
        "jarvis.host.engine_updates",
        "When JARVIS starts. It only tells you",
    ),
    (
        "jarvis.pill.my_pets",
        "One code for each pet. Delete a code to remove it",
    ),
    (hotkeys::WINDOWS_KEY, "Pressed alone, and not in a game"),
    ("vault_mcp.exclude", "Put ; between folders"),
    ("updates.channel", "Beta gets new things first"),
];

fn unit_of(key: &str) -> Unit {
    match key {
        "windows.power.screen" | "windows.power.sleep" => Unit::Minutes,
        "windows.notifications.time" => Unit::Seconds,
        _ => Unit::None,
    }
}

pub fn describe(key: &str) -> Named {
    let known = HINTS.iter().find(|(known, _)| *known == key);
    let hint = known.map_or("", |(_, hint)| hint);
    if let Some(pref) = pref_of(key) {
        return Named {
            name: pref.name.into(),
            hint: pref.hint,
            words: pref.words,
            unit: unit_of(key),
        };
    }
    if let Some(shortcut) = Shortcut::of(key) {
        return Named {
            name: format!("Shortcut: {}", shortcut.about().name),
            hint: shortcut.about().hint,
            words: "hotkey keyboard key raccourci",
            unit: Unit::None,
        };
    }
    if let Some((_, name, words, unit)) = NAMES.iter().find(|entry| entry.0 == key) {
        return Named {
            name: (*name).to_owned(),
            hint,
            words,
            unit: *unit,
        };
    }
    for (source, _) in notifications::KNOWN_SOURCES {
        let app = source.replace(['-', '_'], " ");
        let name = if key == notifications::source_enabled_key(source) {
            format!("Notifications from {app}")
        } else if key == notifications::source_min_severity_key(source) {
            format!("Notifications from {app}: least important to show")
        } else {
            continue;
        };
        return Named {
            name,
            hint: "",
            words: "alerts severity",
            unit: Unit::None,
        };
    }
    // A setting added later still shows, under its key.
    Named {
        name: key.to_owned(),
        hint: "",
        words: "",
        unit: Unit::None,
    }
}
