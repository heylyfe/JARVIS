use crate::{EchoConfig, PillConfig};
use ::settings::{
    ProviderError, SettingValue, SettingsBackend, ECHO_SHOW_OUTLINE, ECHO_SHOW_PILL,
    JARVIS_PILL_COMPANION, JARVIS_PILL_ENABLED, JARVIS_PILL_REDUCED_MOTION,
    JARVIS_PILL_SHOW_OVER_FULLSCREEN, REDUCED_MOTION_SETTING,
};
use design_tokens::pets::{self, Pet};
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn config_from_values(
    values: &BTreeMap<String, SettingValue>,
) -> Result<PillConfig, ProviderError> {
    let defaults = PillConfig::default();
    Ok(PillConfig {
        enabled: flag(values, JARVIS_PILL_ENABLED, defaults.enabled)?,
        show_over_fullscreen: flag(
            values,
            JARVIS_PILL_SHOW_OVER_FULLSCREEN,
            defaults.show_over_fullscreen,
        )?,
        reduced_motion: flag(values, JARVIS_PILL_REDUCED_MOTION, defaults.reduced_motion)?
            || flag(values, REDUCED_MOTION_SETTING, false)?,
        pet: pet(values, defaults.pet.clone())?,
        ..defaults
    })
}

pub fn echo_config_from_values(
    values: &BTreeMap<String, SettingValue>,
) -> Result<EchoConfig, ProviderError> {
    let defaults = EchoConfig::default();
    Ok(EchoConfig {
        show_pill: flag(values, ECHO_SHOW_PILL, defaults.show_pill)?,
        show_outline: flag(values, ECHO_SHOW_OUTLINE, defaults.show_outline)?,
        show_over_fullscreen: flag(
            values,
            JARVIS_PILL_SHOW_OVER_FULLSCREEN,
            defaults.show_over_fullscreen,
        )?,
        reduced_motion: flag(values, JARVIS_PILL_REDUCED_MOTION, defaults.reduced_motion)?
            || flag(values, REDUCED_MOTION_SETTING, false)?,
        ..defaults
    })
}

pub fn echo_config_from_backend(
    backend: &mut dyn SettingsBackend,
) -> Result<EchoConfig, ProviderError> {
    let mut values = BTreeMap::new();
    for key in [
        ECHO_SHOW_PILL,
        ECHO_SHOW_OUTLINE,
        JARVIS_PILL_SHOW_OVER_FULLSCREEN,
        JARVIS_PILL_REDUCED_MOTION,
        REDUCED_MOTION_SETTING,
    ] {
        if let Some(value) = backend
            .read(key)
            .map_err(|error| ProviderError::new(error.to_string()))?
        {
            values.insert(key.to_string(), value);
        }
    }
    echo_config_from_values(&values)
}

pub fn config_from_backend(backend: &mut dyn SettingsBackend) -> Result<PillConfig, ProviderError> {
    let mut values = BTreeMap::new();
    for key in [
        JARVIS_PILL_COMPANION,
        JARVIS_PILL_ENABLED,
        JARVIS_PILL_SHOW_OVER_FULLSCREEN,
        JARVIS_PILL_REDUCED_MOTION,
        REDUCED_MOTION_SETTING,
    ] {
        if let Some(value) = backend
            .read(key)
            .map_err(|error| ProviderError::new(error.to_string()))?
        {
            values.insert(key.to_string(), value);
        }
    }
    config_from_values(&values)
}

/// A pet this version cannot read is no reason for JARVIS not to start.
fn pet(
    values: &BTreeMap<String, SettingValue>,
    default: Option<Arc<Pet>>,
) -> Result<Option<Arc<Pet>>, ProviderError> {
    let Some(value) = values.get(JARVIS_PILL_COMPANION) else {
        return Ok(default);
    };
    match value.as_str() {
        Some(pets::NONE) => Ok(None),
        Some(id) => Ok(pets::find(id).or(default)),
        None => Err(ProviderError::new(format!(
            "{JARVIS_PILL_COMPANION} must be text"
        ))),
    }
}

fn flag(
    values: &BTreeMap<String, SettingValue>,
    key: &str,
    default: bool,
) -> Result<bool, ProviderError> {
    values.get(key).map_or(Ok(default), |value| {
        value
            .as_bool()
            .ok_or_else(|| ProviderError::new(format!("{key} must be a boolean")))
    })
}
