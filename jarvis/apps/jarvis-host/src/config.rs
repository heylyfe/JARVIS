//! Host settings come from the Jarvis settings file, the same file the
//! settings screen writes. On the default path the one-time import of old
//! LyfeOS values is read-only; the LyfeOS settings file is never written.

use hotkeys::{Keys, Saved, Shortcut};
use jarvis_pill::PillConfig;
use jarvis_settings::backend::JarvisBackend;
use jarvis_settings::settings::{JarvisSettings, Paths};
use settings::{
    schema_for_key, PushToTalkHotkey, SettingValue, SettingsBackend, ECHO_AGENTS,
    ECHO_DRIVE_ENABLED, ECHO_SHOW_PILL, ECHO_VOICE_DRIVE, JARVIS_HOST_DFLASH2,
    JARVIS_HOST_ENGINE_UPDATES, JARVIS_HOST_PUSH_TO_TALK_HOTKEY,
};
use std::path::PathBuf;

pub struct HostSettings {
    pub pill: PillConfig,
    pub push_to_talk_hotkey: PushToTalkHotkey,
    pub dflash2: bool,
    pub engine_updates: bool,
    /// Spoken tasks may use Drive (from `echo.drive_enabled`).
    pub drive_enabled: bool,
    /// Spoken tasks may use Drive hands-on; needs the pill to show the stop key.
    pub voice_drive: bool,
    /// Other AI programs may ask for tasks.
    pub agents: bool,
    /// The loaded Jarvis settings, used for the llama.cpp engine and model.
    pub jarvis: JarvisSettings,
    /// Files beside that settings file: API key, models folder, logs.
    pub jarvis_paths: Paths,
}

pub fn load_host_settings(path: Option<PathBuf>) -> Result<HostSettings, String> {
    let (mut backend, _status) = JarvisBackend::load(path.as_deref())?;
    let jarvis = backend.settings().clone();
    let jarvis_paths = backend.paths().clone();
    let pill = jarvis_pill::settings::config_from_backend(&mut backend)
        .map_err(|error| error.to_string())?;
    let hotkey =
        PushToTalkHotkey::parse(&read_string(&mut backend, JARVIS_HOST_PUSH_TO_TALK_HOTKEY)?)
            .map_err(|error| error.to_string())?;
    let keys = Keys::parse(&hotkey.label())?;
    let panic_keys = Keys::parse(crate::hotkey::ECHO_PANIC_HOTKEY)
        .map_err(|error| format!("Echo panic key is invalid: {error}"))?;
    if keys == panic_keys {
        return Err(format!(
            "push-to-talk hotkey {keys} is reserved for the Echo panic key ({}); choose a different {}",
            crate::hotkey::ECHO_PANIC_HOTKEY,
            JARVIS_HOST_PUSH_TO_TALK_HOTKEY
        ));
    }
    let saved = Saved::from_strings(
        backend
            .hotkey_strings()
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    );
    if let Some(other) = saved.clash(Shortcut::Jarvis, keys) {
        let other = other.about();
        return Err(format!(
            "push-to-talk hotkey {keys} conflicts with {} ({}); choose a different {}",
            other.name, other.key, JARVIS_HOST_PUSH_TO_TALK_HOTKEY
        ));
    }
    let drive_enabled = read_bool(&mut backend, ECHO_DRIVE_ENABLED)?;
    let show_pill = read_bool(&mut backend, ECHO_SHOW_PILL)?;
    let voice_drive = drive_enabled && read_bool(&mut backend, ECHO_VOICE_DRIVE)? && show_pill;
    let agents = read_bool(&mut backend, ECHO_AGENTS)? && show_pill;
    Ok(HostSettings {
        pill,
        push_to_talk_hotkey: hotkey,
        dflash2: read_bool(&mut backend, JARVIS_HOST_DFLASH2)?,
        engine_updates: read_bool(&mut backend, JARVIS_HOST_ENGINE_UPDATES)?,
        drive_enabled,
        voice_drive,
        agents,
        jarvis,
        jarvis_paths,
    })
}

fn read_string(backend: &mut dyn SettingsBackend, key: &str) -> Result<String, String> {
    match read(backend, key)? {
        SettingValue::String(value) => Ok(value),
        _ => Err(format!("{key} must be a string")),
    }
}

fn read_bool(backend: &mut dyn SettingsBackend, key: &str) -> Result<bool, String> {
    match read(backend, key)? {
        SettingValue::Bool(value) => Ok(value),
        _ => Err(format!("{key} must be on or off")),
    }
}

fn read(backend: &mut dyn SettingsBackend, key: &str) -> Result<SettingValue, String> {
    Ok(
        match backend.read(key).map_err(|error| error.to_string())? {
            Some(value) => value,
            None => schema_for_key(key)
                .ok_or_else(|| format!("missing schema for {key}"))?
                .default_value()
                .clone(),
        },
    )
}
