use screenshot_config::{validate_save_folder, CaptureMode, Hotkey, Modifiers, ScreenshotConfig};
use std::str::FromStr;

#[test]
fn defaults_are_clipboard_only_and_opt_in() {
    let config = ScreenshotConfig::default();
    config.validate().unwrap();
    assert_eq!(config.hotkey.to_string(), "PrintScreen");
    assert_eq!(config.hotkey.virtual_key(), Some(0x2c));
    assert_eq!(config.default_mode, CaptureMode::Region);
    assert!(!config.auto_save);
    assert!(!config.annotate);
    assert!(config.sound);
    assert!(config.notification);
    assert!(config.save_folder.is_empty());
    assert!(config.notepad_vault.is_empty());
}

#[test]
fn parses_and_normalizes_hotkeys() {
    let hotkey = Hotkey::from_str(" Control + alt + print screen ").unwrap();
    assert_eq!(hotkey.to_string(), "Ctrl+Alt+PrintScreen");
    assert_eq!(hotkey.virtual_key(), Some(0x2c));
    assert!(hotkey.modifiers.contains(Modifiers::CTRL));
    assert!(hotkey.modifiers.contains(Modifiers::ALT));
    assert_eq!(hotkey.key(), "PRINT_SCREEN");
    assert_eq!(
        Modifiers::from_bits(Modifiers::CTRL.bits() | Modifiers::ALT.bits()),
        Modifiers::from_bits(3)
    );
    assert_eq!(
        Hotkey::from_str("Ctrl+Shift+F13").unwrap().virtual_key(),
        Some(0x7c)
    );
}

#[test]
fn rejects_dangerous_reserved_and_conflicting_hotkeys() {
    for value in [
        "Win+L",
        "Win+Shift+S",
        "Ctrl+Alt+Delete",
        "Ctrl+Shift+Esc",
        "Alt+F4",
        "Alt+Tab",
        "Alt+Space",
        "Alt+PrintScreen",
        "Ctrl+Esc",
        "Esc",
        "Shift+S",
        "S",
        "F12",
        "Ctrl+Alt+NotAKey",
    ] {
        assert!(Hotkey::from_str(value).is_err(), "accepted {value}");
    }
}

#[test]
fn allows_deliberate_modified_shortcuts() {
    for value in ["Ctrl+Alt+S", "Ctrl+Shift+F13", "F13", "Ctrl+Alt+Home"] {
        Hotkey::from_str(value).unwrap();
    }
}

#[test]
fn accepts_local_absolute_save_folders() {
    for value in [
        "",
        r"C:\Users\Marie\Pictures\Screenshots",
        "/home/marie/Pictures",
    ] {
        validate_save_folder(value).unwrap();
    }
}

#[test]
fn rejects_unsafe_save_folders() {
    for value in [
        "Pictures/Screenshots",
        r"\\server\share\screenshots",
        r"\\?\C:\screenshots",
        r"C:\screenshots\..\secret",
        r"C:\screenshots\CON",
        r"C:\screenshots\bad.",
        "/tmp/screenshots:stream",
        "/",
    ] {
        assert!(validate_save_folder(value).is_err(), "accepted {value}");
    }
}

#[test]
fn parses_every_default_mode() {
    for (value, mode) in [
        ("region", CaptureMode::Region),
        ("monitor", CaptureMode::Monitor),
        ("active-window", CaptureMode::ActiveWindow),
        ("desktop", CaptureMode::Desktop),
    ] {
        assert_eq!(CaptureMode::from_str(value).unwrap(), mode);
        assert_eq!(mode.as_str(), value);
    }
    assert!(CaptureMode::from_str("window").is_err());
}
