use jarvis_settings::backend::JarvisBackend;
use jarvis_settings::settings::{JarvisSettings, Paths};
use serde_json::Value;
use settings::{
    model_for_engine, PerUserConfigBackend, SettingValue, SettingsBackend, ECHO_AGENTS,
    ECHO_BIG_ENGINE, ECHO_BIG_ENGINE_OFF, ECHO_BIG_MODEL, ECHO_BIG_URL, ECHO_CLOUD_SEES_SCREEN,
    ECHO_DRIVE_ENABLED, ECHO_ENGINE, ECHO_ENGINE_FROM_FILE, ECHO_ENGINE_URL, ECHO_MODEL,
    ECHO_SHOW_PILL, ECHO_VOICE_DRIVE, ECHO_WORDS,
};
use std::fs;
use std::path::{Path, PathBuf};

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
        match source(path)? {
            Source::Jarvis(path) => {
                let mut backend = load_jarvis_backend(&path)?;
                if !backend.settings().echo.enabled {
                    return Err(ECHO_OFF.to_string());
                }
                load_flags(&mut backend)
            }
            Source::Legacy(path) => {
                let mut backend = PerUserConfigBackend::new(path);
                load_flags(&mut backend)
            }
        }
    }
}

fn load_flags(backend: &mut dyn SettingsBackend) -> Result<EchoSettings, String> {
    let drive_enabled = flag(backend, ECHO_DRIVE_ENABLED, false)?;
    let show_pill = flag(backend, ECHO_SHOW_PILL, true)?;
    Ok(EchoSettings {
        drive_enabled,
        voice_drive: drive_enabled && flag(backend, ECHO_VOICE_DRIVE, false)? && show_pill,
        agents: flag(backend, ECHO_AGENTS, false)? && show_pill,
    })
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
    /// Jarvis's local llama.cpp key file, read when LLAMA_API_KEY is unset.
    pub api_key_file: Option<PathBuf>,
}

impl ModelSettings {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        match source(path)? {
            Source::Jarvis(path) => Self::load_jarvis(&path),
            Source::Legacy(path) => {
                let mut backend = PerUserConfigBackend::new(path);
                Self::load_legacy(&mut backend)
            }
        }
    }

    /// Old Echo / LyfeOS settings file: read the keys exactly as before.
    fn load_legacy(backend: &mut dyn SettingsBackend) -> Result<Self, String> {
        let words = read_words(backend)?;
        let cloud_sees_screen = flag(backend, ECHO_CLOUD_SEES_SCREEN, false)?;
        let mut text = |key: &str| match read(backend, key)? {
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
            api_key_file: None,
        })
    }

    /// Jarvis settings file: Echo and Jarvis share one brain choice and one
    /// llama.cpp engine port. The switch must be on, and the main brain must
    /// be picked and present before Echo may use it.
    fn load_jarvis(path: &Path) -> Result<Self, String> {
        let mut backend = load_jarvis_backend(path)?;
        let api_key_file = Some(backend.paths().api_key_file.clone());
        let settings = backend.settings().clone();
        if !settings.echo.enabled {
            return Err(ECHO_OFF.to_string());
        }
        let Some(main) = jarvis_settings::catalog::model(&settings.main_brain) else {
            return Err(
                "Echo is on, but no main brain is picked in Jarvis Settings. Pick a brain and download it first."
                    .to_string(),
            );
        };
        if jarvis_settings::catalog::find_model_file(&settings, main).is_none() {
            return Err(format!(
                "Echo is on, but the model file for {} was not found in the Jarvis models folder ({}). Download it in Jarvis Settings first.",
                main.name,
                settings.models_dir.display()
            ));
        }
        let url = format!("http://127.0.0.1:{}", settings.engine.port);
        let bigger = jarvis_settings::catalog::model(&settings.bigger_brain)
            .filter(|choice| choice.id != main.id)
            .filter(|choice| jarvis_settings::catalog::find_model_file(&settings, choice).is_some());
        let (big_engine, big_url, big_model) = match bigger {
            Some(choice) => (
                Some("llama.cpp".to_string()),
                url.clone(),
                choice.name.to_string(),
            ),
            None => (Some(ECHO_BIG_ENGINE_OFF.to_string()), String::new(), String::new()),
        };
        let words = read_words(&mut backend)?;
        let cloud_sees_screen = flag(&mut backend, ECHO_CLOUD_SEES_SCREEN, false)?;
        Ok(Self {
            engine: Some("llama.cpp".to_string()),
            url,
            model: main.name.to_string(),
            big_engine,
            big_url,
            big_model,
            words,
            cloud_sees_screen,
            api_key_file,
        })
    }
}

