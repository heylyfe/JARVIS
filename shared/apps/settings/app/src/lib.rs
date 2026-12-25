//! What the Settings window shows: names, search, and values as text.

pub mod capture;
pub mod checkup;
pub mod clock;
mod companion;
pub mod extras;
pub mod local;
pub mod measure;
pub mod menu;
pub mod models;
mod names;
mod pages;
mod places;
pub mod prefs;
pub mod startup;
pub mod tracking;
pub mod whole_pc;

pub use companion::{adopt, choices, pet_name};
pub use names::{describe, Named, Unit};
pub use pages::{Page, PAGES};
pub use places::{place_of, spots, Block, Card, Place, Row, PLACES};

use notifications_core::settings::NotificationSettingsProvider;
use settings::{
    register_providers, FilePersistence, PerUserConfigBackend, Registry, SettingRule,
    SettingSchema, SettingValue, SettingsProvider, SettingsStore,
};
use std::path::Path;

pub type Store = SettingsStore<prefs::Backend, FilePersistence>;

/// Opens the file every LyfeOS app shares, the choices in Windows, and the
/// history of both beside the file.
pub fn open_store(config: &Path, windows: Box<dyn prefs::Windows>) -> Result<Store, String> {
    let mut registry = Registry::new();
    register_providers(&mut registry).map_err(|error| error.to_string())?;
    registry
        .register_provider(&NotificationSettingsProvider)
        .map_err(|error| error.to_string())?;
    registry
        .register_provider(&prefs::WindowsProvider)
        .map_err(|error| error.to_string())?;
    let mut file = PerUserConfigBackend::new(config);
    file.register_provider(&NotificationSettingsProvider)
        .map_err(|error| error.to_string())?;
    let backend = prefs::Backend { file, windows };
    let history = FilePersistence::new(config.with_file_name("history.bin"));
    SettingsStore::open(registry, backend, history).map_err(|error| error.to_string())
}

/// Every setting this app can change.
pub fn schemas() -> Vec<SettingSchema> {
    let mut registry = Registry::new();
    register_providers(&mut registry).expect("built-in settings are valid");
    let mut schemas: Vec<SettingSchema> = registry.schemas().cloned().collect();
    schemas.extend(NotificationSettingsProvider.settings());
    schemas.extend(prefs::WindowsProvider.settings());
    schemas
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found<'a> {
    Setting(&'a SettingSchema),
    Page(&'static Page),
}

/// LyfeOS settings first, then Windows pages. Names that match come before
/// other words that match.
pub fn search<'a>(query: &str, schemas: &'a [SettingSchema]) -> Vec<Found<'a>> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let rank = |name: &str, more: &str| {
        let (name, more) = (name.to_lowercase(), more.to_lowercase());
        if words.iter().all(|word| name.contains(word)) {
            Some(0)
        } else {
            let every = |word: &String| name.contains(word) || more.contains(word);
            words.iter().all(every).then_some(1)
        }
    };
    let settings = schemas.iter().filter_map(|schema| {
        let named = describe(schema.key());
        let more = format!("{} {}", named.words, schema.key());
        rank(&named.name, &more).map(|rank| (rank, Found::Setting(schema)))
    });
    let pages = PAGES
        .iter()
        .filter_map(|page| rank(page.name, page.words).map(|rank| (rank + 2, Found::Page(page))));
    let mut found: Vec<_> = settings.chain(pages).collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, found)| found).collect()
}

