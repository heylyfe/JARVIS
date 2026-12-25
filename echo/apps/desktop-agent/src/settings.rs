use settings::{
    model_for_engine, PerUserConfigBackend, SettingValue, SettingsBackend, ECHO_AGENTS,
    ECHO_BIG_ENGINE, ECHO_BIG_MODEL, ECHO_BIG_URL, ECHO_CLOUD_SEES_SCREEN, ECHO_DRIVE_ENABLED,
    ECHO_ENGINE, ECHO_ENGINE_FROM_FILE, ECHO_ENGINE_URL, ECHO_MODEL, ECHO_SHOW_PILL,
    ECHO_VOICE_DRIVE, ECHO_WORDS,
};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EchoSettings {
    pub drive_enabled: bool,
    /// Spoken tasks may use Drive. Only true when Drive is on and the pill is
    /// shown, because the pill is what shows the stop key.
    pub voice_drive: bool,
    /// Other AI programs may ask for tasks. Each one asks the person first.
    pub agents: bool,
}

impl EchoSettings {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let mut backend = backend(path)?;
        let drive_enabled = flag(&mut backend, ECHO_DRIVE_ENABLED, false)?;
        let show_pill = flag(&mut backend, ECHO_SHOW_PILL, true)?;
        Ok(Self {
            drive_enabled,
            voice_drive: drive_enabled && flag(&mut backend, ECHO_VOICE_DRIVE, false)? && show_pill,
            agents: flag(&mut backend, ECHO_AGENTS, false)? && show_pill,
        })
    }
}

/// The engine and models picked in Settings. None keeps the config file's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModelSettings {
    pub engine: Option<String>,
    pub url: String,
    pub model: String,
    pub big_engine: Option<String>,
    pub big_url: String,
    pub big_model: String,
    pub words: Vec<String>,
    pub cloud_sees_screen: bool,
}

impl ModelSettings {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let mut backend = backend(path)?;
        let words = match read(&mut backend, ECHO_WORDS)? {
            None => Vec::new(),
            Some(SettingValue::StringList(words)) => words,
            Some(other) => return Err(format!("{ECHO_WORDS} must be a list, got {other}")),
        };
        let cloud_sees_screen = flag(&mut backend, ECHO_CLOUD_SEES_SCREEN, false)?;
        let mut text = |key: &str| match read(&mut backend, key)? {
            None => Ok(String::new()),
            Some(SettingValue::String(value)) => Ok(value),
            Some(other) => Err(format!("{key} must be text, got {other}")),
        };
        let picked =
            |engine: String| Some(engine).filter(|e| !e.is_empty() && e != ECHO_ENGINE_FROM_FILE);
        let engine = text(ECHO_ENGINE)?;
        let big_engine = text(ECHO_BIG_ENGINE)?;
        Ok(Self {
            url: text(ECHO_ENGINE_URL)?,
            model: model_for_engine(&engine, &text(ECHO_MODEL)?),
            big_url: text(ECHO_BIG_URL)?,
            big_model: model_for_engine(&big_engine, &text(ECHO_BIG_MODEL)?),
            engine: picked(engine),
            big_engine: picked(big_engine),
            words,
            cloud_sees_screen,
        })
    }
}

fn backend(path: Option<&Path>) -> Result<PerUserConfigBackend, String> {
    Ok(PerUserConfigBackend::new(match path {
        Some(path) => path.to_path_buf(),
        None => PerUserConfigBackend::default_path().map_err(|error| error.to_string())?,
    }))
}

fn read(backend: &mut PerUserConfigBackend, key: &str) -> Result<Option<SettingValue>, String> {
    backend
        .read(key)
        .map_err(|error| format!("could not read Echo Settings: {error}"))
}

fn flag(backend: &mut PerUserConfigBackend, key: &str, default: bool) -> Result<bool, String> {
    match read(backend, key)? {
        None => Ok(default),
        Some(SettingValue::Bool(value)) => Ok(value),
        Some(other) => Err(format!("{key} must be a boolean, got {other}")),
    }
}
