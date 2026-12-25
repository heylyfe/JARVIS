use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};

/// Lets the tray helper save every copied item to the Clipboard history, also
/// while Clipboard is closed. Off until the user turns it on.
pub const HELPER_RECORD_CLIPBOARD: &str = "helper.record_clipboard";

pub struct HelperSettingsProvider;

impl SettingsProvider for HelperSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        vec![SettingSchema::new(
            HELPER_RECORD_CLIPBOARD,
            SettingValue::Bool(false),
            SettingRule::Boolean,
        )
        .expect("helper setting schema is valid")]
    }
}
