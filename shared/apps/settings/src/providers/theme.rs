use super::ProviderError;
use crate::night::{DARK_FROM, DARK_UNTIL, DARK_WHEN};
use crate::{SettingRule, SettingSchema, SettingValue, SettingsProvider};
use design_tokens::ui::startup::Startup;
use design_tokens::{Rgb, TokenError, TokenSet};
use std::str::FromStr;

/// The picture that plays at the first sign-in: `bloom`, `dream` or `cat`.
pub const STARTUP_SETTING: &str = "appearance.startup";
pub const THEME_SETTING: &str = "appearance.theme";
pub const REDUCED_MOTION_SETTING: &str = "accessibility.reduced_motion";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolvedTheme {
    Light,
    Dark,
    HighContrast,
}

impl ResolvedTheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::HighContrast => "high-contrast",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemePreference {
    Light,
    Dark,
    HighContrast,
    #[default]
    System,
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::HighContrast => "high-contrast",
            Self::System => "system",
        }
    }

    pub fn resolve(self, system: Option<ResolvedTheme>) -> ResolvedTheme {
        match self {
            Self::Light => ResolvedTheme::Light,
            Self::Dark => ResolvedTheme::Dark,
            Self::HighContrast => ResolvedTheme::HighContrast,
            Self::System => system.unwrap_or(ResolvedTheme::Light),
        }
    }
}

impl FromStr for ThemePreference {
    type Err = ProviderError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            "high-contrast" => Ok(Self::HighContrast),
            "system" => Ok(Self::System),
            _ => Err(ProviderError::new(format!(
                "unknown theme preference: {value}"
            ))),
        }
    }
}

pub struct ThemeSettingsProvider;

impl ThemeSettingsProvider {
    pub fn token_set() -> &'static TokenSet {
        TokenSet::embedded()
    }
}

impl SettingsProvider for ThemeSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        let mut options: Vec<String> = Self::token_set()
            .theme_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        options.push("system".to_owned());
        options.sort();
        options.dedup();
        let minutes = |key: &str, default: i64| {
            let rule = SettingRule::Integer {
                min: Some(0),
                max: Some(24 * 60 - 1),
            };
            SettingSchema::new(key, default.into(), rule).expect("a time of day is valid")
        };
        vec![
            SettingSchema::new(
                THEME_SETTING,
                SettingValue::from(ThemePreference::System.as_str()),
                SettingRule::Choice { options },
            )
            .expect("embedded design tokens define valid theme choices"),
            SettingSchema::new(
                DARK_WHEN,
                SettingValue::from("off"),
                SettingRule::Choice {
                    options: ["off", "sunset", "hours"].map(String::from).into(),
                },
            )
            .expect("dark hours are valid"),
            SettingSchema::new(
                STARTUP_SETTING,
                SettingValue::from(Startup::default().id()),
                SettingRule::Choice {
                    options: Startup::ALL.map(|one| one.id().to_owned()).into(),
                },
            )
            .expect("startups are valid choices"),
            minutes(DARK_FROM, 20 * 60),
            minutes(DARK_UNTIL, 7 * 60),
        ]
    }
}

pub struct ReducedMotionSettingsProvider;

impl SettingsProvider for ReducedMotionSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        vec![SettingSchema::new(
            REDUCED_MOTION_SETTING,
            SettingValue::Bool(false),
            SettingRule::Boolean,
        )
        .expect("reduced motion schema is valid")]
    }
}

pub fn effective_reduced_motion(system_reduced_motion: bool, app_override: bool) -> bool {
    system_reduced_motion || app_override
}

pub fn theme_background(
    preference: ThemePreference,
    system: Option<ResolvedTheme>,
) -> Result<Rgb, TokenError> {
    ThemeSettingsProvider::token_set()
        .theme_color(preference.resolve(system).as_str(), "background")
}
