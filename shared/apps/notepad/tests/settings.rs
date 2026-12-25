use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::settings::{
    NotepadSettings, NotepadSettingsProvider, SettingsPanel, SettingsTab, SyntaxTheme, FONT_FAMILY,
    FONT_SIZE, SYNTAX_THEME, WRAP_COLUMNS,
};
use settings::{ResolvedTheme, SettingValue, SettingsProvider, ThemePreference};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn temporary_directory(name: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "notepad-settings-{name}-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn app(root: &Path) -> App {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(&root.join("a.txt"), b"hello world");
    let mut config = Config::for_data_dir(root.join("data"));
    config.default_vault = root.join("vault");
    App::new(fs, config)
}

#[test]
fn defaults_and_four_tabs_match_the_provider_schemas() {
    let directory = temporary_directory("defaults");
    let panel = SettingsPanel::open(directory.join("config.json")).unwrap();
    assert_eq!(panel.values(), &NotepadSettings::default());
    assert_eq!(panel.active_tab(), SettingsTab::Font);
    assert_eq!(
        SettingsTab::ALL.map(|tab| tab.title()),
        ["Font", "Wrap", "Theme", "Syntax colours"]
    );
    assert_eq!(NotepadSettingsProvider.settings().len(), 5);
    assert!(panel.config_path().ends_with("config.json"));
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn valid_settings_persist_and_apply_to_existing_and_new_tabs() {
    let directory = temporary_directory("persist");
    let config_path = directory.join("config.json");
    let mut app = app(&directory);
    let id = app.open_file(&directory.join("a.txt")).unwrap();
    let mut panel = SettingsPanel::open(&config_path).unwrap();
    let candidate = NotepadSettings {
        font_family: "Cascadia Mono".to_string(),
        font_size: 18,
        wrap: true,
        wrap_columns: 42,
        theme: ThemePreference::Dark,
        syntax: SyntaxTheme::Light,
    };
    panel.set_values(&mut app, candidate.clone()).unwrap();
    assert!(app.tab(id).unwrap().wrap);
    assert_eq!(app.tab(id).unwrap().wrap_width, 42);
    let new_id = app.new_tab();
    assert!(app.tab(new_id).unwrap().wrap);
    assert_eq!(app.tab(new_id).unwrap().wrap_width, 42);
    assert_eq!(panel.values().ui_theme(None).name(), "dark");
    assert_eq!(panel.values().syntax_theme(None).name(), "light");

    let json = std::fs::read_to_string(&config_path).unwrap();
    assert!(json.contains(FONT_FAMILY));
    assert!(json.contains(FONT_SIZE));
    assert!(json.contains(WRAP_COLUMNS));
    assert!(json.contains(SYNTAX_THEME));
    assert!(json.contains("appearance.theme"));
    let reopened = SettingsPanel::open(&config_path).unwrap();
    assert_eq!(reopened.values(), &candidate);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn invalid_candidate_is_rejected_before_any_write() {
    let directory = temporary_directory("invalid");
    let config_path = directory.join("config.json");
    let mut app = app(&directory);
    let mut panel = SettingsPanel::open(&config_path).unwrap();
    let before = std::fs::read(&config_path).unwrap_or_default();
    let candidate = NotepadSettings {
        font_family: "Changed".to_string(),
        font_size: 7,
        ..NotepadSettings::default()
    };
    assert!(panel.set_values(&mut app, candidate).is_err());
    assert_eq!(std::fs::read(&config_path).unwrap_or_default(), before);
    assert_eq!(panel.values().font_family, "Consolas");

    let candidate = NotepadSettings {
        font_family: "   ".to_string(),
        ..NotepadSettings::default()
    };
    assert!(panel.set_values(&mut app, candidate).is_err());
    let candidate = NotepadSettings {
        wrap_columns: 19,
        ..NotepadSettings::default()
    };
    assert!(panel.set_values(&mut app, candidate).is_err());
    assert_eq!(std::fs::read(&config_path).unwrap_or_default(), before);

    let schema = NotepadSettingsProvider
        .settings()
        .into_iter()
        .find(|schema| schema.key() == SYNTAX_THEME)
        .unwrap();
    assert!(schema.validate(&SettingValue::from("neon")).is_err());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn match_theme_uses_the_shared_system_resolution() {
    let settings = NotepadSettings::default();
    assert_eq!(
        settings
            .syntax_theme(Some(ResolvedTheme::HighContrast))
            .name(),
        "high-contrast"
    );
    assert_eq!(settings.ui_theme(None).name(), "light");
}
