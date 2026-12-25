//! Notification settings on the shared Settings schema (`apps/settings`).

use crate::model::{Severity, Source};
use crate::policy::{NotificationConfig, QuietHours, SourcePolicy};
use settings::{ProviderError, SettingRule, SettingSchema, SettingValue, SettingsProvider};
use std::collections::BTreeMap;

pub const ENABLED: &str = "notifications.enabled";
pub const QUIET_HOURS_ENABLED: &str = "notifications.quiet_hours.enabled";
pub const QUIET_HOURS_START: &str = "notifications.quiet_hours.start_minute";
pub const QUIET_HOURS_END: &str = "notifications.quiet_hours.end_minute";
pub const SILENCE_WHILE_GAMING: &str = "notifications.gaming.silence";
pub const CRITICAL_BREAKS_THROUGH: &str = "notifications.critical_breaks_through";
pub const RATE_LIMIT_PER_MINUTE: &str = "notifications.rate_limit_per_minute";
pub const DEDUP_WINDOW_SECONDS: &str = "notifications.dedup_window_seconds";
pub const HISTORY_MAX_ENTRIES: &str = "notifications.history.max_entries";
pub const HISTORY_MAX_AGE_DAYS: &str = "notifications.history.max_age_days";

/// Sources that get their own settings rows, with their default minimum
/// severity. Network and Resource Engine change state often, so they start
/// at Warning; everything else starts at Info.
pub const KNOWN_SOURCES: [(&str, Severity); 8] = [
    (Source::AUTOMATION, Severity::Info),
    (Source::NETWORK, Severity::Warning),
    (Source::UPDATER, Severity::Info),
    (Source::RECOVERY, Severity::Info),
    (Source::RESOURCE_ENGINE, Severity::Warning),
    (Source::SANDBOX, Severity::Info),
    (Source::AUDIO, Severity::Info),
    (Source::SCREENSHOT, Severity::Info),
];

pub fn source_enabled_key(source: &str) -> String {
    format!("notifications.source.{source}.enabled")
}

pub fn source_min_severity_key(source: &str) -> String {
    format!("notifications.source.{source}.min_severity")
}

/// Register with `settings::Registry::register_provider`.
pub struct NotificationSettingsProvider;

impl SettingsProvider for NotificationSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        let d = default_config();
        let q = d.quiet_hours.expect("default quiet hours are set");
        let minute = || SettingRule::Integer {
            min: Some(0),
            max: Some(1439),
        };
        let mut out = vec![
            bool_schema(ENABLED, d.enabled),
            bool_schema(QUIET_HOURS_ENABLED, true),
            int_schema(QUIET_HOURS_START, q.start_minute.into(), minute()),
            int_schema(QUIET_HOURS_END, q.end_minute.into(), minute()),
            bool_schema(SILENCE_WHILE_GAMING, d.silence_while_gaming),
            bool_schema(CRITICAL_BREAKS_THROUGH, d.critical_breaks_through),
            int_schema(
                RATE_LIMIT_PER_MINUTE,
                d.rate_limit_per_minute.into(),
                SettingRule::Integer {
                    min: Some(1),
                    max: Some(60),
                },
            ),
            int_schema(
                DEDUP_WINDOW_SECONDS,
                d.dedup_window_secs as i64,
                SettingRule::Integer {
                    min: Some(0),
                    max: Some(86_400),
                },
            ),
            int_schema(
                HISTORY_MAX_ENTRIES,
                d.history_max_entries as i64,
                SettingRule::Integer {
                    min: Some(10),
                    max: Some(10_000),
                },
            ),
            int_schema(
                HISTORY_MAX_AGE_DAYS,
                (d.history_max_age_secs / 86_400) as i64,
                SettingRule::Integer {
                    min: Some(1),
                    max: Some(365),
                },
            ),
        ];
        for (source, min) in KNOWN_SOURCES {
            out.push(bool_schema(&source_enabled_key(source), true));
            out.push(
                SettingSchema::new(
                    source_min_severity_key(source),
                    SettingValue::String(min.as_str().into()),
                    SettingRule::Choice {
                        options: ["info", "warning", "critical"].map(String::from).into(),
                    },
                )
                .expect("valid notification setting"),
            );
        }
        out
    }
}

