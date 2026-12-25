use crate::providers::{
    clipboard_values, normalize_clipboard_hotkey, normalize_excluded_apps,
    normalize_push_to_talk_hotkey, normalize_screenshot_hotkey, normalize_screenshot_save_folder,
    schema_for_key, ThemePreference, CLIPBOARD_EXCLUDED_APPS, CLIPBOARD_HOTKEY,
    JARVIS_HOST_PUSH_TO_TALK_HOTKEY, REDUCED_MOTION_SETTING, SCREENSHOT_HOTKEY,
    SCREENSHOT_NOTEPAD_VAULT, SCREENSHOT_SAVE_FOLDER, THEME_SETTING,
};
use crate::save::{atomic_write, Lock};
use crate::{
    BackendError, BackendKind, SettingSchema, SettingValue, SettingsBackend, SettingsProvider,
};
use clipboard_config::ClipboardConfig;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub const CONFIG_FILE_VERSION: u32 = 2;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

pub struct PerUserConfigBackend {
    path: PathBuf,
    values: BTreeMap<String, SettingValue>,
    /// Keys other apps keep in this shared file. Kept as they are on save,
    /// never served by `read`.
    foreign: BTreeMap<String, serde_json::Value>,
    additional_schemas: BTreeMap<String, SettingSchema>,
    loaded: bool,
}

impl PerUserConfigBackend {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            values: BTreeMap::new(),
            foreign: BTreeMap::new(),
            additional_schemas: BTreeMap::new(),
            loaded: false,
        }
    }

    pub fn register_provider(
        &mut self,
        provider: &dyn SettingsProvider,
    ) -> Result<(), BackendError> {
        let mut pending = BTreeMap::new();
        for schema in provider.settings() {
            let key = schema.key();
            if schema_for_key(key).is_some()
                || self.additional_schemas.contains_key(key)
                || pending.contains_key(key)
            {
                return Err(BackendError::new(format!(
                    "duplicate per-user setting schema: {key}"
                )));
            }
            pending.insert(key.to_owned(), schema);
        }
        self.additional_schemas.extend(pending);
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn default_path() -> Result<PathBuf, BackendError> {
        #[cfg(windows)]
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        #[cfg(not(windows))]
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        let base = base.ok_or_else(|| {
            BackendError::new("cannot determine the per-user configuration directory")
        })?;
        Ok(base.join("LyfeOS").join("Settings").join("config.json"))
    }

    fn ensure_loaded(&mut self) -> Result<(), BackendError> {
        if self.loaded {
            return Ok(());
        }
        let metadata = match fs::metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.values.clear();
                self.foreign.clear();
                self.loaded = true;
                return Ok(());
            }
            Err(error) => return Err(self.io_error("read", error)),
        };
        if !metadata.is_file() || metadata.len() > MAX_CONFIG_BYTES {
            return Err(self.decode_error("config is not a file or exceeds 1 MiB".to_owned()));
        }
        let bytes = fs::read(&self.path).map_err(|error| self.io_error("read", error))?;
        if bytes.len() as u64 > MAX_CONFIG_BYTES {
            return Err(self.decode_error("config exceeds 1 MiB".to_owned()));
        }
        let probe: VersionProbe =
            serde_json::from_slice(&bytes).map_err(|error| self.decode_error(error.to_string()))?;
        let version = probe
            .version
            .ok_or_else(|| self.decode_error("missing config version".to_owned()))?;
        match version {
            CONFIG_FILE_VERSION => {
                let file: ConfigFileV2 = serde_json::from_slice(&bytes)
                    .map_err(|error| self.decode_error(error.to_string()))?;
                if file.version != CONFIG_FILE_VERSION {
                    return Err(self.decode_error("inconsistent config version".to_owned()));
                }
                let mut values = BTreeMap::new();
                let mut foreign = BTreeMap::new();
                for (key, value) in file.values {
                    if self.additional_schemas.contains_key(&key) || schema_for_key(&key).is_some()
                    {
                        let value = serde_json::from_value(value)
                            .map_err(|error| self.decode_error(format!("{key}: {error}")))?;
                        values.insert(key, value);
                    } else {
                        foreign.insert(key, value);
                    }
                }
                self.values = validate_values(values, &self.additional_schemas)?;
                self.foreign = foreign;
            }
            1 => {
                let file: ConfigFileV1 = serde_json::from_slice(&bytes)
                    .map_err(|error| self.decode_error(error.to_string()))?;
                self.values = migrate_v1(file, &self.additional_schemas)?;
                self.foreign.clear();
                self.save_values()?;
            }
            version => {
                return Err(self.decode_error(format!(
                    "unsupported config version {version}; latest is {CONFIG_FILE_VERSION}"
                )))
            }
        }
        self.loaded = true;
        Ok(())
    }

    fn save_values(&self) -> Result<(), BackendError> {
        let mut values = self.foreign.clone();
        for (key, value) in &self.values {
            let value = serde_json::to_value(value)
                .map_err(|error| self.decode_error(error.to_string()))?;
            values.insert(key.clone(), value);
        }
        let file = ConfigFileV2 {
            version: CONFIG_FILE_VERSION,
            values,
        };
        let mut bytes = serde_json::to_vec_pretty(&file)
            .map_err(|error| self.decode_error(error.to_string()))?;
        bytes.push(b'\n');
        atomic_write(&self.path, &bytes).map_err(|error| self.io_error("write", error))
    }

    fn io_error(&self, operation: &str, error: io::Error) -> BackendError {
        BackendError::new(format!(
            "could not {operation} per-user config {}: {error}",
            self.path.display()
        ))
    }

    fn decode_error(&self, message: String) -> BackendError {
        BackendError::new(format!(
            "invalid per-user config {}: {message}",
            self.path.display()
        ))
    }
}

