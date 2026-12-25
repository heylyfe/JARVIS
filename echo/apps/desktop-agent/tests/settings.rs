use desktop_agent::EchoSettings;
use settings::{
    register_providers, Consent, MemoryPersistence, PerUserConfigBackend, Registry, SettingValue,
    SettingsStore, ECHO_DRIVE_ENABLED, ECHO_SHOW_PILL, ECHO_VOICE_DRIVE,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_PATH: AtomicU64 = AtomicU64::new(1);

fn temp_path() -> PathBuf {
    let id = NEXT_PATH.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "lyfeos-echo-settings-{}-{id}.json",
        std::process::id()
    ))
}

#[test]
fn drive_is_default_off_and_only_changes_through_settings() {
    let path = temp_path();
    let mut registry = Registry::new();
    register_providers(&mut registry).unwrap();
    let mut store = SettingsStore::open(
        registry,
        PerUserConfigBackend::new(&path),
        MemoryPersistence::new(),
    )
    .unwrap();
    assert!(!EchoSettings::load(Some(&path)).unwrap().drive_enabled);
    store
        .set(
            ECHO_DRIVE_ENABLED,
            SettingValue::Bool(true),
            Consent::Granted,
        )
        .unwrap();
    assert!(EchoSettings::load(Some(&path)).unwrap().drive_enabled);
    store
        .set(
            ECHO_DRIVE_ENABLED,
            SettingValue::Bool(false),
            Consent::Granted,
        )
        .unwrap();
    assert!(!EchoSettings::load(Some(&path)).unwrap().drive_enabled);
    let _ = std::fs::remove_file(path);
}

#[test]
fn voice_drive_needs_drive_and_the_pill_that_shows_the_stop_key() {
    let path = temp_path();
    let mut registry = Registry::new();
    register_providers(&mut registry).unwrap();
    let mut store = SettingsStore::open(
        registry,
        PerUserConfigBackend::new(&path),
        MemoryPersistence::new(),
    )
    .unwrap();
    let mut set = |key: &str, on: bool| {
        store
            .set(key, SettingValue::Bool(on), Consent::Granted)
            .unwrap();
        EchoSettings::load(Some(&path)).unwrap().voice_drive
    };
    assert!(!set(ECHO_VOICE_DRIVE, true));
    assert!(set(ECHO_DRIVE_ENABLED, true));
    assert!(!set(ECHO_SHOW_PILL, false));
    assert!(set(ECHO_SHOW_PILL, true));
    assert!(!set(ECHO_DRIVE_ENABLED, false));
    let _ = std::fs::remove_file(path);
}
