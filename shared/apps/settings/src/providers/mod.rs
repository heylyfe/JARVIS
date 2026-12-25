mod clipboard;
mod echo;
mod gaming;
mod helper;
mod host;
mod hotkeys;
mod performance;
mod pill;
mod screenshot;
mod theme;
mod updater;
mod vault_mcp;

pub use clipboard::{
    clipboard_config_from_values, clipboard_values, normalize_clipboard_hotkey,
    normalize_excluded_apps, ClipboardSettingsProvider, CLIPBOARD_EXCLUDED_APPS, CLIPBOARD_HOTKEY,
    CLIPBOARD_MAX_AGE_SECONDS, CLIPBOARD_MAX_ENTRIES, CLIPBOARD_MAX_ENTRY_BYTES,
    CLIPBOARD_MAX_TOTAL_BYTES, CLIPBOARD_SENSITIVE_FILTER,
};
pub use echo::{
    EchoSettingsProvider, ECHO_AGENTS, ECHO_BIG_ENGINE, ECHO_BIG_ENGINE_OFF, ECHO_BIG_MODEL,
    ECHO_BIG_URL, ECHO_CLIS, ECHO_CLOUD_SEES_SCREEN, ECHO_DRIVE_ENABLED, ECHO_ENGINE, ECHO_ENGINES,
    ECHO_ENGINE_FROM_FILE, ECHO_ENGINE_URL, ECHO_FAVORITES, ECHO_MODEL, ECHO_SHOW_OUTLINE,
    ECHO_SHOW_PILL, ECHO_VOICE_DRIVE, ECHO_WORDS,
};
pub use gaming::{GamingSettingsProvider, GAMING_MODE};
pub use helper::{HelperSettingsProvider, HELPER_RECORD_CLIPBOARD};
pub use host::{
    normalize_push_to_talk_hotkey, JarvisHostSettingsProvider, PushToTalkHotkey,
    DEFAULT_JARVIS_HOST_PUSH_TO_TALK_HOTKEY, JARVIS_HOST_DFLASH2, JARVIS_HOST_ENGINE_UPDATES,
    JARVIS_HOST_PUSH_TO_TALK_HOTKEY,
};
pub use hotkeys::HotkeysSettingsProvider;
pub use performance::{PerformanceSettingsProvider, PERFORMANCE_MODE, PERFORMANCE_MODES};
pub use pill::{
    PillSettingsProvider, JARVIS_PILL_COMPANION, JARVIS_PILL_ENABLED, JARVIS_PILL_MY_PETS,
    JARVIS_PILL_REDUCED_MOTION, JARVIS_PILL_SHOW_OVER_FULLSCREEN,
};
pub use screenshot::{
    normalize_screenshot_hotkey, normalize_screenshot_save_folder, screenshot_config_from_values,
    screenshot_values, ScreenshotSettingsProvider, SCREENSHOT_ANNOTATE, SCREENSHOT_AUTO_SAVE,
    SCREENSHOT_DEFAULT_MODE, SCREENSHOT_HOTKEY, SCREENSHOT_NOTEPAD_VAULT, SCREENSHOT_NOTIFICATION,
    SCREENSHOT_SAVE_FOLDER, SCREENSHOT_SOUND,
};
pub use theme::{
    effective_reduced_motion, theme_background, ReducedMotionSettingsProvider, ResolvedTheme,
    ThemePreference, ThemeSettingsProvider, REDUCED_MOTION_SETTING, STARTUP_SETTING, THEME_SETTING,
};
pub use updater::{
    UpdaterSettingsProvider, UPDATES_AUTOMATIC, UPDATES_CHANNEL, UPDATES_PINNED_VERSION,
};
pub use vault_mcp::{
    VaultMcpSettingsProvider, VAULT_MCP_EXCLUDE, VAULT_MCP_ROOT, VAULT_MCP_WRITES_ENABLED,
};

use crate::{Registry, RegistryError, SettingSchema, SettingsProvider};
use std::error::Error;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderError {
    pub message: String,
}

impl ProviderError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for ProviderError {}

pub fn register_providers(registry: &mut Registry) -> Result<(), RegistryError> {
    registry.register_provider(&ThemeSettingsProvider)?;
    registry.register_provider(&ReducedMotionSettingsProvider)?;
    registry.register_provider(&ClipboardSettingsProvider)?;
    registry.register_provider(&EchoSettingsProvider)?;
    registry.register_provider(&GamingSettingsProvider)?;
    registry.register_provider(&PerformanceSettingsProvider)?;
    registry.register_provider(&HelperSettingsProvider)?;
    registry.register_provider(&HotkeysSettingsProvider)?;
    registry.register_provider(&UpdaterSettingsProvider)?;
    registry.register_provider(&PillSettingsProvider)?;
    registry.register_provider(&ScreenshotSettingsProvider)?;
    registry.register_provider(&JarvisHostSettingsProvider)?;
    registry.register_provider(&VaultMcpSettingsProvider)?;
    Ok(())
}

pub fn schema_for_key(key: &str) -> Option<SettingSchema> {
    ThemeSettingsProvider
        .settings()
        .into_iter()
        .chain(ReducedMotionSettingsProvider.settings())
        .chain(ClipboardSettingsProvider.settings())
        .chain(EchoSettingsProvider.settings())
        .chain(GamingSettingsProvider.settings())
        .chain(PerformanceSettingsProvider.settings())
        .chain(HelperSettingsProvider.settings())
        .chain(HotkeysSettingsProvider.settings())
        .chain(UpdaterSettingsProvider.settings())
        .chain(PillSettingsProvider.settings())
        .chain(ScreenshotSettingsProvider.settings())
        .chain(JarvisHostSettingsProvider.settings())
        .chain(VaultMcpSettingsProvider.settings())
        .find(|schema| schema.key() == key)
}
