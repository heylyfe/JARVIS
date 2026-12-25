//! Windows-only checks for the first-run paths, the GUI subsystem of
//! `jarvis-settings.exe`, and the hidden browser command.

#![cfg(windows)]

use std::path::PathBuf;

use jarvis_settings::browser::browser_command;
use jarvis_settings::settings::{JarvisSettings, Paths};

#[test]
fn windows_first_run_uses_appdata_with_spaces_and_gui_subsystem() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("Nate Smith");
    let appdata = profile.join("AppData").join("Roaming");
    let local = profile.join("AppData").join("Local");
    std::fs::create_dir_all(&appdata).unwrap();
    std::fs::create_dir_all(&local).unwrap();
    std::env::set_var("APPDATA", &appdata);
    std::env::set_var("LOCALAPPDATA", &local);

    let paths = Paths::default_paths().expect("Windows default paths");
    assert_eq!(
        paths.config_file,
        appdata.join("Jarvis").join("settings.json"),
        "settings must live in %APPDATA%\\Jarvis\\settings.json"
    );
    assert_eq!(
        paths.models_dir,
        local.join("Jarvis").join("models"),
        "models must live in %LOCALAPPDATA%\\Jarvis\\models"
    );
    assert!(paths.config_file.to_string_lossy().contains(' '));
    assert!(!paths.config_file.exists(), "settings file must not exist yet");

    // No settings file: first load creates defaults and offers setup.
    let (settings, status) = JarvisSettings::load(&paths).expect("first load creates settings");
    assert!(status.created, "fresh Windows settings must be marked created");
    assert_eq!(settings.setup.completed, false);
    assert_eq!(settings.echo.enabled, false);
    assert!(paths.config_file.is_file(), "fresh settings were not saved");

    // jarvis-settings.exe must use the Windows GUI subsystem (2), not the
    // console subsystem (3), so a shortcut opens no terminal window.
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_jarvis-settings"));
    let bytes = std::fs::read(&exe).expect("read jarvis-settings.exe");
    assert!(bytes.len() > 0x100);
    assert_eq!(&bytes[0..2], b"MZ");
    let pe = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&bytes[pe..pe + 4], b"PE\0\0");
    let optional_header = pe + 24;
    let subsystem = u16::from_le_bytes(
        bytes[optional_header + 68..optional_header + 70]
            .try_into()
            .unwrap(),
    );
    assert_eq!(
        subsystem, 2,
        "jarvis-settings.exe must use the GUI subsystem so no terminal opens"
    );

    // The browser is opened through a hidden cmd child, never xdg-open.
    let command = browser_command("http://127.0.0.1:5199/");
    assert_eq!(command.get_program(), "cmd");
    let args: Vec<String> = command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        vec!["/C", "start", "", "http://127.0.0.1:5199/"]
    );
}
