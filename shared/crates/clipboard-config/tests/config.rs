use clipboard_config::{
    default_excluded_apps, normalize_app_name, normalize_hotkey, ClipboardConfig, HistoryConfig,
    DEFAULT_HOTKEY,
};

#[test]
fn defaults_match_clipboard_history_policy() {
    let config = ClipboardConfig::default();
    assert_eq!(config.history.max_entries, 100);
    assert_eq!(config.history.max_entry_bytes, 8 * 1024 * 1024);
    assert_eq!(config.history.max_total_bytes, 32 * 1024 * 1024);
    assert_eq!(config.history.max_age_seconds, Some(30 * 24 * 60 * 60));
    assert!(config.history.sensitive_filter);
    assert_eq!(config.history.excluded_apps, default_excluded_apps());
    assert_eq!(config.hotkey, DEFAULT_HOTKEY);
    config.validate().unwrap();
}

#[test]
fn app_names_use_clipboard_normalization() {
    assert_eq!(
        normalize_app_name(" C:\\Tools\\KeePassXC.EXE "),
        "keepassxc"
    );
    assert_eq!(normalize_app_name("/usr/bin/Bitwarden"), "bitwarden");
    assert!(HistoryConfig {
        excluded_apps: ["  "].iter().map(|app| (*app).to_owned()).collect(),
        ..HistoryConfig::default()
    }
    .validate()
    .is_err());
}

#[test]
fn hotkeys_are_canonical_and_reject_ambiguous_input() {
    assert_eq!(normalize_hotkey("alt+control+v").unwrap(), "Ctrl+Alt+V");
    assert_eq!(normalize_hotkey("Shift+Ctrl+F5").unwrap(), "Ctrl+Shift+F5");
    assert_eq!(
        normalize_hotkey("Ctrl+Alt+Left").unwrap(),
        "Ctrl+Alt+ArrowLeft"
    );
    for invalid in [
        "",
        "V",
        "Shift+V",
        "Win+V",
        "Ctrl+Alt",
        "Ctrl+Alt+V+B",
        "Ctrl+Ctrl+V",
        "Ctrl++V",
        "Ctrl+NotAKey",
    ] {
        assert!(normalize_hotkey(invalid).is_err(), "accepted {invalid}");
    }
}
