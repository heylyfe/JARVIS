//! Jarvis's own settings file and the one-time read of the old LyfeOS settings.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use settings::{PerUserConfigBackend, SettingValue, SettingsBackend};

pub const SETTINGS_VERSION: u32 = 1;

/// Keys that Jarvis and Echo read from the old LyfeOS settings file. They are
/// kept as plain JSON in the Jarvis file so no value is lost.
const LEGACY_KEYS: &[&str] = &[
    "echo.engine",
    "echo.model",
    "echo.engine_url",
    "echo.big_engine",
    "echo.big_model",
    "echo.big_url",
    "echo.words",
    "jarvis.host.dflash2",
    "jarvis.host.engine_updates",
    "jarvis.host.push_to_talk_hotkey",
    "appearance.theme",
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeadlessConfig {
    pub port: u16,
    pub context_tokens: u32,
    pub threads: Option<usize>,
    /// A name from `llama-server --list-devices`, such as `Vulkan0`. `None` runs on the CPU.
    pub gpu_device: Option<String>,
    /// Explicit model override for the headless engine. `None` uses the main brain's file.
    pub model_path: Option<PathBuf>,
}

impl Default for HeadlessConfig {
    fn default() -> Self {
        Self {
            port: 9931,
            context_tokens: 8192,
            threads: None,
            gpu_device: None,
            model_path: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct JarvisSettings {
    pub version: u32,
    pub main_brain: String,
    pub bigger_brain: String,
    pub models_dir: PathBuf,
    pub engine: HeadlessConfig,
    #[serde(default)]
    pub imported_models: Vec<crate::scanner::ImportedModel>,
    /// Explicit `llama-server` path. `None` finds the engine in the models folder or PATH.
    #[serde(default)]
    pub llama_server_path: Option<PathBuf>,
    /// Values read once from the LyfeOS settings file (read-only, never written back).
    #[serde(default)]
    pub legacy_lyfeos: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct LoadStatus {
    pub created: bool,
    pub migrated_keys: usize,
    pub legacy_file: Option<String>,
    pub legacy_note: Option<String>,
    pub legacy_error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Paths {
    pub config_file: PathBuf,
    pub models_dir: PathBuf,
    pub api_key_file: PathBuf,
    pub engine_log: PathBuf,
    pub legacy_lyfeos: Option<PathBuf>,
}

impl Paths {
    /// Default paths for the current user.
    pub fn default_paths() -> Result<Self, String> {
        #[cfg(windows)]
        let (config_base, data_base) = (
            std::env::var_os("APPDATA").map(PathBuf::from),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        );
        #[cfg(not(windows))]
        let (config_base, data_base) = (
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))),
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))),
        );
        let config_base = config_base
            .ok_or_else(|| "cannot determine the per-user configuration directory".to_string())?;
        let data_base = data_base
            .ok_or_else(|| "cannot determine the per-user data directory".to_string())?;
        let config_dir = config_base.join("Jarvis");
        let data_dir = data_base.join("Jarvis");
        Ok(Self {
            config_file: config_dir.join("settings.json"),
            models_dir: data_dir.join("models"),
            api_key_file: config_dir.join("llama-api-key.txt"),
            engine_log: config_dir.join("engine.log"),
            legacy_lyfeos: PerUserConfigBackend::default_path().ok(),
        })
    }

    /// Explicit paths, for tests and command-line overrides.
    pub fn custom(config_file: PathBuf, models_dir: PathBuf, legacy_lyfeos: Option<PathBuf>) -> Self {
        let dir = config_file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            config_file,
            models_dir,
            api_key_file: dir.join("llama-api-key.txt"),
            engine_log: dir.join("engine.log"),
            legacy_lyfeos,
        }
    }
}

impl JarvisSettings {
    pub fn defaults(models_dir: PathBuf) -> Self {
        Self {
            version: SETTINGS_VERSION,
            main_brain: crate::catalog::DEFAULT_MAIN_BRAIN.to_string(),
            bigger_brain: crate::catalog::DEFAULT_BIGGER_BRAIN.to_string(),
            models_dir,
            engine: HeadlessConfig::default(),
            imported_models: Vec::new(),
            llama_server_path: None,
            legacy_lyfeos: BTreeMap::new(),
        }
    }

