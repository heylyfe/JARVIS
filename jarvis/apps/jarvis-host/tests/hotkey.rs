use jarvis_host::load_host_settings;
use std::fs;
use std::path::Path;

fn write_settings(
    path: &Path,
    hotkey: Option<&str>,
    clipboard: Option<&str>,
    screenshot: Option<&str>,
) {
    let mut values = Vec::new();
    if let Some(hotkey) = hotkey {
        values.push(format!(
            r#""jarvis.host.push_to_talk_hotkey": {{ "type": "string", "value": "{hotkey}" }}"#
        ));
    }
    if let Some(clipboard) = clipboard {
        values.push(format!(
            r#""clipboard.hotkey": {{ "type": "string", "value": "{clipboard}" }}"#
        ));
    }
    if let Some(screenshot) = screenshot {
        values.push(format!(
            r#""screenshot.hotkey": {{ "type": "string", "value": "{screenshot}" }}"#
        ));
    }
    fs::write(
        path,
        format!(
            "{{\n  \"version\": 2,\n  \"values\": {{{}}}\n}}\n",
            values.join(",\n")
        ),
    )
    .unwrap();
}

#[test]
fn hotkey_defaults_and_normalizes_without_starting_audio() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    let settings = load_host_settings(Some(path.clone())).unwrap();
    assert_eq!(settings.push_to_talk_hotkey.label(), "Ctrl+Alt+J");

    write_settings(&path, Some("alt+shift+f6"), None, None);
    let settings = load_host_settings(Some(path)).unwrap();
    assert_eq!(settings.push_to_talk_hotkey.label(), "Alt+Shift+F6");
    assert_eq!(settings.push_to_talk_hotkey.virtual_key(), 0x75);
}

#[test]
fn hotkey_conflicts_with_clipboard_and_screenshot_shortcuts() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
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
    let path = directory.path().join("settings.json");
    write_settings(&path, Some("Ctrl+Alt+Down"), None, None);
    let error = load_host_settings(Some(path)).err().unwrap();
    assert!(error.contains("conflicts with Park this window"), "{error}");
}

#[test]
fn invalid_hotkey_fails_before_live_startup() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    write_settings(&path, Some("Ctrl+J"), None, None);
    let error = load_host_settings(Some(path)).err().unwrap();
    assert!(error.contains("at least two modifiers"), "{error}");
}

#[cfg(not(windows))]
#[test]
fn global_registration_is_not_attempted_on_linux() {
    let hotkey = settings::PushToTalkHotkey::parse("Ctrl+Alt+J").unwrap();
    let (sender, _receiver) = std::sync::mpsc::channel();
    let error = jarvis_host::platform_hotkey(hotkey, sender).err().unwrap();
    assert!(error.contains("requires Windows"), "{error}");
}
