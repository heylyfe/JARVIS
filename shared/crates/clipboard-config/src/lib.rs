#![forbid(unsafe_code)]

mod hotkey;

pub use hotkey::{normalize_hotkey, DEFAULT_HOTKEY};

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryConfig {
    pub max_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_bytes: usize,
    pub max_age_seconds: Option<u64>,
    pub sensitive_filter: bool,
    pub excluded_apps: BTreeSet<String>,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            max_entries: 100,
            max_entry_bytes: 8 * 1024 * 1024,
            max_total_bytes: 32 * 1024 * 1024,
            max_age_seconds: Some(30 * 24 * 60 * 60),
            sensitive_filter: true,
            excluded_apps: default_excluded_apps(),
        }
    }
}

impl HistoryConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.max_entries == 0 {
            return Err(ConfigError::new("max_entries must be greater than zero"));
        }
        if self.max_entry_bytes == 0 {
            return Err(ConfigError::new(
                "max_entry_bytes must be greater than zero",
            ));
        }
        if self.max_total_bytes == 0 {
            return Err(ConfigError::new(
                "max_total_bytes must be greater than zero",
            ));
        }
        if self
            .excluded_apps
            .iter()
            .any(|app| normalize_app_name(app).is_empty())
        {
            return Err(ConfigError::new("excluded app names must not be empty"));
        }
        Ok(())
    }

    pub fn excludes_app(&self, source_app: Option<&str>) -> bool {
        source_app
            .map(normalize_app_name)
            .map(|app| {
                self.excluded_apps
                    .iter()
                    .any(|excluded| normalize_app_name(excluded) == app)
            })
            .unwrap_or(false)
    }

    pub fn normalized(&self) -> Self {
        let mut config = self.clone();
        config.excluded_apps = config
            .excluded_apps
            .iter()
            .map(|app| normalize_app_name(app))
            .collect();
        config
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardConfig {
    pub history: HistoryConfig,
    pub hotkey: String,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            history: HistoryConfig::default(),
            hotkey: DEFAULT_HOTKEY.to_owned(),
        }
    }
}

impl ClipboardConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.history.validate()?;
        normalize_hotkey(&self.hotkey).map(|_| ())
    }

    pub fn normalized(&self) -> Result<Self, ConfigError> {
        let config = Self {
            history: self.history.normalized(),
            hotkey: normalize_hotkey(&self.hotkey)?,
        };
        config.validate()?;
        Ok(config)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub message: String,
}

impl ConfigError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for ConfigError {}

pub fn normalize_app_name(app: &str) -> String {
    let name = app
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(app)
        .trim()
        .to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

pub fn default_excluded_apps() -> BTreeSet<String> {
    [
        "1password",
        "bitwarden",
        "dashlane",
        "enpass",
        "keeperpasswordmanager",
        "keepass",
        "keepassxc",
        "lastpass",
        "nordpass",
        "passwordsafe",
        "proton pass",
        "protonpass",
        "pwsafe",
        "roboform",
        "zohovault",
    ]
    .iter()
    .map(|app| (*app).to_owned())
    .collect()
}
