use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};
use design_tokens::pets;

pub const JARVIS_PILL_ENABLED: &str = "jarvis.pill.enabled";
pub const JARVIS_PILL_SHOW_OVER_FULLSCREEN: &str = "jarvis.pill.show_over_fullscreen";
pub const JARVIS_PILL_REDUCED_MOTION: &str = "jarvis.pill.reduced_motion";

/// The id of a pet in `design_tokens::pets`, a pet code, or `none`. Not a
/// list of choices: one unknown pet would make the whole file unreadable.
pub const JARVIS_PILL_COMPANION: &str = "jarvis.pill.companion";
/// Codes of the pets the person added.
pub const JARVIS_PILL_MY_PETS: &str = "jarvis.pill.my_pets";
/// `PET1`, a name of 24 letters and two pictures of 256 pixels.
const PET_CODE_LENGTH: usize = 543;

pub struct PillSettingsProvider;

impl SettingsProvider for PillSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        [
            (JARVIS_PILL_ENABLED, true),
            (JARVIS_PILL_SHOW_OVER_FULLSCREEN, false),
            (JARVIS_PILL_REDUCED_MOTION, false),
        ]
        .into_iter()
        .map(|(key, default)| {
            SettingSchema::new(key, SettingValue::Bool(default), SettingRule::Boolean)
                .expect("pill setting schema is valid")
        })
        .chain([
            SettingSchema::new(
                JARVIS_PILL_COMPANION,
                SettingValue::from(pets::DEFAULT),
                SettingRule::String {
                    max_length: Some(PET_CODE_LENGTH),
                },
            )
            .expect("companion schema is valid"),
            SettingSchema::new(
                JARVIS_PILL_MY_PETS,
                SettingValue::StringList(Vec::new()),
                SettingRule::StringList {
                    max_items: Some(50),
                    max_item_length: Some(PET_CODE_LENGTH),
                },
            )
            .expect("own pets schema is valid"),
        ])
        .collect()
    }
}
