use screenshot_config::{CaptureMode, ScreenshotConfig};
use settings::{
    register_providers, screenshot_config_from_values, screenshot_values, PerUserConfigBackend,
    Registry, SettingValue, SettingsBackend, SCREENSHOT_AUTO_SAVE, SCREENSHOT_DEFAULT_MODE,
    SCREENSHOT_HOTKEY, SCREENSHOT_NOTEPAD_VAULT, SCREENSHOT_SAVE_FOLDER,
};
use std::collections::BTreeMap;

#[test]
fn screenshot_provider_registers_and_round_trips_every_setting() {
    let mut registry = Registry::new();
    register_providers(&mut registry).unwrap();
    assert_eq!(registry.len(), 72);
    let config = ScreenshotConfig {
        default_mode: CaptureMode::ActiveWindow,
        auto_save: true,
        sound: false,
        notification: false,
        annotate: true,
        notepad_vault: if cfg!(windows) {
            r"C:\Users\Marie\Documents\LyfeOS Notes".to_owned()
        } else {
            "/tmp/LyfeOS Notes".to_owned()
        },
        save_folder: if cfg!(windows) {
            r"C:\Users\Marie\Pictures\Screenshots".to_owned()
        } else {
            "/tmp/screenshots".to_owned()
        },
        ..Default::default()
    };
    let values = screenshot_values(&config).unwrap();
    assert_eq!(screenshot_config_from_values(&values).unwrap(), config);
}

#[test]
fn missing_values_keep_safe_defaults() {
    let config = screenshot_config_from_values(&BTreeMap::new()).unwrap();
    assert_eq!(config, ScreenshotConfig::default());
}

#[test]
fn per_user_backend_normalizes_hotkey_and_rejects_unsafe_paths() {
    let path = std::env::temp_dir().join(format!(
        "screenshot-settings-{}-config.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let mut backend = PerUserConfigBackend::new(&path);
    backend
        .write(
            SCREENSHOT_HOTKEY,
            &SettingValue::from("control+alt+print screen"),
            false,
        )
        .unwrap();
    assert_eq!(
        backend.read(SCREENSHOT_HOTKEY).unwrap(),
        Some(SettingValue::from("Ctrl+Alt+PrintScreen"))
    );
    assert!(backend
        .write(SCREENSHOT_HOTKEY, &SettingValue::from("Win+L"), false)
        .is_err());
    assert!(backend
        .write(
            SCREENSHOT_SAVE_FOLDER,
            &SettingValue::from("relative/path"),
            false
        )
        .is_err());
    assert!(backend
        .write(
            SCREENSHOT_SAVE_FOLDER,
            &SettingValue::from(r"\\server\share"),
            false
        )
        .is_err());
    assert!(backend
        .write(
            SCREENSHOT_NOTEPAD_VAULT,
            &SettingValue::from("relative/vault"),
            false
        )
        .is_err());
    assert_eq!(
        backend.read(SCREENSHOT_HOTKEY).unwrap(),
        Some(SettingValue::from("Ctrl+Alt+PrintScreen"))
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn typed_values_reject_wrong_modes_and_boolean_types() {
    let mut values = BTreeMap::new();
    values.insert(
        SCREENSHOT_DEFAULT_MODE.to_owned(),
        SettingValue::from("editor"),
    );
    assert!(screenshot_config_from_values(&values).is_err());
    values.insert(
        SCREENSHOT_DEFAULT_MODE.to_owned(),
        SettingValue::from("monitor"),
    );
    values.insert(SCREENSHOT_AUTO_SAVE.to_owned(), SettingValue::from("yes"));
    assert!(screenshot_config_from_values(&values).is_err());
}