impl SettingsBackend for PerUserConfigBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::AppPreferences
    }

    fn refresh(&mut self) {
        self.loaded = false;
    }

    fn read(&mut self, key: &str) -> Result<Option<SettingValue>, BackendError> {
        self.ensure_loaded()?;
        Ok(self.values.get(key).cloned())
    }

    fn write(
        &mut self,
        key: &str,
        value: &SettingValue,
        privileged: bool,
    ) -> Result<(), BackendError> {
        if privileged {
            return Err(BackendError::new(
                "the per-user config backend never accepts privileged changes",
            ));
        }
        // Another app may have saved since this one loaded the shared file, and
        // none may save between the reading and the writing here.
        let _lock = Lock::of(&self.path).map_err(|error| self.io_error("write", error))?;
        self.loaded = false;
        self.ensure_loaded()?;
        let value = normalize_value(key, value, &self.additional_schemas)?;
        let previous = self.values.clone();
        self.values.insert(key.to_owned(), value);
        if let Err(error) = self.save_values() {
            self.values = previous;
            return Err(error);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct VersionProbe {
    version: Option<u32>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFileV2 {
    version: u32,
    values: BTreeMap<String, serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFileV1 {
    version: u32,
    theme: String,
    reduced_motion: bool,
    clipboard: ClipboardConfigV1,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipboardConfigV1 {
    max_entries: usize,
    max_age_seconds: Option<u64>,
    hotkey: String,
    excluded_apps: BTreeSet<String>,
}

fn migrate_v1(
    file: ConfigFileV1,
    additional_schemas: &BTreeMap<String, SettingSchema>,
) -> Result<BTreeMap<String, SettingValue>, BackendError> {
    if file.version != 1 {
        return Err(BackendError::new("invalid version-1 config header"));
    }
    let theme = match file.theme.as_str() {
        "high_contrast" => "high-contrast",
        theme => theme,
    };
    let theme =
        ThemePreference::from_str(theme).map_err(|error| BackendError::new(error.message))?;
    let mut clipboard = ClipboardConfig::default();
    clipboard.history.max_entries = file.clipboard.max_entries;
    clipboard.history.max_age_seconds = file.clipboard.max_age_seconds;
    clipboard.hotkey = file.clipboard.hotkey;
    clipboard.history.excluded_apps = file.clipboard.excluded_apps;
    let mut values =
        clipboard_values(&clipboard).map_err(|error| BackendError::new(error.message))?;
    values.insert(
        THEME_SETTING.to_owned(),
        SettingValue::String(theme.as_str().to_owned()),
    );
    values.insert(
        REDUCED_MOTION_SETTING.to_owned(),
        SettingValue::Bool(file.reduced_motion),
    );
    validate_values(values, additional_schemas)
}

fn validate_values(
    values: BTreeMap<String, SettingValue>,
    additional_schemas: &BTreeMap<String, SettingSchema>,
) -> Result<BTreeMap<String, SettingValue>, BackendError> {
    values
        .iter()
        .map(|(key, value)| {
            Ok((
                key.clone(),
                normalize_value(key, value, additional_schemas)?,
            ))
        })
        .collect()
}

fn normalize_value(
    key: &str,
    value: &SettingValue,
    additional_schemas: &BTreeMap<String, SettingSchema>,
) -> Result<SettingValue, BackendError> {
    let schema = additional_schemas
        .get(key)
        .cloned()
        .or_else(|| schema_for_key(key))
        .ok_or_else(|| BackendError::new(format!("unsupported per-user setting: {key}")))?;
    schema
        .validate(value)
        .map_err(|error| BackendError::new(error.to_string()))?;
    match key {
        THEME_SETTING => {
            let theme = value
                .as_str()
                .ok_or_else(|| BackendError::new("theme must be a string"))?;
            let theme = ThemePreference::from_str(theme)
                .map_err(|error| BackendError::new(error.message))?;
            Ok(SettingValue::String(theme.as_str().to_owned()))
        }
        CLIPBOARD_HOTKEY => {
            let hotkey = value
                .as_str()
                .ok_or_else(|| BackendError::new("Clipboard hotkey must be a string"))?;
            normalize_clipboard_hotkey(hotkey)
                .map(SettingValue::String)
                .map_err(|error| BackendError::new(error.message))
        }
        JARVIS_HOST_PUSH_TO_TALK_HOTKEY => {
            let hotkey = value
                .as_str()
                .ok_or_else(|| BackendError::new("Push-to-talk hotkey must be a string"))?;
            normalize_push_to_talk_hotkey(hotkey)
                .map(SettingValue::String)
                .map_err(|error| BackendError::new(error.message))
        }
        CLIPBOARD_EXCLUDED_APPS => {
            let apps = value
                .as_string_list()
                .ok_or_else(|| BackendError::new("excluded apps must be a string list"))?;
            let normalized = normalize_excluded_apps(apps);
            if normalized.iter().any(|app| app.is_empty()) {
                return Err(BackendError::new(
                    "excluded app names must not be empty after normalization",
                ));
            }
            Ok(SettingValue::StringList(normalized))
        }
        SCREENSHOT_HOTKEY => {
            let hotkey = value
                .as_str()
                .ok_or_else(|| BackendError::new("Screenshot hotkey must be a string"))?;
            normalize_screenshot_hotkey(hotkey)
                .map(SettingValue::String)
                .map_err(|error| BackendError::new(error.message))
        }
        SCREENSHOT_SAVE_FOLDER | SCREENSHOT_NOTEPAD_VAULT => {
            let folder = value
                .as_str()
                .ok_or_else(|| BackendError::new("Screenshot folder must be a string"))?;
            normalize_screenshot_save_folder(folder)
                .map(SettingValue::String)
                .map_err(|error| BackendError::new(error.message))
        }
        _ if ::hotkeys::Shortcut::of(key).is_some() => {
            let keys = ::hotkeys::Keys::parse(value.as_str().unwrap_or_default());
            keys.map(|keys| SettingValue::String(keys.to_string()))
                .map_err(BackendError::new)
        }
        _ => Ok(value.clone()),
    }
}
