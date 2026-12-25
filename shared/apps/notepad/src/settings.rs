use crate::editor::App;
use crate::theme::Theme;
use ::settings::{
    BackendError, Consent, MemoryPersistence, PerUserConfigBackend, Registry, RegistryError,
    ResolvedTheme, SettingRule, SettingSchema, SettingValue, SettingsError as SharedSettingsError,
    SettingsProvider, SettingsStore, ThemePreference, ThemeSettingsProvider, THEME_SETTING,
};
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub const FONT_FAMILY: &str = "notepad.font.family";
pub const FONT_SIZE: &str = "notepad.font.size";
pub const WRAP_ENABLED: &str = "notepad.wrap.enabled";
pub const WRAP_COLUMNS: &str = "notepad.wrap.columns";
pub const SYNTAX_THEME: &str = "notepad.syntax.theme";

#[derive(Debug)]
pub enum SettingsPanelError {
    Shared(SharedSettingsError),
    Registry(RegistryError),
    Backend(BackendError),
    Invalid(String),
}

impl fmt::Display for SettingsPanelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shared(error) => write!(f, "settings error: {error}"),
            Self::Registry(error) => write!(f, "settings registry error: {error}"),
            Self::Backend(error) => write!(f, "settings backend error: {error}"),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for SettingsPanelError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Shared(error) => Some(error),
            Self::Registry(error) => Some(error),
            Self::Backend(error) => Some(error),
            Self::Invalid(_) => None,
        }
    }
}

impl From<SharedSettingsError> for SettingsPanelError {
    fn from(error: SharedSettingsError) -> Self {
        Self::Shared(error)
    }
}

impl From<RegistryError> for SettingsPanelError {
    fn from(error: RegistryError) -> Self {
        Self::Registry(error)
    }
}

