//! A `settings::SettingsBackend` over the Jarvis settings file. JARVIS host
//! and its shared libraries read the same values the settings screen writes,
//! without opening the LyfeOS settings file.

use std::path::Path;

use serde_json::Value;
use settings::{BackendError, BackendKind, SettingValue, SettingsBackend};

use crate::settings::{JarvisSettings, LoadStatus, Paths};

#[derive(Clone, Debug)]
pub struct JarvisBackend {
    settings: JarvisSettings,
    paths: Paths,
}

impl JarvisBackend {
    /// Loads the Jarvis settings file. With no path it uses the per-user
    /// Jarvis file (and the one-time read-only LyfeOS import on first run).
    /// With an explicit path it reads or creates that file only.
    pub fn load(path: Option<&Path>) -> Result<(Self, LoadStatus), String> {
        let paths = match path {
            Some(path) => Paths::for_config(path.to_path_buf(), None),
            None => Paths::default_paths()?,
        };
        let (settings, status) = JarvisSettings::load(&paths)?;
        Ok((
            Self {
                settings,
                paths,
            },
            status,
        ))
    }

    pub fn from_settings(settings: JarvisSettings, paths: Paths) -> Self {
        Self { settings, paths }
    }

    pub fn settings(&self) -> &JarvisSettings {
        &self.settings
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn save(&self) -> Result<(), String> {
        self.settings.save(&self.paths)
    }

    fn legacy_string(&self, key: &str) -> Option<String> {
        match self.settings.legacy_lyfeos.get(key) {
            Some(Value::String(value)) => Some(value.clone()),
            _ => None,
        }
    }

    fn has_bigger_brain(&self) -> bool {
        !self.settings.bigger_brain.trim().is_empty()
            && crate::catalog::model(&self.settings.bigger_brain).is_some()
    }

    /// Values derived from what the settings screen writes. These win over an
    /// old imported value, so changing the brain or engine port in Settings
    /// reaches JARVIS without a second edit.
    fn derived(&self, key: &str) -> Option<SettingValue> {
        let engine_url = || format!("http://127.0.0.1:{}", self.settings.engine.port);
        match key {
            "echo.enabled" => Some(SettingValue::Bool(self.settings.echo.enabled)),
            // There Echo's own hands do it, and the one switch is for all of
            // it. Risky steps still ask, and the mouse stops it.
            "echo.drive_enabled" | "echo.voice_drive" if cfg!(target_os = "linux") => {
                Some(SettingValue::Bool(true))
            }
            // An empty or unknown brain always reads as an empty model, never
            // as an old LyfeOS value left in legacy_lyfeos.
            "echo.model" => Some(SettingValue::String(
                crate::catalog::model(&self.settings.main_brain)
                    .map(|model| model.name.to_string())
                    .unwrap_or_default(),
            )),
            "echo.big_model" => Some(SettingValue::String(
                crate::catalog::model(&self.settings.bigger_brain)
                    .map(|model| model.name.to_string())
                    .unwrap_or_default(),
            )),
            "echo.engine" => Some(SettingValue::String(
                self.legacy_string("echo.engine")
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| "llama.cpp".to_string()),
            )),
            "echo.engine_url" => Some(SettingValue::String(
                self.legacy_string("echo.engine_url")
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(engine_url),
            )),
            "echo.big_engine" => self
                .legacy_string("echo.big_engine")
                .map(SettingValue::String)
                .or_else(|| {
                    self.has_bigger_brain()
                        .then(|| SettingValue::String("llama.cpp".to_string()))
                }),
            "echo.big_url" => self
                .legacy_string("echo.big_url")
                .filter(|value| !value.trim().is_empty())
                .map(SettingValue::String)
                .or_else(|| {
                    self.has_bigger_brain()
                        .then(|| {
                            let port = self.settings.bigger_port();
                            SettingValue::String(format!("http://127.0.0.1:{port}"))
                        })
                }),
            // The pet settings written by the Jarvis settings page. The pill
            // reads these two keys through this backend.
            "jarvis.pill.companion" => Some(SettingValue::String(self.settings.pet.companion())),
            "jarvis.pill.pet_size" => Some(SettingValue::Integer(self.settings.pet.size as i64)),
            "jarvis.pill.pet_reactions" => Some(SettingValue::Bool(self.settings.pet.reactions)),
            _ => None,
        }
    }

    fn legacy_value(&self, key: &str) -> Option<SettingValue> {
        setting_value(self.settings.legacy_lyfeos.get(key)?)
    }

    /// String values for the hotkey clash check (clipboard, screenshot, ...).
    pub fn hotkey_strings(&self) -> Vec<(String, String)> {
        self.settings
            .legacy_lyfeos
            .iter()
            .filter_map(|(key, value)| match value {
                Value::String(text) => Some((key.clone(), text.clone())),
                _ => None,
            })
            .collect()
    }
}