/// A value as a person reads it, and as [`parse`] accepts it.
pub fn show(key: &str, value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(true) => "On".into(),
        SettingValue::Bool(false) => "Off".into(),
        SettingValue::Integer(value) => match describe(key).unit {
            Unit::None => value.to_string(),
            Unit::Bytes => largest(*value, &[("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1 << 10)])
                .unwrap_or_else(|| format!("{value} bytes")),
            Unit::Seconds => largest(
                *value,
                &[("days", 86_400), ("hours", 3600), ("minutes", 60)],
            )
            .unwrap_or_else(|| format!("{value} seconds")),
            Unit::ClockMinutes => format!("{:02}:{:02}", value / 60, value % 60),
            Unit::Minutes if *value == 0 => "Never".into(),
            Unit::Minutes => largest(*value, &[("hours", 60)])
                .unwrap_or_else(|| format!("{value} minutes"))
                .replace("1 hours", "1 hour"),
        },
        SettingValue::String(value) => value.clone(),
        SettingValue::StringList(values) => values.join("; "),
    }
}

/// Only a whole number of a unit, so nothing is rounded away.
fn largest(value: i64, units: &[(&str, i64)]) -> Option<String> {
    let (name, size) = units
        .iter()
        .find(|(_, size)| value >= *size && value % size == 0)?;
    Some(format!("{} {name}", value / size))
}

/// Reads what a person typed. The store still checks the limits.
pub fn parse(schema: &SettingSchema, text: &str) -> Result<SettingValue, String> {
    let text = text.trim();
    Ok(match schema.rule() {
        SettingRule::Boolean => match text.to_lowercase().as_str() {
            "on" | "yes" | "true" => true.into(),
            "off" | "no" | "false" => false.into(),
            _ => return Err("Type on or off.".into()),
        },
        SettingRule::Integer { .. } => parse_number(describe(schema.key()).unit, text)?.into(),
        SettingRule::Choice { options } => options
            .iter()
            .find(|option| option.eq_ignore_ascii_case(text))
            .cloned()
            .ok_or_else(|| format!("Type one of: {}.", options.join(", ")))?
            .into(),
        SettingRule::String { .. } => text.into(),
        SettingRule::StringList { .. } => text
            .split(';')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
            .into(),
    })
}

fn parse_number(unit: Unit, text: &str) -> Result<i64, String> {
    let hint = match unit {
        Unit::None => "Type a whole number.",
        Unit::Bytes => "Type a size, such as 4 MB.",
        Unit::Seconds => "Type a time, such as 30 days.",
        Unit::ClockMinutes => "Type a time of day, such as 22:00.",
        Unit::Minutes => "Type a time, such as 15 minutes, or never.",
    };
    let read = |text: &str| text.trim().parse::<i64>().ok().filter(|value| *value >= 0);
    let value = if unit == Unit::ClockMinutes {
        text.split_once(':').and_then(|(hour, minute)| {
            let (hour, minute) = (read(hour)?, read(minute)?);
            (hour < 24 && minute < 60).then_some(hour * 60 + minute)
        })
    } else if unit == Unit::Minutes && text.eq_ignore_ascii_case("never") {
        Some(0)
    } else {
        let split = text
            .find(|letter: char| !letter.is_ascii_digit())
            .unwrap_or(text.len());
        let (number, name) = text.split_at(split);
        let size = match (unit, name.trim().to_lowercase().as_str()) {
            (_, "") | (Unit::Bytes, "bytes") => Some(1),
            (Unit::Bytes, "kb") => Some(1 << 10),
            (Unit::Bytes, "mb") => Some(1 << 20),
            (Unit::Bytes, "gb") => Some(1 << 30),
            (Unit::Minutes, "minute" | "minutes") => Some(1),
            (Unit::Minutes, "hour" | "hours") => Some(60),
            (Unit::Seconds, "second" | "seconds") => Some(1),
            (Unit::Seconds, "minute" | "minutes") => Some(60),
            (Unit::Seconds, "hour" | "hours") => Some(3600),
            (Unit::Seconds, "day" | "days") => Some(86_400),
            _ => None,
        };
        read(number)
            .zip(size)
            .and_then(|(number, size)| number.checked_mul(size))
    };
    value.ok_or_else(|| hint.to_owned())
}

/// A choice as a person reads it: the shared file keeps `high-contrast`.
pub fn choice_name(key: &str, option: &str) -> String {
    let own = match (key, option) {
        (settings::THEME_SETTING, "system") => "Like Windows",
        (settings::night::DARK_WHEN, "off") => "By hand",
        (settings::night::DARK_WHEN, "sunset") => "At sunset",
        (settings::night::DARK_WHEN, "hours") => "At set hours",
        (hotkeys::WINDOWS_KEY, "start") => "Start menu",
        (settings::PERFORMANCE_MODE, "ai") => "AI",
        (_, "auto") => "By itself",
        (settings::ECHO_ENGINE | settings::ECHO_BIG_ENGINE, "llama.cpp") => "llama.cpp",
        (_, "cli") => "Another CLI",
        (_, "claude api") => "Claude API",
        (_, "claude code") => "Claude Code",
        (_, "openai api") => "OpenAI API",
        (_, "mistral api") => "Mistral API",
        (_, "other api") => "Other API",
        _ => "",
    };
    if !own.is_empty() {
        return own.into();
    }
    let words = option.replace(['-', '_'], " ");
    let mut letters = words.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}
