use desktop_agent::{EchoSettings, Engine, PlannerConfig, PlannerKind};
use jarvis_settings::settings::{JarvisSettings, Paths};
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

fn fake_gguf() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"GGUF");
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&2u64.to_le_bytes());
    bytes.extend_from_slice(&1u64.to_le_bytes());
    bytes.resize(1024 + 2 * 32, 0x11);
    bytes
}

fn temp_jarvis_dir() -> PathBuf {
    let id = NEXT_PATH.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "jarvis-echo-settings-{}-{id}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_jarvis_settings(dir: &std::path::Path, change: impl FnOnce(&mut JarvisSettings)) -> PathBuf {
    let config = dir.join("Jarvis/settings.json");
    let models = dir.join("Jarvis/models");
    std::fs::create_dir_all(&models).unwrap();
    let mut settings = JarvisSettings::defaults(models.clone());
    settings.engine.port = 9944;
    change(&mut settings);
    let paths = Paths::custom(config.clone(), models, None);
    settings.save(&paths).unwrap();
    config
}

fn write_model(dir: &std::path::Path, name: &str) {
    let models = dir.join("Jarvis/models");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(models.join(name), fake_gguf()).unwrap();
}

#[test]
fn jarvis_settings_are_the_echo_brain_source_with_a_switch_off_by_default() {
    let dir = temp_jarvis_dir();
    let config_path = write_jarvis_settings(&dir, |_| {});
    // Off by default in the Jarvis file.
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    assert_eq!(saved["echo"]["enabled"], false);
    let error = PlannerConfig::default()
        .with_settings(Some(&config_path))
        .unwrap_err();
    assert!(error.contains("Echo is off"), "{error}");
    let error = EchoSettings::load(Some(&config_path)).unwrap_err();
    assert!(error.contains("Echo is off"), "{error}");

    // Switch on, but the model file is missing.
    let config_path = write_jarvis_settings(&dir, |settings| settings.echo.enabled = true);
    let error = PlannerConfig::default()
        .with_settings(Some(&config_path))
        .unwrap_err();
    assert!(error.contains("not found in the Jarvis models folder"), "{error}");

    // LFM 3 is the main brain; it comes from Jarvis's brain choice and port.
    write_model(&dir, "LFM3-1.7B-Q4_K_M.gguf");
    let config = PlannerConfig::default()
        .with_settings(Some(&config_path))
        .unwrap();
    assert_eq!(config.planner, PlannerKind::Local);
    assert_eq!(config.engine, Engine::LlamaCpp);
    assert_eq!(config.llama_url, "http://127.0.0.1:9944");
    assert_eq!(config.llama_model, "LFM 3 1.7B");
    assert!(config.big.is_none(), "the bigger brain has no file yet");
    // On Linux the one switch is for the hands too.
    assert_eq!(EchoSettings::load(Some(&config_path)).unwrap().voice_drive, cfg!(target_os = "linux"));

    // Adding Gemma 4 12B gives Echo the shared bigger brain on the same engine.
    write_model(&dir, "Huihui-gemma-4-12B-it-qat-q4_0-unquantized-abliterated-Q4_K.gguf");
    let config = PlannerConfig::default()
        .with_settings(Some(&config_path))
        .unwrap();
    let big = config.big.as_ref().expect("bigger brain picked up from Jarvis settings");
    assert_eq!(big.engine, Engine::LlamaCpp);
    assert_eq!(big.url, "http://127.0.0.1:9944");
    assert_eq!(big.model, "Gemma 4 12B");

    // Changing the saved brain and engine port changes Echo with no Echo edits.
    let config_path = write_jarvis_settings(&dir, |settings| {
        settings.echo.enabled = true;
        settings.main_brain = "gemma4-12b".to_string();
        settings.bigger_brain = "lfm3-1.7b".to_string();
        settings.engine.port = 9966;
    });
    let config = PlannerConfig::default()
        .with_settings(Some(&config_path))
        .unwrap();
    assert_eq!(config.llama_url, "http://127.0.0.1:9966");
    assert_eq!(config.llama_model, "Gemma 4 12B");
    assert_eq!(config.big.as_ref().unwrap().model, "LFM 3 1.7B");

    // Echo on with no brain picked fails with a clear message.
    let config_path = write_jarvis_settings(&dir, |settings| {
        settings.echo.enabled = true;
        settings.main_brain = String::new();
    });
    let error = PlannerConfig::default()
        .with_settings(Some(&config_path))
        .unwrap_err();
    assert!(error.contains("no main brain is picked"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}