const ECHO_OFF: &str = "Echo is off. Turn it on in Jarvis Settings → Echo.";

enum Source {
    Legacy(PathBuf),
    Jarvis(PathBuf),
}

/// Finds the settings file Echo should read. With no explicit path it always
/// uses the Jarvis settings file in the same folder as Jarvis itself, creating
/// fresh defaults (Echo off) when it does not exist yet. An explicit path may
/// point to a Jarvis settings file or an old Echo / LyfeOS settings file.
fn source(path: Option<&Path>) -> Result<Source, String> {
    if let Some(path) = path {
        if is_jarvis_settings_file(path) {
            return Ok(Source::Jarvis(path.to_path_buf()));
        }
        return Ok(Source::Legacy(path.to_path_buf()));
    }
    if let Some(default) = default_jarvis_path() {
        return Ok(Source::Jarvis(default));
    }
    Ok(Source::Legacy(
        PerUserConfigBackend::default_path().map_err(|error| error.to_string())?,
    ))
}

fn default_jarvis_path() -> Option<PathBuf> {
    Paths::default_paths().ok().map(|paths| paths.config_file)
}

/// True for a Jarvis settings file, false for an old Echo / LyfeOS file.
pub(crate) fn is_jarvis_settings_file(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    if map.contains_key("values") {
        return false;
    }
    map.contains_key("main_brain")
        || map.contains_key("bigger_brain")
        || map.contains_key("models_dir")
        || map
            .get("echo")
            .and_then(Value::as_object)
            .is_some_and(|echo| echo.contains_key("enabled"))
}

fn load_jarvis_backend(path: &Path) -> Result<JarvisBackend, String> {
    let paths = Paths::for_config(path.to_path_buf(), None);
    let (settings, _status) = JarvisSettings::load(&paths)?;
    Ok(JarvisBackend::from_settings(settings, paths))
}

/// For the indicator: Some backend when the path is a Jarvis settings file.
pub(crate) fn jarvis_backend_for(path: Option<&Path>) -> Result<Option<JarvisBackend>, String> {
    match source(path)? {
        Source::Jarvis(path) => Ok(Some(load_jarvis_backend(&path)?)),
        Source::Legacy(path) => {
            let _ = path;
            Ok(None)
        }
    }
}

fn read_words(backend: &mut dyn SettingsBackend) -> Result<Vec<String>, String> {
    match read(backend, ECHO_WORDS)? {
        None => Ok(Vec::new()),
        Some(SettingValue::StringList(words)) => Ok(words),
        Some(other) => Err(format!("{ECHO_WORDS} must be a list, got {other}")),
    }
}

fn read(backend: &mut dyn SettingsBackend, key: &str) -> Result<Option<SettingValue>, String> {
    backend
        .read(key)
        .map_err(|error| format!("could not read Echo Settings: {error}"))
}

fn flag(backend: &mut dyn SettingsBackend, key: &str, default: bool) -> Result<bool, String> {
    match read(backend, key)? {
        None => Ok(default),
        Some(SettingValue::Bool(value)) => Ok(value),
        Some(other) => Err(format!("{key} must be a boolean, got {other}")),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_source_is_the_jarvis_settings_file() {
        let expected = Paths::default_paths().unwrap().config_file;
        match source(None).unwrap() {
            Source::Jarvis(found) => assert_eq!(found, expected),
            Source::Legacy(path) => panic!("expected Jarvis settings, got {}", path.display()),
        }
    }
}
