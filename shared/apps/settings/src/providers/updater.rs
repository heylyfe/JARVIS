use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};

pub const UPDATES_CHANNEL: &str = "updates.channel";
pub const UPDATES_PINNED_VERSION: &str = "updates.pinned_version";
pub const UPDATES_AUTOMATIC: &str = "updates.automatic";

#[derive(Clone, Copy, Debug, Default)]
pub struct UpdaterSettingsProvider;

impl SettingsProvider for UpdaterSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        vec![
            SettingSchema::new(
                UPDATES_CHANNEL,
                SettingValue::from("stable"),
                SettingRule::Choice {
                    options: vec![
                        "stable".to_string(),
                        "beta".to_string(),
                        "pinned".to_string(),
                    ],
                },
            )
            .expect("updater channel schema is valid"),
            SettingSchema::new(
                UPDATES_PINNED_VERSION,
                SettingValue::from(""),
                SettingRule::String {
                    max_length: Some(128),
                },
            )
            .expect("pinned version schema is valid"),
            SettingSchema::new(
                UPDATES_AUTOMATIC,
                SettingValue::Bool(false),
                SettingRule::Boolean,
            )
            .expect("automatic update schema is valid"),
        ]
    }
}