    /// Loads the Jarvis settings file. On first run it creates the file and
    /// reads the old LyfeOS settings file once, read-only.
    pub fn load(paths: &Paths) -> Result<(Self, LoadStatus), String> {
        let mut status = LoadStatus {
            legacy_file: paths
                .legacy_lyfeos
                .as_ref()
                .map(|p| p.display().to_string()),
            ..LoadStatus::default()
        };
        let settings = if paths.config_file.exists() {
            let text = fs::read_to_string(&paths.config_file)
                .map_err(|e| format!("cannot read {}: {e}", paths.config_file.display()))?;
            let mut parsed: Self = serde_json::from_str(&text)
                .map_err(|e| format!("cannot parse {}: {e}", paths.config_file.display()))?;
            if parsed.version > SETTINGS_VERSION {
                return Err(format!(
                    "{} uses settings version {} but this Jarvis only reads up to {}",
                    paths.config_file.display(),
                    parsed.version,
                    SETTINGS_VERSION
                ));
            }
            // The file is the owner of the folder choice; paths.models_dir is only a default.
            if parsed.models_dir.as_os_str().is_empty() {
                parsed.models_dir = paths.models_dir.clone();
            }
            parsed
        } else {
            status.created = true;
            let mut fresh = Self::defaults(paths.models_dir.clone());
            if let Some(legacy) = &paths.legacy_lyfeos {
                match read_legacy_lyfeos(legacy) {
                    Ok((values, note)) => {
                        status.migrated_keys = values.len();
                        status.legacy_note = note;
                        import_legacy_values(&mut fresh, values);
                    }
                    Err(error) => status.legacy_error = Some(error),
                }
            }
            fresh.save(paths)?;
            fresh
        };
        if status.legacy_file.is_some() && !paths.config_file.exists() {
            settings.save(paths)?;
        }
        Ok((settings, status))
    }

    /// Saves atomically (temp file + rename).
    pub fn save(&self, paths: &Paths) -> Result<(), String> {
        if let Some(parent) = paths.config_file.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        atomic_write(&paths.config_file, text.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", paths.config_file.display()))
    }

    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(first) => {
            // Windows cannot rename over an existing file.
            if path.exists() {
                fs::remove_file(path)?;
                fs::rename(&tmp, path)
            } else {
                let _ = fs::remove_file(&tmp);
                Err(first)
            }
        }
    }
}

