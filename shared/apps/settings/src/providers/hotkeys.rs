use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};
use ::hotkeys::{Shortcut, WINDOWS_KEY, WINDOWS_KEY_OPENS};

/// Every shortcut in the shared list that has no setting of its app, and what
/// the Windows key alone opens.
pub struct HotkeysSettingsProvider;

impl SettingsProvider for HotkeysSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        let options = WINDOWS_KEY_OPENS.map(String::from).to_vec();
        let windows = (
            WINDOWS_KEY,
            WINDOWS_KEY_OPENS[0],
            SettingRule::Choice { options },
        );
        let own = Shortcut::ALL.map(Shortcut::about).into_iter();
        let own = own.filter(|about| about.key.starts_with("hotkeys."));
        let keys = own.map(|about| {
            let max_length = Some(64);
            (about.key, about.keys, SettingRule::String { max_length })
        });
        std::iter::once(windows)
            .chain(keys)
            .map(|(key, default, rule)| {
                SettingSchema::new(key, SettingValue::from(default), rule)
                    .expect("shortcut setting schemas are valid")
            })
            .collect()
    }
}
