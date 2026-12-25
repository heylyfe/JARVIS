#![forbid(unsafe_code)]

mod backend;
mod cloud_models;
mod config_backend;
mod history;
pub mod night;
mod persistence;
mod providers;
mod registry;
mod save;
mod schema;
mod store;
mod value;
mod what_changed;

pub use backend::{BackendError, BackendKind, Consent, SettingsBackend};
pub use cloud_models::{
    cloud_models, default_cloud_model, find_cloud_model, model_for_engine, CloudModel,
};
pub use config_backend::{PerUserConfigBackend, CONFIG_FILE_VERSION};
pub use history::{ApplyReport, ChangeKind, ChangeRecord, PersistenceStatus};
pub use persistence::{
    FilePersistence, MemoryPersistence, Persistence, PersistenceError, PersistentState,
};
pub use providers::{
    clipboard_config_from_values, clipboard_values, effective_reduced_motion,
    normalize_clipboard_hotkey, normalize_excluded_apps, normalize_push_to_talk_hotkey,
    normalize_screenshot_hotkey, normalize_screenshot_save_folder, register_providers,
    schema_for_key, screenshot_config_from_values, screenshot_values, theme_background,
    ClipboardSettingsProvider, EchoSettingsProvider, GamingSettingsProvider,
    HelperSettingsProvider, HotkeysSettingsProvider, JarvisHostSettingsProvider,
    PerformanceSettingsProvider, PillSettingsProvider, ProviderError, PushToTalkHotkey,
    ReducedMotionSettingsProvider, ResolvedTheme, ScreenshotSettingsProvider, ThemePreference,
    ThemeSettingsProvider, UpdaterSettingsProvider, VaultMcpSettingsProvider,
    CLIPBOARD_EXCLUDED_APPS, CLIPBOARD_HOTKEY, CLIPBOARD_MAX_AGE_SECONDS, CLIPBOARD_MAX_ENTRIES,
    CLIPBOARD_MAX_ENTRY_BYTES, CLIPBOARD_MAX_TOTAL_BYTES, CLIPBOARD_SENSITIVE_FILTER,
    DEFAULT_JARVIS_HOST_PUSH_TO_TALK_HOTKEY, ECHO_AGENTS, ECHO_BIG_ENGINE, ECHO_BIG_ENGINE_OFF,
    ECHO_BIG_MODEL, ECHO_BIG_URL, ECHO_CLIS, ECHO_CLOUD_SEES_SCREEN, ECHO_DRIVE_ENABLED,
    ECHO_ENGINE, ECHO_ENGINES, ECHO_ENGINE_FROM_FILE, ECHO_ENGINE_URL, ECHO_FAVORITES, ECHO_MODEL,
    ECHO_SHOW_OUTLINE, ECHO_SHOW_PILL, ECHO_VOICE_DRIVE, ECHO_WORDS, GAMING_MODE,
    HELPER_RECORD_CLIPBOARD, JARVIS_HOST_DFLASH2, JARVIS_HOST_ENGINE_UPDATES,
    JARVIS_HOST_PUSH_TO_TALK_HOTKEY, JARVIS_PILL_COMPANION, JARVIS_PILL_ENABLED,
    JARVIS_PILL_MY_PETS, JARVIS_PILL_REDUCED_MOTION, JARVIS_PILL_SHOW_OVER_FULLSCREEN,
    PERFORMANCE_MODE, PERFORMANCE_MODES, REDUCED_MOTION_SETTING, SCREENSHOT_ANNOTATE,
    SCREENSHOT_AUTO_SAVE, SCREENSHOT_DEFAULT_MODE, SCREENSHOT_HOTKEY, SCREENSHOT_NOTEPAD_VAULT,
    SCREENSHOT_NOTIFICATION, SCREENSHOT_SAVE_FOLDER, SCREENSHOT_SOUND, STARTUP_SETTING,
    THEME_SETTING, UPDATES_AUTOMATIC, UPDATES_CHANNEL, UPDATES_PINNED_VERSION, VAULT_MCP_EXCLUDE,
    VAULT_MCP_ROOT, VAULT_MCP_WRITES_ENABLED,
};
pub use registry::{Registry, RegistryError, SettingsProvider};
pub use save::Lock;
pub use schema::{
    is_protected_key, validate_key, Privilege, SafetyClass, SchemaError, SettingRule,
    SettingSchema, ValidationError, PROTECTED_KEY_PREFIXES,
};
pub use store::{SettingsError, SettingsStore};
pub use value::{SettingValue, ValueType};
pub use what_changed::{WhatChangedScreen, WhatChangedScreenError};
