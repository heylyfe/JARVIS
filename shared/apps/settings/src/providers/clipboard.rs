use super::ProviderError;
use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};
use clipboard_config::{
    normalize_app_name, normalize_hotkey, ClipboardConfig, ConfigError, HistoryConfig,
};
use std::collections::{BTreeMap, BTreeSet};

pub const CLIPBOARD_MAX_ENTRIES: &str = "clipboard.retention.max_entries";
pub const CLIPBOARD_MAX_ENTRY_BYTES: &str = "clipboard.retention.max_entry_bytes";
pub const CLIPBOARD_MAX_TOTAL_BYTES: &str = "clipboard.retention.max_total_bytes";
pub const CLIPBOARD_MAX_AGE_SECONDS: &str = "clipboard.retention.max_age_seconds";
pub const CLIPBOARD_SENSITIVE_FILTER: &str = "clipboard.sensitive_filter";
pub const CLIPBOARD_HOTKEY: &str = "clipboard.hotkey";
pub const CLIPBOARD_EXCLUDED_APPS: &str = "clipboard.excluded_apps";

pub struct ClipboardSettingsProvider;

impl SettingsProvider for ClipboardSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        let defaults = clipboard_values(&ClipboardConfig::default())
            .expect("default Clipboard configuration fits setting values");
        vec![
            schema(
                CLIPBOARD_MAX_ENTRIES,
                &defaults,
                SettingRule::Integer {
                    min: Some(1),
                    max: None,
                },
            ),
            schema(
                CLIPBOARD_MAX_ENTRY_BYTES,
                &defaults,
                SettingRule::Integer {
                    min: Some(1),
                    max: None,
                },
            ),
            schema(
                CLIPBOARD_MAX_TOTAL_BYTES,
                &defaults,
                SettingRule::Integer {
                    min: Some(1),
                    max: None,
                },
            ),
            schema(
                CLIPBOARD_MAX_AGE_SECONDS,
                &defaults,
                SettingRule::Integer {
                    min: Some(0),
                    max: None,
                },
            ),
            schema(CLIPBOARD_SENSITIVE_FILTER, &defaults, SettingRule::Boolean),
            schema(
                CLIPBOARD_HOTKEY,
                &defaults,
                SettingRule::String {
                    max_length: Some(64),
                },
            ),
            schema(
                CLIPBOARD_EXCLUDED_APPS,
                &defaults,
                SettingRule::StringList {
                    max_items: Some(256),
                    max_item_length: Some(260),
                },
            ),
        ]
    }
}

fn schema(
    key: &str,
    defaults: &BTreeMap<String, SettingValue>,
    rule: SettingRule,
) -> SettingSchema {
    SettingSchema::new(key, defaults[key].clone(), rule)
        .unwrap_or_else(|error| panic!("invalid Clipboard schema {key}: {error}"))
}

pub fn clipboard_config_from_values(
    values: &BTreeMap<String, SettingValue>,
) -> Result<ClipboardConfig, ProviderError> {
    let mut config = ClipboardConfig::default();
    if let Some(value) = values.get(CLIPBOARD_MAX_ENTRIES) {
        config.history.max_entries = usize_value(value, CLIPBOARD_MAX_ENTRIES)?;
    }
    if let Some(value) = values.get(CLIPBOARD_MAX_ENTRY_BYTES) {
        config.history.max_entry_bytes = usize_value(value, CLIPBOARD_MAX_ENTRY_BYTES)?;
    }
    if let Some(value) = values.get(CLIPBOARD_MAX_TOTAL_BYTES) {
        config.history.max_total_bytes = usize_value(value, CLIPBOARD_MAX_TOTAL_BYTES)?;
    }
    if let Some(value) = values.get(CLIPBOARD_MAX_AGE_SECONDS) {
        let seconds = integer_value(value, CLIPBOARD_MAX_AGE_SECONDS)?;
        if seconds < 0 {
            return Err(ProviderError::new("Clipboard max age must not be negative"));
        }
        config.history.max_age_seconds = (seconds != 0).then_some(seconds as u64);
    }
    if let Some(value) = values.get(CLIPBOARD_SENSITIVE_FILTER) {
        config.history.sensitive_filter = value
            .as_bool()
            .ok_or_else(|| ProviderError::new("Clipboard sensitive filter must be a boolean"))?;
    }
    if let Some(value) = values.get(CLIPBOARD_HOTKEY) {
        config.hotkey = value
            .as_str()
            .ok_or_else(|| ProviderError::new("Clipboard hotkey must be a string"))?
            .to_owned();
    }
    if let Some(value) = values.get(CLIPBOARD_EXCLUDED_APPS) {
        let apps = value
            .as_string_list()
            .ok_or_else(|| ProviderError::new("Clipboard excluded apps must be a string list"))?;
        config.history.excluded_apps = apps
            .iter()
            .map(|app| normalize_app_name(app))
            .collect::<BTreeSet<_>>();
    }
    config.normalized().map_err(ProviderError::from)
}