impl From<BackendError> for SettingsPanelError {
    fn from(error: BackendError) -> Self {
        Self::Backend(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxTheme {
    MatchTheme,
    Dark,
    Light,
    HighContrast,
}

impl SyntaxTheme {
    pub const ALL: [Self; 4] = [
        Self::MatchTheme,
        Self::Dark,
        Self::Light,
        Self::HighContrast,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::MatchTheme => "match-theme",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::HighContrast => "high-contrast",
        }
    }

    pub fn resolve(self, theme: ThemePreference, system: Option<ResolvedTheme>) -> ResolvedTheme {
        match self {
            Self::MatchTheme => theme.resolve(system),
            Self::Dark => ResolvedTheme::Dark,
            Self::Light => ResolvedTheme::Light,
            Self::HighContrast => ResolvedTheme::HighContrast,
        }
    }
}

impl FromStr for SyntaxTheme {
    type Err = SettingsPanelError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "match-theme" => Ok(Self::MatchTheme),
            "dark" => Ok(Self::Dark),
            "light" => Ok(Self::Light),
            "high-contrast" => Ok(Self::HighContrast),
            _ => Err(SettingsPanelError::Invalid(format!(
                "unknown syntax colour theme: {value}"
            ))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotepadSettings {
    pub font_family: String,
    pub font_size: i64,
    pub wrap: bool,
    pub wrap_columns: usize,
    pub theme: ThemePreference,
    pub syntax: SyntaxTheme,
}

impl Default for NotepadSettings {
    fn default() -> Self {
        Self {
            font_family: "Consolas".to_string(),
            font_size: 14,
            wrap: false,
            wrap_columns: 100,
            theme: ThemePreference::System,
            syntax: SyntaxTheme::MatchTheme,
        }
    }
}

impl NotepadSettings {
    pub fn ui_theme(&self, system: Option<ResolvedTheme>) -> Theme {
        Theme::by_name(self.theme.resolve(system).as_str())
    }

    pub fn syntax_theme(&self, system: Option<ResolvedTheme>) -> Theme {
        Theme::by_name(self.syntax.resolve(self.theme, system).as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Font,
    Wrap,
    Theme,
    SyntaxColours,
}

impl SettingsTab {
    pub const ALL: [Self; 4] = [Self::Font, Self::Wrap, Self::Theme, Self::SyntaxColours];

    pub fn title(self) -> &'static str {
        match self {
            Self::Font => "Font",
            Self::Wrap => "Wrap",
            Self::Theme => "Theme",
            Self::SyntaxColours => "Syntax colours",
        }
    }
}

pub struct NotepadSettingsProvider;

impl SettingsProvider for NotepadSettingsProvider {
    fn settings(&self) -> Vec<SettingSchema> {
        vec![
            SettingSchema::new(
                FONT_FAMILY,
                SettingValue::from("Consolas"),
                SettingRule::String {
                    max_length: Some(64),
                },
            )
            .expect("font family schema"),
            SettingSchema::new(
                FONT_SIZE,
                SettingValue::Integer(14),
                SettingRule::Integer {
                    min: Some(8),
                    max: Some(72),
                },
            )
            .expect("font size schema"),
            SettingSchema::new(
                WRAP_ENABLED,
                SettingValue::Bool(false),
                SettingRule::Boolean,
            )
            .expect("wrap schema"),
            SettingSchema::new(
                WRAP_COLUMNS,
                SettingValue::Integer(100),
                SettingRule::Integer {
                    min: Some(20),
                    max: Some(500),
                },
            )
            .expect("wrap columns schema"),
            SettingSchema::new(
                SYNTAX_THEME,
                SettingValue::from(SyntaxTheme::MatchTheme.as_str()),
                SettingRule::Choice {
                    options: SyntaxTheme::ALL
                        .iter()
                        .map(|theme| theme.as_str().to_string())
                        .collect(),
                },
            )
            .expect("syntax theme schema"),
        ]
    }
}

type Store = SettingsStore<PerUserConfigBackend, MemoryPersistence>;

pub struct SettingsPanel {
    store: Store,
    values: NotepadSettings,
    active_tab: SettingsTab,
}

impl SettingsPanel {
    pub fn open_default() -> Result<Self, SettingsPanelError> {
        Self::open(PerUserConfigBackend::default_path()?)
    }

    pub fn open(path: impl Into<PathBuf>) -> Result<Self, SettingsPanelError> {
        let provider = NotepadSettingsProvider;
        let mut registry = Registry::new();
        registry.register_provider(&ThemeSettingsProvider)?;
        registry.register_provider(&provider)?;
        let mut backend = PerUserConfigBackend::new(path);
        backend.register_provider(&provider)?;
        let mut store = SettingsStore::open(registry, backend, MemoryPersistence::new())?;
        let values = read_values(&mut store)?;
        Ok(Self {
            store,
            values,
            active_tab: SettingsTab::Font,
        })
    }

    pub fn values(&self) -> &NotepadSettings {
        &self.values
    }

    pub fn config_path(&self) -> &Path {
        self.store.backend().path()
    }

    pub fn active_tab(&self) -> SettingsTab {
        self.active_tab
    }

    pub fn select_tab(&mut self, tab: SettingsTab) {
        self.active_tab = tab;
    }

    pub fn apply_current(&self, app: &mut App) {
        app.set_wrap_defaults(self.values.wrap, self.values.wrap_columns);
    }

    pub fn set_values(
        &mut self,
        app: &mut App,
        mut candidate: NotepadSettings,
    ) -> Result<(), SettingsPanelError> {
        candidate.font_family = candidate.font_family.trim().to_string();
        if candidate.font_family.is_empty() {
            return Err(SettingsPanelError::Invalid(
                "font family must not be empty".to_string(),
            ));
        }
        let wrap_columns = i64::try_from(candidate.wrap_columns)
            .map_err(|_| SettingsPanelError::Invalid("wrap columns are too large".to_string()))?;
        let values = [
            (
                FONT_FAMILY,
                SettingValue::String(candidate.font_family.clone()),
            ),
            (FONT_SIZE, SettingValue::Integer(candidate.font_size)),
            (WRAP_ENABLED, SettingValue::Bool(candidate.wrap)),
            (WRAP_COLUMNS, SettingValue::Integer(wrap_columns)),
            (THEME_SETTING, SettingValue::from(candidate.theme.as_str())),
            (SYNTAX_THEME, SettingValue::from(candidate.syntax.as_str())),
        ];
        for (key, value) in &values {
            let schema =
                self.store.registry().schema(key).ok_or_else(|| {
                    SettingsPanelError::Invalid(format!("unknown setting: {key}"))
                })?;
            schema
                .validate(value)
                .map_err(|error| SettingsPanelError::Invalid(error.to_string()))?;
        }
        for (key, value) in values {
            self.store.set(key, value, Consent::NotGranted)?;
        }
        self.values = read_values(&mut self.store)?;
        self.apply_current(app);
        Ok(())
    }
}

fn read_values(store: &mut Store) -> Result<NotepadSettings, SettingsPanelError> {
    let font_family = read_string(store, FONT_FAMILY)?;
    let font_size = read_integer(store, FONT_SIZE)?;
    let wrap = store
        .get(WRAP_ENABLED)?
        .as_bool()
        .ok_or_else(|| SettingsPanelError::Invalid("wrap enabled is not a boolean".to_string()))?;
    let wrap_columns = usize::try_from(read_integer(store, WRAP_COLUMNS)?)
        .map_err(|_| SettingsPanelError::Invalid("wrap columns are negative".to_string()))?;
    let theme = ThemePreference::from_str(&read_string(store, THEME_SETTING)?)
        .map_err(|error| SettingsPanelError::Invalid(error.to_string()))?;
    let syntax = SyntaxTheme::from_str(&read_string(store, SYNTAX_THEME)?)?;
    Ok(NotepadSettings {
        font_family,
        font_size,
        wrap,
        wrap_columns,
        theme,
        syntax,
    })
}

fn read_string(store: &mut Store, key: &str) -> Result<String, SettingsPanelError> {
    store
        .get(key)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| SettingsPanelError::Invalid(format!("{key} is not a string")))
}

fn read_integer(store: &mut Store, key: &str) -> Result<i64, SettingsPanelError> {
    store
        .get(key)?
        .as_integer()
        .ok_or_else(|| SettingsPanelError::Invalid(format!("{key} is not an integer")))
}