/// Defaults, with the per-source rows for [`KNOWN_SOURCES`].
pub fn default_config() -> NotificationConfig {
    let mut config = NotificationConfig::default();
    for (source, min_severity) in KNOWN_SOURCES {
        config.sources.insert(
            source.into(),
            SourcePolicy {
                enabled: true,
                min_severity,
            },
        );
    }
    config
}

/// Builds the config from stored values; missing keys keep their defaults.
pub fn config_from_values(
    values: &BTreeMap<String, SettingValue>,
) -> Result<NotificationConfig, ProviderError> {
    let mut c = default_config();
    let flag = |key: &str, default: bool| -> Result<bool, ProviderError> {
        values.get(key).map_or(Ok(default), |v| {
            v.as_bool()
                .ok_or_else(|| ProviderError::new(format!("{key} must be a boolean")))
        })
    };
    let int = |key: &str, default: i64, min: i64, max: i64| -> Result<i64, ProviderError> {
        let value = values.get(key).map_or(Ok(default), |v| {
            v.as_integer()
                .ok_or_else(|| ProviderError::new(format!("{key} must be an integer")))
        })?;
        if (min..=max).contains(&value) {
            Ok(value)
        } else {
            Err(ProviderError::new(format!("{key} must be {min} to {max}")))
        }
    };

    c.enabled = flag(ENABLED, c.enabled)?;
    let q = c.quiet_hours.expect("default quiet hours are set");
    c.quiet_hours = flag(QUIET_HOURS_ENABLED, true)?
        .then(|| -> Result<QuietHours, ProviderError> {
            Ok(QuietHours {
                start_minute: int(QUIET_HOURS_START, q.start_minute.into(), 0, 1439)? as u16,
                end_minute: int(QUIET_HOURS_END, q.end_minute.into(), 0, 1439)? as u16,
            })
        })
        .transpose()?;
    c.silence_while_gaming = flag(SILENCE_WHILE_GAMING, c.silence_while_gaming)?;
    c.critical_breaks_through = flag(CRITICAL_BREAKS_THROUGH, c.critical_breaks_through)?;
    c.rate_limit_per_minute =
        int(RATE_LIMIT_PER_MINUTE, c.rate_limit_per_minute.into(), 1, 60)? as u32;
    c.dedup_window_secs = int(DEDUP_WINDOW_SECONDS, c.dedup_window_secs as i64, 0, 86_400)? as u64;
    c.history_max_entries = int(
        HISTORY_MAX_ENTRIES,
        c.history_max_entries as i64,
        10,
        10_000,
    )? as usize;
    c.history_max_age_secs = int(
        HISTORY_MAX_AGE_DAYS,
        (c.history_max_age_secs / 86_400) as i64,
        1,
        365,
    )? as u64
        * 86_400;

    for (source, policy) in c.sources.iter_mut() {
        policy.enabled = flag(&source_enabled_key(source), policy.enabled)?;
        let key = source_min_severity_key(source);
        if let Some(value) = values.get(&key) {
            policy.min_severity = value.as_str().and_then(Severity::parse).ok_or_else(|| {
                ProviderError::new(format!("{key} must be info, warning or critical"))
            })?;
        }
    }
    Ok(c)
}

fn bool_schema(key: &str, default: bool) -> SettingSchema {
    SettingSchema::new(key, SettingValue::Bool(default), SettingRule::Boolean)
        .expect("valid notification setting")
}

fn int_schema(key: &str, default: i64, rule: SettingRule) -> SettingSchema {
    SettingSchema::new(key, SettingValue::Integer(default), rule)
        .expect("valid notification setting")
}
