use hotkeys::{Keys, Saved, Shortcut};
use jarvis_pill::PillConfig;
use settings::{
    schema_for_key, PerUserConfigBackend, PushToTalkHotkey, SettingValue, SettingsBackend,
    JARVIS_HOST_DFLASH2, JARVIS_HOST_ENGINE_UPDATES, JARVIS_HOST_PUSH_TO_TALK_HOTKEY,
};
use std::path::PathBuf;

pub struct HostSettings {
    pub pill: PillConfig,
    pub push_to_talk_hotkey: PushToTalkHotkey,
    pub dflash2: bool,
    pub engine_updates: bool,
}

pub fn load_host_settings(path: Option<PathBuf>) -> Result<HostSettings, String> {
    let path = match path {
        Some(path) => path,
        None => PerUserConfigBackend::default_path().map_err(|error| error.to_string())?,
    };
    let file = path.clone();
    let mut backend = PerUserConfigBackend::new(path);
    let pill = jarvis_pill::settings::config_from_backend(&mut backend)
        .map_err(|error| error.to_string())?;
    let hotkey =
        PushToTalkHotkey::parse(&read_string(&mut backend, JARVIS_HOST_PUSH_TO_TALK_HOTKEY)?)
            .map_err(|error| error.to_string())?;
    let keys = Keys::parse(&hotkey.label())?;
    if let Some(other) = Saved::from_file(&file).clash(Shortcut::Jarvis, keys) {
        let other = other.about();
        return Err(format!(
            "push-to-talk hotkey {keys} conflicts with {} ({}); choose a different {}",
            other.name, other.key, JARVIS_HOST_PUSH_TO_TALK_HOTKEY
        ));
    }
    Ok(HostSettings {
        pill,
        push_to_talk_hotkey: hotkey,
        dflash2: read_bool(&mut backend, JARVIS_HOST_DFLASH2)?,
        engine_updates: read_bool(&mut backend, JARVIS_HOST_ENGINE_UPDATES)?,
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
