use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};

/// Which of [`PERFORMANCE_MODES`] is on. Session follows it and tells the apps.
pub const PERFORMANCE_MODE: &str = "performance.mode";

/// The saved word, the name on a button, and what the mode does.
pub const PERFORMANCE_MODES: [(&str, &str, &str); 5] = [
    (
        "normal",
        "Normal",
        "Everything on. LyfeOS still goes quiet for a game.",
    ),
    (
        "gaming",
        "Gaming",
        "Quiet as during a game, until you pick another mode.",
    ),
    (
        "saver",
        "Saver",
        "Windows' Power saver, no animations, mail less often.",
    ),
    (
        "minimal",
        "Minimal",
        "Frees JARVIS's model. No widgets, motion or mail checks.",
    ),
    (
        "ai",
        "AI",
        "JARVIS's model stays ready in games. The PC stays awake.",
    ),
];

pub struct PerformanceSettingsProvider;

impl SettingsProvider for PerformanceSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        let options = PERFORMANCE_MODES.map(|(id, ..)| id.to_owned()).to_vec();
        vec![SettingSchema::new(
            PERFORMANCE_MODE,
            SettingValue::from("normal"),
            SettingRule::Choice { options },
        )
        .expect("performance setting schema is valid")]
    }
}
