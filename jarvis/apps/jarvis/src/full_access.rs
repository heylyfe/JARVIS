use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

pub const FULL_ACCESS_DISCLAIMER: &str = "JARVIS can change files, settings and run programs without asking each time; mistakes can lose data; the user is responsible; it can be turned off at any time.";
pub const FULL_ACCESS_ACCEPTANCE: &str = "I understand";
pub const FULL_ACCESS_SETTING_KEY: &str = "jarvis.full_access";
const SETTINGS_FILE_VERSION: u32 = 1;
const MAX_SETTINGS_FILE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FullAccessAcceptance {
    pub accepted_unix_ms: u64,
    pub accepted_date_utc: String,
    pub disclaimer_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullAccessDisclaimer {
    pub text: String,
    pub version: String,
    pub changed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedSettings {
    version: u32,
    key: String,
    acceptance: Option<FullAccessAcceptance>,
}

#[derive(Clone, Debug)]
pub struct FullAccessSettings {
    path: Option<PathBuf>,
    disclaimer: String,
    version: String,
    enabled: bool,
    acceptance: Option<FullAccessAcceptance>,
}

impl Default for FullAccessSettings {
    fn default() -> Self {
        Self {
            path: None,
            disclaimer: FULL_ACCESS_DISCLAIMER.to_string(),
            version: disclaimer_version(FULL_ACCESS_DISCLAIMER),
            enabled: false,
            acceptance: None,
        }
    }
}

impl FullAccessSettings {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        Self::open_with_disclaimer(path, FULL_ACCESS_DISCLAIMER)
    }

    pub fn open_with_disclaimer(path: impl Into<PathBuf>, disclaimer: &str) -> Result<Self> {
        validate_disclaimer(disclaimer)?;
        let path = path.into();
        validate_settings_path(&path)?;
        let acceptance = if path.exists() {
            let bytes = fs::read(&path).map_err(|error| {
                CoreError::InvalidInput(format!("Cannot read Full Access settings: {error}"))
            })?;
            if bytes.len() as u64 > MAX_SETTINGS_FILE_BYTES {
                return Err(CoreError::InvalidInput(
                    "Full Access settings exceed 64 KiB".to_string(),
                ));
            }
            let persisted: PersistedSettings = serde_json::from_slice(&bytes).map_err(|error| {
                CoreError::InvalidInput(format!("Invalid Full Access settings JSON: {error}"))
            })?;
            if persisted.version != SETTINGS_FILE_VERSION {
                return Err(CoreError::InvalidInput(
                    "Unsupported Full Access settings version".to_string(),
                ));
            }
            if persisted.key != FULL_ACCESS_SETTING_KEY {
                return Err(CoreError::InvalidInput(
                    "Unexpected Full Access Settings key".to_string(),
                ));
            }
            if let Some(acceptance) = persisted.acceptance.as_ref() {
                validate_acceptance(acceptance)?;
            }
            persisted.acceptance
        } else {
            None
        };
        let version = disclaimer_version(disclaimer);
        Ok(Self {
            path: Some(path),
            disclaimer: disclaimer.to_string(),
            version,
            enabled: false,
            acceptance,
        })
    }

    pub fn is_persistent(&self) -> bool {
        self.path.is_some()
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn acceptance(&self) -> Option<&FullAccessAcceptance> {
        self.acceptance.as_ref()
    }

    pub fn disclaimer(&self) -> FullAccessDisclaimer {
        FullAccessDisclaimer {
            text: self.disclaimer.clone(),
            version: self.version.clone(),
            changed: self
                .acceptance
                .as_ref()
                .is_some_and(|acceptance| acceptance.disclaimer_version != self.version),
        }
    }

    pub(crate) fn accept(&mut self, phrase: &str) -> Result<FullAccessAcceptance> {
        if phrase != FULL_ACCESS_ACCEPTANCE {
            return Err(CoreError::InvalidInput(format!(
                "Type exactly '{FULL_ACCESS_ACCEPTANCE}' to accept the Full Access disclaimer"
            )));
        }
        let path = self.path.as_ref().ok_or_else(|| {
            CoreError::PermissionDenied(
                "Full Access requires an explicit persistent Settings file".to_string(),
            )
        })?;
        let accepted_unix_ms = now_unix_ms();
        let acceptance = FullAccessAcceptance {
            accepted_unix_ms,
            accepted_date_utc: utc_date(accepted_unix_ms),
            disclaimer_version: self.version.clone(),
        };
        let persisted = PersistedSettings {
            version: SETTINGS_FILE_VERSION,
            key: FULL_ACCESS_SETTING_KEY.to_string(),
            acceptance: Some(acceptance.clone()),
        };
        write_settings(path, &persisted)?;
        self.acceptance = Some(acceptance.clone());
        self.enabled = true;
        Ok(acceptance)
    }

    pub(crate) fn force_off(&mut self) {
        self.enabled = false;
    }
}

fn validate_disclaimer(disclaimer: &str) -> Result<()> {
    if disclaimer.trim().is_empty()
        || disclaimer.chars().count() > 4096
        || disclaimer.chars().any(char::is_control)
    {
        return Err(CoreError::InvalidInput(
            "Full Access disclaimer must be 1..=4096 non-control characters".to_string(),
        ));
    }
    Ok(())
}

fn validate_settings_path(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || !path.is_absolute() {
        return Err(CoreError::InvalidInput(
            "Full Access settings require an explicit absolute file path".to_string(),
        ));
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        if !parent.is_dir() {
            return Err(CoreError::InvalidInput(
                "Full Access settings parent directory does not exist".to_string(),
            ));
        }
    }
    Ok(())
}

fn validate_acceptance(acceptance: &FullAccessAcceptance) -> Result<()> {
    let date = acceptance.accepted_date_utc.as_bytes();
    let valid_date = date.len() == 10
        && date[4] == b'-'
        && date[7] == b'-'
        && date
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit());
    if !valid_date
        || utc_date(acceptance.accepted_unix_ms) != acceptance.accepted_date_utc
        || acceptance.disclaimer_version.len() != 24
        || !acceptance.disclaimer_version.starts_with("fnv1a64:")
    {
        return Err(CoreError::InvalidInput(
            "Invalid Full Access acceptance record".to_string(),
        ));
    }
    Ok(())
}

fn write_settings(path: &Path, settings: &PersistedSettings) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|error| {
        CoreError::Internal(format!("Cannot encode Full Access settings: {error}"))
    })?;
    let name = path.file_name().ok_or_else(|| {
        CoreError::InvalidInput("Full Access settings must name a file".to_string())
    })?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = path.with_file_name(format!(
        ".{}.{}.{nonce}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| -> Result<()> {
        let mut file = options.open(&temporary).map_err(|error| {
            CoreError::Internal(format!("Cannot create Full Access settings: {error}"))
        })?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|error| {
                CoreError::Internal(format!("Cannot write Full Access settings: {error}"))
            })?;
        drop(file);
        fs::rename(&temporary, path).map_err(|error| {
            CoreError::Internal(format!("Cannot replace Full Access settings: {error}"))
        })?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn disclaimer_version(text: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("fnv1a64:{hash:016x}")
}

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

pub(crate) fn utc_date(unix_ms: u64) -> String {
    let days = (unix_ms / 86_400_000) as i64;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disclaimer_version_changes_with_the_text() {
        assert_eq!(disclaimer_version("same"), disclaimer_version("same"));
        assert_ne!(disclaimer_version("same"), disclaimer_version("changed"));
        assert_eq!(disclaimer_version("same").len(), 24);
    }

    #[test]
    fn utc_dates_include_leap_days() {
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(951_782_400_000), "2000-02-29");
        assert_eq!(utc_date(1_797_811_200_000), "2026-12-21");
    }
}
