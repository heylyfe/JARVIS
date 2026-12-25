use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};

/// `auto` lets Session find games by itself; `on` and `off` decide for it.
pub const GAMING_MODE: &str = "gaming.mode";

pub struct GamingSettingsProvider;

impl SettingsProvider for GamingSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        let options = ["auto", "off", "on"].map(str::to_owned).to_vec();
        vec![SettingSchema::new(
            GAMING_MODE,
            SettingValue::from("auto"),
            SettingRule::Choice { options },
        )
        .expect("gaming setting schema is valid")]
    }
}
