use clipboard_config::{ClipboardConfig, HistoryConfig};
use serde_json::Value;
use settings::{
    clipboard_config_from_values, clipboard_values, effective_reduced_motion,
    normalize_push_to_talk_hotkey, register_providers, theme_background, ChangeKind,
    FilePersistence, PerUserConfigBackend, PushToTalkHotkey, Registry, ResolvedTheme, SettingRule,
    SettingValue, SettingsBackend, SettingsError, SettingsStore, ThemePreference,
    ThemeSettingsProvider, CLIPBOARD_EXCLUDED_APPS, CLIPBOARD_HOTKEY, CLIPBOARD_MAX_AGE_SECONDS,
    CLIPBOARD_MAX_ENTRIES, CLIPBOARD_MAX_ENTRY_BYTES, CLIPBOARD_MAX_TOTAL_BYTES,
    CLIPBOARD_SENSITIVE_FILTER, CONFIG_FILE_VERSION, ECHO_DRIVE_ENABLED, ECHO_SHOW_OUTLINE,
    ECHO_SHOW_PILL, JARVIS_HOST_PUSH_TO_TALK_HOTKEY, JARVIS_PILL_COMPANION, JARVIS_PILL_ENABLED,
    JARVIS_PILL_REDUCED_MOTION, JARVIS_PILL_SHOW_OVER_FULLSCREEN, REDUCED_MOTION_SETTING,
    THEME_SETTING,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_DIRECTORY_ID: AtomicU64 = AtomicU64::new(0);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new(name: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let id = NEXT_DIRECTORY_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "settings-providers-{name}-{}-{nonce}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn config_path(&self) -> PathBuf {
        self.path.join("config.json")
    }

    fn history_path(&self) -> PathBuf {
        self.path.join("history.bin")
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

type TestStore = SettingsStore<PerUserConfigBackend, FilePersistence>;

fn provider_registry() -> Registry {
    let mut registry = Registry::new();
    register_providers(&mut registry).unwrap();
    registry
}

fn open_store(directory: &TestDirectory) -> TestStore {
    SettingsStore::open(
        provider_registry(),
        PerUserConfigBackend::new(directory.config_path()),
        FilePersistence::new(directory.history_path()),
    )
    .unwrap()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn defaults_come_from_design_tokens_and_clipboard_config() {
    let registry = provider_registry();
    assert_eq!(registry.len(), 72);
    assert_eq!(
        registry.schema(ECHO_DRIVE_ENABLED).unwrap().default_value(),
        &SettingValue::Bool(false)
    );
    assert_eq!(
        registry.schema(ECHO_SHOW_OUTLINE).unwrap().default_value(),
        &SettingValue::Bool(true)
    );
    assert_eq!(
        registry.schema(ECHO_SHOW_PILL).unwrap().default_value(),
        &SettingValue::Bool(true)
    );
    assert_eq!(
        registry
            .schema(JARVIS_HOST_PUSH_TO_TALK_HOTKEY)
            .unwrap()
            .default_value(),
        &SettingValue::from("Ctrl+Alt+J")
    );
    let theme = registry.schema(THEME_SETTING).unwrap();
    assert_eq!(theme.default_value(), &SettingValue::from("system"));
    let SettingRule::Choice { options } = theme.rule() else {
        panic!("theme is not a choice");
    };
    assert_eq!(
        options,
        &vec![
            "dark".to_owned(),
            "high-contrast".to_owned(),
            "light".to_owned(),
            "system".to_owned()
        ]
    );
    let token_themes: BTreeSet<String> = ThemeSettingsProvider::token_set()
        .theme_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let provider_themes: BTreeSet<String> = options
        .iter()
        .filter(|theme| theme.as_str() != "system")
        .cloned()
        .collect();
    assert_eq!(provider_themes, token_themes);

    assert_eq!(
        theme_background(ThemePreference::System, None).unwrap(),
        ThemeSettingsProvider::token_set()
            .theme_color("light", "background")
            .unwrap()
    );
    assert_eq!(
        theme_background(ThemePreference::System, Some(ResolvedTheme::Dark)).unwrap(),
        ThemeSettingsProvider::token_set()
            .theme_color("dark", "background")
            .unwrap()
    );
    assert!(effective_reduced_motion(true, false));
    assert!(effective_reduced_motion(false, true));
    assert!(!effective_reduced_motion(false, false));

    let directory = TestDirectory::new("defaults");
    let mut store = open_store(&directory);
    assert_eq!(
        store.get(THEME_SETTING).unwrap(),
        SettingValue::from("system")
    );
    assert_eq!(
        store.get(REDUCED_MOTION_SETTING).unwrap(),
        SettingValue::Bool(false)
    );
    assert_eq!(
        store.get(JARVIS_PILL_ENABLED).unwrap(),
        SettingValue::Bool(true)
    );
    assert_eq!(
        store.get(JARVIS_PILL_COMPANION).unwrap(),
        SettingValue::from("sunset")
    );
    assert_eq!(
        store.get(JARVIS_PILL_SHOW_OVER_FULLSCREEN).unwrap(),
        SettingValue::Bool(false)
    );
    assert_eq!(
        store.get(JARVIS_PILL_REDUCED_MOTION).unwrap(),
        SettingValue::Bool(false)
    );
    assert_eq!(
        store.get(CLIPBOARD_MAX_ENTRIES).unwrap(),
        SettingValue::Integer(100)
    );
    assert_eq!(
        store.get(CLIPBOARD_MAX_AGE_SECONDS).unwrap(),
        SettingValue::Integer(30 * 24 * 60 * 60)
    );
    assert_eq!(
        clipboard_config_from_values(&BTreeMap::new()).unwrap(),
        ClipboardConfig::default()
    );
}

#[test]
fn theme_and_reduced_motion_survive_restart_and_undo() {
    let directory = TestDirectory::new("theme-undo");
    let mut store = open_store(&directory);
    store
        .set(
            THEME_SETTING,
            SettingValue::from("dark"),
            Default::default(),
        )
        .unwrap();
    store
        .set(
            REDUCED_MOTION_SETTING,
            SettingValue::Bool(true),
            Default::default(),
        )
        .unwrap();
    let expected_state = store.state().clone();
    drop(store);

    let mut reopened = open_store(&directory);
    assert_eq!(reopened.state(), &expected_state);
    assert_eq!(
        reopened.get(THEME_SETTING).unwrap(),
        SettingValue::from("dark")
    );
    assert_eq!(
        reopened.get(REDUCED_MOTION_SETTING).unwrap(),
        SettingValue::Bool(true)
    );
    assert_eq!(read_json(&directory.config_path())["version"], 2);

    let motion_undo = reopened.undo_last(Default::default()).unwrap().unwrap();
    assert_eq!(motion_undo.key, REDUCED_MOTION_SETTING);
    assert_eq!(motion_undo.previous_value, SettingValue::Bool(true));
    assert_eq!(motion_undo.actual_value, SettingValue::Bool(false));
    let theme_undo = reopened.undo_last(Default::default()).unwrap().unwrap();
    assert_eq!(theme_undo.key, THEME_SETTING);
    assert_eq!(theme_undo.previous_value, SettingValue::from("dark"));
    assert_eq!(theme_undo.actual_value, SettingValue::from("system"));
    assert!(reopened.undo_last(Default::default()).unwrap().is_none());
    assert_eq!(reopened.history().len(), 4);
    assert_eq!(reopened.history()[2].kind, ChangeKind::Undo);
    assert_eq!(reopened.history()[3].kind, ChangeKind::Undo);
}

#[test]
fn pill_toggles_survive_restart_and_undo() {
    let directory = TestDirectory::new("pill-toggles");
    let mut store = open_store(&directory);
    for (key, value) in [
        (JARVIS_PILL_ENABLED, false),
        (JARVIS_PILL_SHOW_OVER_FULLSCREEN, true),
        (JARVIS_PILL_REDUCED_MOTION, true),
    ] {
        store
            .set(key, SettingValue::Bool(value), Default::default())
            .unwrap();
    }
    drop(store);

    let mut reopened = open_store(&directory);
    for (key, value) in [
        (JARVIS_PILL_ENABLED, false),
        (JARVIS_PILL_SHOW_OVER_FULLSCREEN, true),
        (JARVIS_PILL_REDUCED_MOTION, true),
    ] {
        assert_eq!(reopened.get(key).unwrap(), SettingValue::Bool(value));
    }
    for (key, previous) in [
        (JARVIS_PILL_REDUCED_MOTION, true),
        (JARVIS_PILL_SHOW_OVER_FULLSCREEN, true),
        (JARVIS_PILL_ENABLED, false),
    ] {
        let undo = reopened.undo_last(Default::default()).unwrap().unwrap();
        assert_eq!(undo.key, key);
        assert_eq!(undo.previous_value, SettingValue::Bool(previous));
        assert_eq!(undo.actual_value, SettingValue::Bool(!previous));
    }
    assert!(matches!(
        reopened.set(
            JARVIS_PILL_ENABLED,
            SettingValue::Integer(1),
            Default::default()
        ),
        Err(SettingsError::Validation(_))
    ));
}

#[test]
fn echo_indicator_toggles_survive_restart_and_undo() {
    let directory = TestDirectory::new("echo-indicator-toggles");
    let mut store = open_store(&directory);
    for key in [ECHO_SHOW_OUTLINE, ECHO_SHOW_PILL] {
        store
            .set(key, SettingValue::Bool(false), Default::default())
            .unwrap();
    }
    drop(store);

    let mut reopened = open_store(&directory);
    for key in [ECHO_SHOW_OUTLINE, ECHO_SHOW_PILL] {
        assert_eq!(reopened.get(key).unwrap(), SettingValue::Bool(false));
    }
    for key in [ECHO_SHOW_PILL, ECHO_SHOW_OUTLINE] {
        let undo = reopened.undo_last(Default::default()).unwrap().unwrap();
        assert_eq!(undo.key, key);
        assert_eq!(undo.previous_value, SettingValue::Bool(false));
        assert_eq!(undo.actual_value, SettingValue::Bool(true));
    }
}

#[test]
fn clipboard_values_match_config_and_normalize_on_read_back() {
    let directory = TestDirectory::new("clipboard");
    let mut store = open_store(&directory);
    store
        .set(
            CLIPBOARD_MAX_ENTRIES,
            SettingValue::Integer(250),
            Default::default(),
        )
        .unwrap();
    store
        .set(
            CLIPBOARD_MAX_AGE_SECONDS,
            SettingValue::Integer(0),
            Default::default(),
        )
        .unwrap();
    let hotkey = store
        .set(
            CLIPBOARD_HOTKEY,
            SettingValue::from("alt+control+shift+v"),
            Default::default(),
        )
        .unwrap();
    assert_eq!(hotkey.actual_value, SettingValue::from("Ctrl+Alt+Shift+V"));
    assert!(!hotkey.matches_request);

    let exclusions = store
        .set(
            CLIPBOARD_EXCLUDED_APPS,
            SettingValue::from(vec!["C:\\Tools\\KeePassXC.EXE", "bitwarden", "keepassxc"]),
            Default::default(),
        )
        .unwrap();
    assert_eq!(
        exclusions.actual_value,
        SettingValue::from(vec!["bitwarden", "keepassxc"])
    );
    assert!(!exclusions.matches_request);
    let expected_state = store.state().clone();
    drop(store);

    let mut reopened = open_store(&directory);
    assert_eq!(reopened.state(), &expected_state);
    let config = clipboard_config_from_values(&reopened.state().values).unwrap();
    assert_eq!(config.history.max_entries, 250);
    assert_eq!(config.history.max_age_seconds, None);
    assert_eq!(config.history.max_entry_bytes, 8 * 1024 * 1024);
    assert_eq!(config.history.max_total_bytes, 32 * 1024 * 1024);
    assert!(config.history.sensitive_filter);
    assert_eq!(config.hotkey, "Ctrl+Alt+Shift+V");
    assert_eq!(
        config.history.excluded_apps,
        BTreeSet::from(["bitwarden".to_owned(), "keepassxc".to_owned()])
    );
    let round_trip = clipboard_values(&config).unwrap();
    for (key, value) in round_trip {
        assert_eq!(reopened.get(&key).unwrap(), value, "{key}");
    }

    let exclusion_undo = reopened.undo_last(Default::default()).unwrap().unwrap();
    assert_eq!(
        exclusion_undo.actual_value,
        SettingValue::StringList(HistoryConfig::default().excluded_apps.into_iter().collect())
    );
    let hotkey_undo = reopened.undo_last(Default::default()).unwrap().unwrap();
    assert_eq!(hotkey_undo.actual_value, SettingValue::from("Ctrl+Alt+V"));
    let age_undo = reopened.undo_last(Default::default()).unwrap().unwrap();
    assert_eq!(
        age_undo.actual_value,
        SettingValue::Integer(30 * 24 * 60 * 60)
    );
    let entries_undo = reopened.undo_last(Default::default()).unwrap().unwrap();
    assert_eq!(entries_undo.actual_value, SettingValue::Integer(100));
}

#[test]
fn invalid_values_do_not_change_the_config_or_history() {
    let directory = TestDirectory::new("validation");
    let mut store = open_store(&directory);
    store
        .set(
            THEME_SETTING,
            SettingValue::from("dark"),
            Default::default(),
        )
        .unwrap();
    let original = fs::read(directory.config_path()).unwrap();
    let original_history = store.history().to_vec();

    for (key, value) in [
        (THEME_SETTING, SettingValue::from("blue")),
        (CLIPBOARD_MAX_ENTRIES, SettingValue::Integer(0)),
        (CLIPBOARD_MAX_AGE_SECONDS, SettingValue::Integer(-1)),
        (
            CLIPBOARD_EXCLUDED_APPS,
            SettingValue::from(vec!["bitwarden", "  "]),
        ),
    ] {
        assert!(matches!(
            store.set(key, value, Default::default()),
            Err(SettingsError::Validation(_))
        ));
        assert_eq!(fs::read(directory.config_path()).unwrap(), original);
        assert_eq!(store.history(), original_history);
    }

    for hotkey in ["Win+V", "Ctrl+NotAKey", "Shift+V"] {
        assert!(matches!(
            store.set(
                CLIPBOARD_HOTKEY,
                SettingValue::from(hotkey),
                Default::default()
            ),
            Err(SettingsError::Backend(_))
        ));
        assert_eq!(fs::read(directory.config_path()).unwrap(), original);
        assert_eq!(store.history(), original_history);
    }
}

#[test]
fn backend_rejects_privileged_and_unknown_writes() {
    let directory = TestDirectory::new("backend-policy");
    let path = directory.config_path();
    let mut backend = PerUserConfigBackend::new(&path);
    assert!(backend
        .write(THEME_SETTING, &SettingValue::from("dark"), true,)
        .is_err());
    assert!(!path.exists());
    assert!(backend
        .write("system.unsupported", &SettingValue::Bool(true), false,)
        .is_err());
    assert!(!path.exists());
}

#[test]
fn settings_of_other_apps_survive_in_the_shared_file() {
    let directory = TestDirectory::new("shared-file");
    let path = directory.config_path();
    fs::write(
        &path,
        r#"{"version":2,"values":{"notepad.font.size":{"type":"integer","value":14}}}"#,
    )
    .unwrap();
    let mut first = PerUserConfigBackend::new(&path);
    let mut second = PerUserConfigBackend::new(&path);
    assert_eq!(first.read(THEME_SETTING).unwrap(), None);
    assert_eq!(second.read("notepad.font.size").unwrap(), None);
    second
        .write(REDUCED_MOTION_SETTING, &SettingValue::Bool(true), false)
        .unwrap();
    // `first` loaded before `second` saved; its write must not undo that.
    first
        .write(THEME_SETTING, &SettingValue::from("dark"), false)
        .unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    for key in ["notepad.font.size", REDUCED_MOTION_SETTING, THEME_SETTING] {
        assert!(saved.contains(key), "{key} was lost");
    }
}

#[test]
fn version_one_migrates_to_namespaced_version_two() {
    let directory = TestDirectory::new("migration");
    let path = directory.config_path();
    fs::write(
        &path,
        r#"{
  "version": 1,
  "theme": "high_contrast",
  "reduced_motion": true,
  "clipboard": {
    "max_entries": 42,
    "max_age_seconds": null,
    "hotkey": "alt+control+v",
    "excluded_apps": ["C:\\Tools\\KeePassXC.EXE", "bitwarden"]
  }
}
"#,
    )
    .unwrap();
    let mut store = open_store(&directory);
    assert_eq!(
        store.get(THEME_SETTING).unwrap(),
        SettingValue::from("high-contrast")
    );
    assert_eq!(
        store.get(REDUCED_MOTION_SETTING).unwrap(),
        SettingValue::Bool(true)
    );
    assert_eq!(
        store.get(CLIPBOARD_MAX_ENTRIES).unwrap(),
        SettingValue::Integer(42)
    );
    assert_eq!(
        store.get(CLIPBOARD_MAX_AGE_SECONDS).unwrap(),
        SettingValue::Integer(0)
    );
    assert_eq!(
        store.get(CLIPBOARD_HOTKEY).unwrap(),
        SettingValue::from("Ctrl+Alt+V")
    );
    assert_eq!(
        store.get(CLIPBOARD_EXCLUDED_APPS).unwrap(),
        SettingValue::from(vec!["bitwarden", "keepassxc"])
    );
    assert_eq!(
        store.get(CLIPBOARD_MAX_ENTRY_BYTES).unwrap(),
        SettingValue::Integer(8 * 1024 * 1024)
    );
    assert_eq!(
        store.get(CLIPBOARD_MAX_TOTAL_BYTES).unwrap(),
        SettingValue::Integer(32 * 1024 * 1024)
    );
    assert_eq!(
        store.get(CLIPBOARD_SENSITIVE_FILTER).unwrap(),
        SettingValue::Bool(true)
    );

    let migrated = read_json(&path);
    assert_eq!(migrated["version"], CONFIG_FILE_VERSION);
    assert!(migrated.get("theme").is_none());
    assert!(migrated.get("clipboard").is_none());
    assert_eq!(migrated["values"][THEME_SETTING]["type"], "string");
    assert_eq!(
        migrated["values"][CLIPBOARD_EXCLUDED_APPS]["type"],
        "string_list"
    );
    assert!(store.history().is_empty());
    assert!(store.undo_last(Default::default()).unwrap().is_none());
}

#[test]
fn invalid_or_future_configs_fail_without_rewriting() {
    let directory = TestDirectory::new("invalid-config");
    let path = directory.config_path();
    let future = br#"{"version":99,"values":{}}"#;
    fs::write(&path, future).unwrap();
    let mut store = open_store(&directory);
    assert!(matches!(
        store.get(THEME_SETTING),
        Err(SettingsError::Backend(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), future);

    let invalid_v1 = br#"{
  "version": 1,
  "theme": "dark",
  "reduced_motion": false,
  "clipboard": {
    "max_entries": 0,
    "max_age_seconds": 10,
    "hotkey": "Ctrl+Alt+V",
    "excluded_apps": []
  }
}"#;
    fs::write(&path, invalid_v1).unwrap();
    let mut store = open_store(&directory);
    assert!(matches!(
        store.get(THEME_SETTING),
        Err(SettingsError::Backend(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), invalid_v1);
}

#[test]
fn jarvis_host_hotkey_normalizes_and_rejects_ambiguous_forms() {
    assert_eq!(
        normalize_push_to_talk_hotkey("alt+control+j").unwrap(),
        "Ctrl+Alt+J"
    );
    let hotkey = PushToTalkHotkey::parse("Ctrl+Shift+F12").unwrap();
    assert_eq!(hotkey.label(), "Ctrl+Shift+F12");
    assert_eq!(hotkey.virtual_key(), 0x7B);
    assert!(hotkey.control && hotkey.shift && !hotkey.alt && !hotkey.windows);

    for invalid in [
        "J",
        "Ctrl+J",
        "Shift+J",
        "Ctrl+Alt+",
        "Ctrl+Ctrl+J",
        "Ctrl+Alt+J+K",
        "Ctrl+Alt+NotAKey",
    ] {
        assert!(
            PushToTalkHotkey::parse(invalid).is_err(),
            "accepted invalid hotkey {invalid}"
        );
    }
}

#[test]
fn per_user_backend_normalizes_jarvis_host_hotkey() {
    let directory = TestDirectory::new("jarvis-host-hotkey");
    let path = directory.config_path();
    fs::write(
        &path,
        r#"{
  "version": 2,
  "values": {
    "jarvis.host.push_to_talk_hotkey": { "type": "string", "value": "alt+control+j" }
  }
}"#,
    )
    .unwrap();
    let mut backend = PerUserConfigBackend::new(path);
    assert_eq!(
        backend.read(JARVIS_HOST_PUSH_TO_TALK_HOTKEY).unwrap(),
        Some(SettingValue::from("Ctrl+Alt+J"))
    );
}

#[test]
fn gaming_mode_is_a_choice_and_starts_on_auto() {
    let schema = settings::schema_for_key(settings::GAMING_MODE).unwrap();
    assert_eq!(schema.default_value().as_str(), Some("auto"));
    for good in ["auto", "on", "off"] {
        assert!(schema.validate(&SettingValue::from(good)).is_ok(), "{good}");
    }
    assert!(schema.validate(&SettingValue::from("maybe")).is_err());
}

#[test]
fn there_are_five_performance_modes_and_normal_is_the_first() {
    let schema = settings::schema_for_key(settings::PERFORMANCE_MODE).unwrap();
    assert_eq!(schema.default_value().as_str(), Some("normal"));
    assert_eq!(settings::PERFORMANCE_MODES.len(), 5);
    for (id, ..) in settings::PERFORMANCE_MODES {
        assert!(schema.validate(&SettingValue::from(id)).is_ok(), "{id}");
    }
    assert!(schema.validate(&SettingValue::from("turbo")).is_err());
}
