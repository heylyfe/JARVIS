//! Several apps save the shared settings and their history at the same time.

use settings::{
    register_providers, Consent, FilePersistence, PerUserConfigBackend, PersistenceStatus,
    Registry, SettingRule, SettingSchema, SettingValue, SettingsBackend, SettingsProvider,
    SettingsStore, REDUCED_MOTION_SETTING, THEME_SETTING,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const APPS: usize = 4;
const EACH: usize = 25;

struct Provider(Vec<SettingSchema>);

impl SettingsProvider for Provider {
    fn settings(&self) -> Vec<SettingSchema> {
        self.0.clone()
    }
}

fn numbers(app: usize) -> Provider {
    let rule = SettingRule::Integer {
        min: None,
        max: None,
    };
    let schema = |n| {
        let key = format!("test.app{app}.value{n}");
        SettingSchema::new(key, SettingValue::Integer(0), rule.clone()).unwrap()
    };
    Provider((1..=EACH).map(schema).collect())
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("settings-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn open(
    file: &Path,
    more: Option<&Provider>,
) -> SettingsStore<PerUserConfigBackend, FilePersistence> {
    let mut registry = Registry::new();
    register_providers(&mut registry).unwrap();
    let mut backend = PerUserConfigBackend::new(file);
    if let Some(provider) = more {
        registry.register_provider(provider).unwrap();
        backend.register_provider(provider).unwrap();
    }
    let history = FilePersistence::new(file.with_file_name("history.bin"));
    SettingsStore::open(registry, backend, history).unwrap()
}

/// Not a test of its own: the other test starts it as another app.
#[test]
fn one_app() {
    let Ok(app) = std::env::var("SETTINGS_TEST_APP") else {
        return;
    };
    let file = PathBuf::from(std::env::var_os("SETTINGS_TEST_FILE").unwrap());
    let app: usize = app.parse().unwrap();
    let mut store = open(&file, Some(&numbers(app)));
    for n in 1..=EACH {
        let key = format!("test.app{app}.value{n}");
        let value = SettingValue::Integer(n as i64);
        let report = store.set(&key, value, Consent::NotGranted).unwrap();
        assert_eq!(report.persistence, PersistenceStatus::Saved);
    }
}

#[test]
fn apps_that_save_at_once_lose_nothing() {
    let folder = folder("together");
    let file = folder.join("config.json");
    let apps: Vec<_> = (0..APPS)
        .map(|app| {
            Command::new(std::env::current_exe().unwrap())
                .args(["one_app", "--exact"])
                .env("SETTINGS_TEST_APP", app.to_string())
                .env("SETTINGS_TEST_FILE", &file)
                .spawn()
                .unwrap()
        })
        .collect();
    for mut app in apps {
        assert!(app.wait().unwrap().success());
    }
    for app in 0..APPS {
        let provider = numbers(app);
        let mut store = open(&file, Some(&provider));
        for n in 1..=EACH {
            let value = store.get(&format!("test.app{app}.value{n}")).unwrap();
            assert_eq!(value, SettingValue::Integer(n as i64), "app {app}");
        }
        assert_eq!(store.history().len(), APPS * EACH);
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_store_that_is_open_for_long_keeps_what_others_did() {
    let folder = folder("long");
    let file = folder.join("config.json");
    let (mut first, mut second) = (open(&file, None), open(&file, None));
    let set = |store: &mut SettingsStore<_, _>, key: &str, value: SettingValue| {
        store.set(key, value, Consent::NotGranted).unwrap();
    };
    set(&mut first, THEME_SETTING, "dark".into());
    set(&mut second, REDUCED_MOTION_SETTING, true.into());
    set(&mut first, THEME_SETTING, "light".into());
    let keys: Vec<_> = open(&file, None)
        .history()
        .iter()
        .map(|change| change.key.clone())
        .collect();
    assert_eq!(keys, [THEME_SETTING, REDUCED_MOTION_SETTING, THEME_SETTING]);
    // Undo means the last change of all, not the last one seen here.
    second.undo_last(Consent::NotGranted).unwrap();
    let theme = open(&file, None).get(THEME_SETTING).unwrap();
    assert_eq!(theme.as_str(), Some("dark"));
    // The first one still remembers "light", but that is not what is saved.
    set(&mut first, THEME_SETTING, "light".into());
    let theme = open(&file, None).get(THEME_SETTING).unwrap();
    assert_eq!(theme.as_str(), Some("light"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_history_with_settings_of_another_app_still_opens() {
    let folder = folder("foreign");
    let file = folder.join("config.json");
    let other = numbers(0);
    let mut store = open(&file, Some(&other));
    let value = SettingValue::Integer(7);
    store
        .set("test.app0.value1", value, Consent::NotGranted)
        .unwrap();
    let mut store = open(&file, None);
    store
        .set(THEME_SETTING, "dark".into(), Consent::NotGranted)
        .unwrap();
    // It cannot undo what it does not know, and does not lose it either.
    assert_eq!(open(&file, Some(&other)).history().len(), 2);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_file_that_stays_locked_is_an_error_and_not_a_lost_change() {
    let folder = folder("locked");
    let file = folder.join("config.json");
    let mut backend = PerUserConfigBackend::new(&file);
    let lock = settings::Lock::of(&file).unwrap();
    let error = backend.write(THEME_SETTING, &"dark".into(), false);
    assert!(error.unwrap_err().to_string().contains("another app"));
    drop(lock);
    backend.write(THEME_SETTING, &"dark".into(), false).unwrap();
    fs::remove_dir_all(folder).unwrap();
}
