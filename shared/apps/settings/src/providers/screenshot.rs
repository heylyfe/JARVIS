use super::ProviderError;
use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};
use screenshot_config::{validate_save_folder, CaptureMode, Hotkey, ScreenshotConfig};
use std::collections::BTreeMap;
use std::str::FromStr;

pub const SCREENSHOT_HOTKEY: &str = "screenshot.hotkey";
pub const SCREENSHOT_DEFAULT_MODE: &str = "screenshot.default_mode";
pub const SCREENSHOT_SAVE_FOLDER: &str = "screenshot.save_folder";
pub const SCREENSHOT_AUTO_SAVE: &str = "screenshot.auto_save";
pub const SCREENSHOT_SOUND: &str = "screenshot.sound";
pub const SCREENSHOT_NOTIFICATION: &str = "screenshot.notification";
pub const SCREENSHOT_ANNOTATE: &str = "screenshot.annotate";
pub const SCREENSHOT_NOTEPAD_VAULT: &str = "screenshot.notepad_vault";

pub struct ScreenshotSettingsProvider;

impl SettingsProvider for ScreenshotSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        let defaults = screenshot_values(&ScreenshotConfig::default())
            .expect("default Screenshot configuration fits setting values");
        vec![
            schema(
                SCREENSHOT_HOTKEY,
                &defaults,
                SettingRule::String {
                    max_length: Some(64),
                },
            ),
            schema(
                SCREENSHOT_DEFAULT_MODE,
                &defaults,
                SettingRule::Choice {
                    options: ["region", "monitor", "active-window", "desktop"]
                        .map(String::from)
                        .into(),
                },
            ),
            schema(
                SCREENSHOT_SAVE_FOLDER,
                &defaults,
                SettingRule::String {
                    max_length: Some(4096),
                },
            ),
            schema(SCREENSHOT_AUTO_SAVE, &defaults, SettingRule::Boolean),
            schema(SCREENSHOT_SOUND, &defaults, SettingRule::Boolean),
            schema(SCREENSHOT_NOTIFICATION, &defaults, SettingRule::Boolean),
            schema(SCREENSHOT_ANNOTATE, &defaults, SettingRule::Boolean),
            schema(
                SCREENSHOT_NOTEPAD_VAULT,
                &defaults,
                SettingRule::String {
                    max_length: Some(4096),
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
        .unwrap_or_else(|error| panic!("invalid Screenshot schema {key}: {error}"))
}

pub fn screenshot_config_from_values(
    values: &BTreeMap<String, SettingValue>,
) -> Result<ScreenshotConfig, ProviderError> {
    let mut config = ScreenshotConfig::default();
    if let Some(value) = values.get(SCREENSHOT_HOTKEY) {
        config.hotkey = Hotkey::from_str(
            value
                .as_str()
                .ok_or_else(|| ProviderError::new("Screenshot hotkey must be a string"))?,
        )
        .map_err(|error| ProviderError::new(error.message))?;
    }
    if let Some(value) = values.get(SCREENSHOT_DEFAULT_MODE) {
        config.default_mode = CaptureMode::from_str(
            value
                .as_str()
                .ok_or_else(|| ProviderError::new("Screenshot default mode must be a string"))?,
        )
        .map_err(|error| ProviderError::new(error.message))?;
    }
    if let Some(value) = values.get(SCREENSHOT_SAVE_FOLDER) {
        config.save_folder = value
            .as_str()
            .ok_or_else(|| ProviderError::new("Screenshot save folder must be a string"))?
            .to_owned();
    }
    if let Some(value) = values.get(SCREENSHOT_NOTEPAD_VAULT) {
        config.notepad_vault = value
            .as_str()
            .ok_or_else(|| ProviderError::new("Screenshot Notepad vault must be a string"))?
            .to_owned();
    }
    set_bool(values, SCREENSHOT_AUTO_SAVE, &mut config.auto_save)?;
    set_bool(values, SCREENSHOT_SOUND, &mut config.sound)?;
    set_bool(values, SCREENSHOT_NOTIFICATION, &mut config.notification)?;
    set_bool(values, SCREENSHOT_ANNOTATE, &mut config.annotate)?;
    config
        .validate()
        .map_err(|error| ProviderError::new(error.message))?;
    Ok(config)
}

pub fn screenshot_values(
    config: &ScreenshotConfig,
) -> Result<BTreeMap<String, SettingValue>, ProviderError> {
    config
        .validate()
        .map_err(|error| ProviderError::new(error.message))?;
    Ok(BTreeMap::from([
        (
            SCREENSHOT_HOTKEY.to_owned(),
            SettingValue::String(config.hotkey.to_string()),
        ),
        (
            SCREENSHOT_DEFAULT_MODE.to_owned(),
            SettingValue::String(config.default_mode.as_str().to_owned()),
        ),
        (
            SCREENSHOT_SAVE_FOLDER.to_owned(),
            SettingValue::String(config.save_folder.clone()),
        ),
        (
            SCREENSHOT_AUTO_SAVE.to_owned(),
            SettingValue::Bool(config.auto_save),
        ),
        (
            SCREENSHOT_SOUND.to_owned(),
            SettingValue::Bool(config.sound),
        ),
        (
            SCREENSHOT_NOTIFICATION.to_owned(),
            SettingValue::Bool(config.notification),
        ),
        (
            SCREENSHOT_ANNOTATE.to_owned(),
            SettingValue::Bool(config.annotate),
        ),
        (
            SCREENSHOT_NOTEPAD_VAULT.to_owned(),
            SettingValue::String(config.notepad_vault.clone()),
        ),
    ]))
}

pub fn normalize_screenshot_hotkey(value: &str) -> Result<String, ProviderError> {
    Hotkey::from_str(value)
        .map(|hotkey| hotkey.to_string())
        .map_err(|error| ProviderError::new(error.message))
}

pub fn normalize_screenshot_save_folder(value: &str) -> Result<String, ProviderError> {
    validate_save_folder(value)
        .map(|()| value.to_owned())
        .map_err(|error| ProviderError::new(error.message))
}

fn set_bool(
    values: &BTreeMap<String, SettingValue>,
    key: &str,
    target: &mut bool,
) -> Result<(), ProviderError> {
    if let Some(value) = values.get(key) {
        *target = value
            .as_bool()
            .ok_or_else(|| ProviderError::new(format!("{key} must be a boolean")))?;
    }
    Ok(())
}