/// Reads supported keys from the LyfeOS v2 settings file, read-only, using the
/// LyfeOS `settings` crate validation. A v1 file is skipped so LyfeOS is never
/// migrated or written by Jarvis.
fn read_legacy_lyfeos(path: &Path) -> Result<(BTreeMap<String, Value>, Option<String>), String> {
    if !path.exists() {
        return Ok((BTreeMap::new(), Some("No LyfeOS settings file found; nothing to import.".to_string())));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read LyfeOS settings: {e}"))?;
    if text.len() > 1024 * 1024 {
        return Err("LyfeOS settings file is larger than 1 MiB; skipped.".to_string());
    }
    let raw: Value = serde_json::from_str(&text)
        .map_err(|e| format!("LyfeOS settings is not valid JSON ({e}); skipped."))?;
    let version = raw.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version != 2 {
        return Ok((
            BTreeMap::new(),
            Some(format!(
                "LyfeOS settings uses version {version}, not 2; left untouched and not imported."
            )),
        ));
    }
    let mut keys: Vec<String> = raw
        .get("values")
        .and_then(Value::as_object)
        .map(|values| {
            values
                .keys()
                .filter(|key| {
                    LEGACY_KEYS.contains(&key.as_str())
                        || key.starts_with("echo.")
                        || key.starts_with("jarvis.")
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    keys.sort();
    let mut backend = PerUserConfigBackend::new(path);
    let mut out = BTreeMap::new();
    for key in keys {
        if let Ok(Some(value)) = backend.read(&key) {
            out.insert(key, plain_value(&value));
        }
    }
    Ok((out, None))
}

fn plain_value(value: &SettingValue) -> Value {
    match value {
        SettingValue::Bool(v) => Value::Bool(*v),
        SettingValue::Integer(v) => Value::from(*v),
        SettingValue::String(v) => Value::String(v.clone()),
        SettingValue::StringList(v) => Value::Array(v.iter().cloned().map(Value::String).collect()),
    }
}

fn import_legacy_values(settings: &mut JarvisSettings, values: BTreeMap<String, Value>) {
    // Use the old model names to keep the owner's brain choices when they match
    // a catalogue entry.
    for (key, slot) in [("echo.model", 0), ("echo.big_model", 1)] {
        if let Some(name) = values.get(key).and_then(Value::as_str) {
            if let Some(choice) = crate::catalog::model_for_text(name) {
                if slot == 0 {
                    settings.main_brain = choice.id.to_string();
                } else {
                    settings.bigger_brain = choice.id.to_string();
                }
            }
        }
    }
    settings.legacy_lyfeos = values;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_v2(values: Value) -> String {
        serde_json::json!({"version": 2, "values": values}).to_string()
    }

    #[test]
    fn first_run_creates_jarvis_file_and_imports_lyfeos_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("LyfeOS/Settings/config.json");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let original = legacy_v2(serde_json::json!({
            "echo.model": {"type": "string", "value": "Qwen3 1.7B GGUF"},
            "echo.big_model": {"type": "string", "value": "huihui-gemma-4-12b-it"},
            "jarvis.host.engine_updates": {"type": "boolean", "value": false}
        }));
        fs::write(&legacy, &original).unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("Jarvis/models"),
            Some(legacy.clone()),
        );
        let (settings, status) = JarvisSettings::load(&paths).unwrap();
        assert!(status.created);
        assert!(status.legacy_error.is_none());
        assert_eq!(status.migrated_keys, 3);
        assert_eq!(settings.main_brain, "qwen3-1.7b");
        assert_eq!(settings.bigger_brain, "gemma4-12b");
        assert_eq!(
            settings.legacy_lyfeos.get("jarvis.host.engine_updates"),
            Some(&Value::Bool(false))
        );
        assert!(paths.config_file.exists());
        // LyfeOS file is untouched.
        assert_eq!(fs::read_to_string(&legacy).unwrap(), original);
        // Second load reads the Jarvis file and does not migrate again.
        let (again, status2) = JarvisSettings::load(&paths).unwrap();
        assert!(!status2.created);
        assert_eq!(again, settings);
    }

    #[test]
    fn legacy_v1_is_not_migrated_or_written() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("LyfeOS/config.json");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let original = serde_json::json!({"version": 1, "values": {"echo.model": "LFM 3"}}).to_string();
        fs::write(&legacy, &original).unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("models"),
            Some(legacy.clone()),
        );
        let (settings, status) = JarvisSettings::load(&paths).unwrap();
        assert_eq!(settings.main_brain, "lfm3-1.7b");
        assert_eq!(status.migrated_keys, 0);
        assert!(status.legacy_note.unwrap().contains("version 1"));
        assert_eq!(fs::read_to_string(&legacy).unwrap(), original);
    }

    #[test]
    fn invalid_jarvis_file_is_reported_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        fs::write(&file, "{ not json").unwrap();
        let paths = Paths::custom(file.clone(), dir.path().join("models"), None);
        let error = JarvisSettings::load(&paths).unwrap_err();
        assert!(error.contains("cannot parse"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[test]
    fn save_round_trip_keeps_values() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("models"),
            None,
        );
        let (mut settings, _) = JarvisSettings::load(&paths).unwrap();
        settings.main_brain = "qwen3-1.7b".to_string();
        settings.engine.port = 9940;
        settings.engine.gpu_device = Some("Vulkan0".to_string());
        settings.save(&paths).unwrap();
        let (loaded, status) = JarvisSettings::load(&paths).unwrap();
        assert!(!status.created);
        assert_eq!(loaded, settings);
    }
}