impl SettingsBackend for JarvisBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::AppPreferences
    }

    fn read(&mut self, key: &str) -> Result<Option<SettingValue>, BackendError> {
        Ok(self.derived(key).or_else(|| self.legacy_value(key)))
    }

    fn write(
        &mut self,
        key: &str,
        value: &SettingValue,
        privileged: bool,
    ) -> Result<(), BackendError> {
        if privileged {
            return Err(BackendError::new(
                "the Jarvis settings backend never accepts privileged changes",
            ));
        }
        let json = match value {
            SettingValue::Bool(value) => Value::Bool(*value),
            SettingValue::Integer(value) => Value::from(*value),
            SettingValue::String(value) => Value::String(value.clone()),
            SettingValue::StringList(values) => {
                Value::Array(values.iter().cloned().map(Value::String).collect())
            }
        };
        let updated = JarvisSettings::update(&self.paths, |settings| {
            settings.legacy_lyfeos.insert(key.to_string(), json);
            Ok(())
        })
        .map_err(BackendError::new)?;
        self.settings = updated;
        Ok(())
    }
}

fn setting_value(value: &Value) -> Option<SettingValue> {
    match value {
        Value::Bool(value) => Some(SettingValue::Bool(*value)),
        Value::Number(value) => value.as_i64().map(SettingValue::Integer),
        Value::String(value) => Some(SettingValue::String(value.clone())),
        Value::Array(values) => {
            let list: Option<Vec<String>> = values
                .iter()
                .map(|value| value.as_str().map(str::to_string))
                .collect();
            list.map(SettingValue::StringList)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{MagnitudeConfig, MonitorConfig, StrataConfig};
    use settings::{ECHO_BIG_ENGINE_OFF, ECHO_BIG_MODEL, ECHO_ENGINE, ECHO_ENGINE_URL, ECHO_MODEL};

    fn temp_backend(legacy: Value) -> (JarvisBackend, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("Jarvis/models"),
            None,
        );
        let mut settings = JarvisSettings::defaults(paths.models_dir.clone());
        settings.main_brain = "qwen3-1.7b".to_string();
        settings.bigger_brain = "gemma4-12b".to_string();
        settings.engine.port = 9944;
        settings.strata = StrataConfig::default();
        settings.magnitude = MagnitudeConfig::default();
        settings.monitor = MonitorConfig::default();
        if let Value::Object(values) = legacy {
            settings.legacy_lyfeos = values.into_iter().collect();
        }
        let backend = JarvisBackend::from_settings(settings, paths);
        backend.save().unwrap();
        (backend, dir)
    }

    #[test]
    fn brain_choices_and_engine_port_win_over_old_lyfeos_values() {
        let (mut backend, _dir) =
            temp_backend(serde_json::json!({"echo.model": "old model", "echo.engine_url": ""}));
        assert_eq!(
            backend.read(ECHO_MODEL).unwrap(),
            Some(SettingValue::String("Qwen3 1.7B".into()))
        );
        assert_eq!(
            backend.read(ECHO_BIG_MODEL).unwrap(),
            Some(SettingValue::String("Gemma 4 12B".into()))
        );
        assert_eq!(
            backend.read(ECHO_ENGINE).unwrap(),
            Some(SettingValue::String("llama.cpp".into()))
        );
        assert_eq!(
            backend.read(ECHO_ENGINE_URL).unwrap(),
            Some(SettingValue::String("http://127.0.0.1:9944".into()))
        );
    }

    #[test]
    fn imported_engine_choice_is_kept_and_bigger_brain_follows_settings() {
        let (mut backend, _dir) = temp_backend(serde_json::json!({
            "echo.big_engine": ECHO_BIG_ENGINE_OFF,
            "echo.big_url": "http://127.0.0.1:12000",
            "jarvis.host.dflash2": true,
            "clipboard.hotkey": "Ctrl+Alt+V"
        }));
        assert_eq!(
            backend.read("echo.big_engine").unwrap(),
            Some(SettingValue::String("off".into()))
        );
        assert_eq!(
            backend.read("echo.big_url").unwrap(),
            Some(SettingValue::String("http://127.0.0.1:12000".into()))
        );
        assert_eq!(
            backend.read("jarvis.host.dflash2").unwrap(),
            Some(SettingValue::Bool(true))
        );
        assert_eq!(backend.read("not.a.key").unwrap(), None);
        assert!(backend
            .hotkey_strings()
            .contains(&("clipboard.hotkey".to_string(), "Ctrl+Alt+V".to_string())));
    }

    #[test]
    fn echo_is_off_by_default_and_an_empty_brain_never_falls_back_to_lyfeos() {
        let (mut backend, _dir) = temp_backend(serde_json::json!({
            "echo.model": "old model",
            "echo.engine_url": "http://127.0.0.1:9999"
        }));
        assert_eq!(backend.read("echo.enabled").unwrap(), Some(SettingValue::Bool(false)));
        let mut settings = backend.settings().clone();
        settings.main_brain = String::new();
        settings.bigger_brain = "not-a-model".to_string();
        let (mut backend, _dir) = temp_backend_from(settings);
        assert_eq!(
            backend.read(ECHO_MODEL).unwrap(),
            Some(SettingValue::String(String::new()))
        );
        assert_eq!(
            backend.read(ECHO_BIG_MODEL).unwrap(),
            Some(SettingValue::String(String::new()))
        );
    }

    fn temp_backend_from(settings: JarvisSettings) -> (JarvisBackend, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("Jarvis/models"),
            None,
        );
        let backend = JarvisBackend::from_settings(settings, paths);
        backend.save().unwrap();
        (backend, dir)
    }

    #[test]
    fn write_saves_to_the_jarvis_file_and_reloads() {
        let (mut backend, _dir) = temp_backend(serde_json::json!({}));
        backend
            .write(
                "performance.mode",
                &SettingValue::String("gaming".into()),
                false,
            )
            .unwrap();
        assert!(backend
            .write("performance.mode", &SettingValue::String("gaming".into()), true)
            .is_err());
        let paths = backend.paths().clone();
        let (loaded, status) = JarvisSettings::load(&paths).unwrap();
        assert!(!status.created);
        assert_eq!(
            loaded.legacy_lyfeos.get("performance.mode"),
            Some(&Value::String("gaming".into()))
        );
    }

    #[test]
    fn pet_settings_are_exposed_to_the_pill_reader() {
        let (mut backend, _dir) = temp_backend(serde_json::json!({}));
        assert_eq!(
            backend.read("jarvis.pill.companion").unwrap(),
            Some(SettingValue::String("sunset".into()))
        );
        assert_eq!(
            backend.read("jarvis.pill.pet_size").unwrap(),
            Some(SettingValue::Integer(2))
        );
        assert_eq!(
            backend.read("jarvis.pill.pet_reactions").unwrap(),
            Some(SettingValue::Bool(true))
        );
        let mut settings = backend.settings().clone();
        settings.pet = crate::settings::PetConfig {
            enabled: true,
            pet: "owl".to_string(),
            size: 3,
            reactions: true,
        };
        let (mut backend, _dir) = temp_backend_from(settings);
        assert_eq!(
            backend.read("jarvis.pill.companion").unwrap(),
            Some(SettingValue::String("owl".into()))
        );
        assert_eq!(
            backend.read("jarvis.pill.pet_size").unwrap(),
            Some(SettingValue::Integer(3))
        );
        let mut settings = backend.settings().clone();
        settings.pet.enabled = false;
        settings.pet.reactions = false;
        let (mut backend, _dir) = temp_backend_from(settings);
        assert_eq!(
            backend.read("jarvis.pill.companion").unwrap(),
            Some(SettingValue::String("none".into()))
        );
        assert_eq!(
            backend.read("jarvis.pill.pet_reactions").unwrap(),
            Some(SettingValue::Bool(false))
        );
    }

    #[test]
    fn write_merges_settings_changed_by_the_settings_screen() {
        let (mut backend, _dir) = temp_backend(serde_json::json!({}));
        let paths = backend.paths().clone();
        let changed = JarvisSettings::update(&paths, |settings| {
            settings.pet = crate::settings::PetConfig {
                enabled: true,
                pet: "panda".to_string(),
                size: 3,
                reactions: false,
            };
            settings.engine.port = 9966;
            Ok(())
        })
        .unwrap();
        assert_eq!(changed.pet.pet, "panda");
        // This backend still holds the old snapshot from before the other save.
        assert_eq!(backend.settings().pet.pet, "sunset");
        backend
            .write(
                "performance.mode",
                &SettingValue::String("saver".into()),
                false,
            )
            .unwrap();
        assert_eq!(backend.settings().pet.pet, "panda");
        let (loaded, _) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(
            loaded.legacy_lyfeos.get("performance.mode"),
            Some(&Value::String("saver".into()))
        );
        assert_eq!(loaded.pet.pet, "panda");
        assert_eq!(loaded.pet.size, 3);
        assert_eq!(loaded.engine.port, 9966);
    }

    #[test]
    fn explicit_path_creates_the_jarvis_file_without_importing_lyfeos() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Jarvis/settings.json");
        let (backend, status) = JarvisBackend::load(Some(&path)).unwrap();
        assert!(status.created);
        assert_eq!(status.migrated_keys, 0);
        assert_eq!(backend.settings().main_brain, crate::catalog::DEFAULT_MAIN_BRAIN);
        assert!(path.is_file());
        let (again, status) = JarvisBackend::load(Some(&path)).unwrap();
        assert!(!status.created);
        assert_eq!(again.settings(), backend.settings());
    }
}
