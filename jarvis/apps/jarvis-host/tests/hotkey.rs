use jarvis_host::load_host_settings;
use std::fs;
use std::path::Path;

/// Writes the Jarvis settings file. LyfeOS keys kept in `legacy_lyfeos` are
/// the only place old values live; the LyfeOS file itself is never touched.
fn write_settings(
    path: &Path,
    hotkey: Option<&str>,
    clipboard: Option<&str>,
    screenshot: Option<&str>,
) {
    let mut values = Vec::new();
    if let Some(hotkey) = hotkey {
        values.push(format!(
            r#""jarvis.host.push_to_talk_hotkey": "{hotkey}""#
        ));
    }
    if let Some(clipboard) = clipboard {
        values.push(format!(r#""clipboard.hotkey": "{clipboard}""#));
    }
    if let Some(screenshot) = screenshot {
        values.push(format!(r#""screenshot.hotkey": "{screenshot}""#));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(
        path,
        format!(
            "{{\n  \"version\": 1,\n  \"legacy_lyfeos\": {{{}}}\n}}\n",
            values.join(",\n")
        ),
    )
    .unwrap();
}

#[test]
fn hotkey_defaults_and_normalizes_without_starting_audio() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Jarvis/settings.json");
    let settings = load_host_settings(Some(path.clone())).unwrap();
    assert_eq!(settings.push_to_talk_hotkey.label(), "Ctrl+Alt+J");
    // An explicit path creates the Jarvis file and imports nothing.
    assert!(path.is_file());
    assert_eq!(settings.jarvis.main_brain, "lfm3-1.7b");

    write_settings(&path, Some("alt+shift+f6"), None, None);
    let settings = load_host_settings(Some(path)).unwrap();
    assert_eq!(settings.push_to_talk_hotkey.label(), "Alt+Shift+F6");
    assert_eq!(settings.push_to_talk_hotkey.virtual_key(), 0x75);
}

#[test]
fn host_reads_echo_flags_and_engine_values_from_the_jarvis_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Jarvis/settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"{
          "version": 1,
          "main_brain": "qwen3-1.7b",
          "bigger_brain": "gemma4-12b",
          "engine": { "port": 9955, "context_tokens": 16384, "threads": 4, "gpu_device": "Vulkan0" },
          "legacy_lyfeos": {
            "jarvis.host.dflash2": true,
            "jarvis.host.engine_updates": false,
            "echo.drive_enabled": true,
            "echo.show_pill": true,
            "echo.voice_drive": true,
            "echo.agents": true
          }
        }"#,
    )
    .unwrap();
    let settings = load_host_settings(Some(path.clone())).unwrap();
    assert!(settings.dflash2);
    assert!(!settings.engine_updates);
    assert!(settings.drive_enabled);
    assert!(settings.voice_drive);
    assert!(settings.agents);
    assert_eq!(settings.jarvis.main_brain, "qwen3-1.7b");
    assert_eq!(settings.jarvis.engine.port, 9955);
    assert_eq!(settings.jarvis.engine.context_tokens, 16384);
    assert_eq!(settings.jarvis_paths.config_file, path);

    // With the pill hidden, hands-on voice drive and agents are off.
    fs::write(
        &path,
        r#"{
          "version": 1,
          "legacy_lyfeos": {
            "echo.drive_enabled": true,
            "echo.show_pill": false,
            "echo.voice_drive": true,
            "echo.agents": true
          }
        }"#,
    )
    .unwrap();
    let settings = load_host_settings(Some(path)).unwrap();
    assert!(settings.drive_enabled);
    assert!(!settings.voice_drive);
    assert!(!settings.agents);
}

#[test]
fn hotkey_conflicts_with_clipboard_and_screenshot_shortcuts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Jarvis/settings.json");
    for (hotkey, clipboard, screenshot, expected) in [
        (
            Some("Ctrl+Alt+J"),
            Some("alt+control+j"),
            None,
            "clipboard.hotkey",
        ),
        (Some("Ctrl+Alt+V"), None, None, "clipboard.hotkey"),
        (
            Some("Ctrl+Alt+J"),
            None,
            Some("ctrl+alt+j"),
            "screenshot.hotkey",
        ),
    ] {
        write_settings(&path, hotkey, clipboard, screenshot);
        let error = load_host_settings(Some(path.clone())).err().unwrap();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn hotkey_conflicts_with_every_other_shortcut() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Jarvis/settings.json");
    write_settings(&path, Some("Ctrl+Alt+Down"), None, None);
    let error = load_host_settings(Some(path)).err().unwrap();
    assert!(error.contains("conflicts with Park this window"), "{error}");
}

#[test]
fn push_to_talk_cannot_take_the_echo_panic_key() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Jarvis/settings.json");
    for label in ["Ctrl+Alt+Shift+E", "shift+ctrl+alt+e"] {
        write_settings(&path, Some(label), None, None);
        let error = load_host_settings(Some(path.clone())).err().unwrap();
        assert!(error.contains("Echo panic key"), "{error}");
        assert!(error.contains("Ctrl+Alt+Shift+E"), "{error}");
    }
}

#[test]
fn invalid_hotkey_fails_before_live_startup() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Jarvis/settings.json");
    write_settings(&path, Some("Ctrl+J"), None, None);
    let error = load_host_settings(Some(path)).err().unwrap();
    assert!(error.contains("at least two modifiers"), "{error}");
}

#[cfg(not(windows))]
#[test]
fn global_registration_is_not_attempted_on_linux() {
    let hotkey = settings::PushToTalkHotkey::parse("Ctrl+Alt+J").unwrap();
    let (sender, _receiver) = std::sync::mpsc::channel();
    // Linux has no global key yet; the host keeps running with a no-op
    // backend and Enter toggles push-to-talk in the console.
    assert!(jarvis_host::platform_hotkey(hotkey, sender).is_ok());
}