pub fn clipboard_values(
    config: &ClipboardConfig,
) -> Result<BTreeMap<String, SettingValue>, ProviderError> {
    let config = config.normalized()?;
    let HistoryConfig {
        max_entries,
        max_entry_bytes,
        max_total_bytes,
        max_age_seconds,
        sensitive_filter,
        excluded_apps,
    } = config.history;
    let max_age_seconds = match max_age_seconds {
        Some(seconds) => i64::try_from(seconds)
            .map_err(|_| ProviderError::new("Clipboard max age exceeds the setting range"))?,
        None => 0,
    };
    Ok(BTreeMap::from([
        (
            CLIPBOARD_MAX_ENTRIES.to_owned(),
            SettingValue::Integer(integer_from_usize(max_entries, CLIPBOARD_MAX_ENTRIES)?),
        ),
        (
            CLIPBOARD_MAX_ENTRY_BYTES.to_owned(),
            SettingValue::Integer(integer_from_usize(
                max_entry_bytes,
                CLIPBOARD_MAX_ENTRY_BYTES,
            )?),
        ),
        (
            CLIPBOARD_MAX_TOTAL_BYTES.to_owned(),
            SettingValue::Integer(integer_from_usize(
                max_total_bytes,
                CLIPBOARD_MAX_TOTAL_BYTES,
            )?),
        ),
        (
            CLIPBOARD_MAX_AGE_SECONDS.to_owned(),
            SettingValue::Integer(max_age_seconds),
        ),
        (
            CLIPBOARD_SENSITIVE_FILTER.to_owned(),
            SettingValue::Bool(sensitive_filter),
        ),
        (
            CLIPBOARD_HOTKEY.to_owned(),
            SettingValue::String(config.hotkey),
        ),
        (
            CLIPBOARD_EXCLUDED_APPS.to_owned(),
            SettingValue::StringList(excluded_apps.into_iter().collect()),
        ),
    ]))
}

fn integer_value(value: &SettingValue, key: &str) -> Result<i64, ProviderError> {
    value
        .as_integer()
        .ok_or_else(|| ProviderError::new(format!("{key} must be an integer")))
}

fn usize_value(value: &SettingValue, key: &str) -> Result<usize, ProviderError> {
    let value = integer_value(value, key)?;
    usize::try_from(value).map_err(|_| ProviderError::new(format!("{key} is out of range")))
}

fn integer_from_usize(value: usize, key: &str) -> Result<i64, ProviderError> {
    i64::try_from(value).map_err(|_| ProviderError::new(format!("{key} exceeds the setting range")))
}

impl From<ConfigError> for ProviderError {
    fn from(error: ConfigError) -> Self {
        Self::new(error.message)
    }
}

pub fn normalize_excluded_apps(values: &[String]) -> Vec<String> {
    values
        .iter()
        .map(|app| normalize_app_name(app))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn normalize_clipboard_hotkey(value: &str) -> Result<String, ProviderError> {
    normalize_hotkey(value).map_err(ProviderError::from)
}
