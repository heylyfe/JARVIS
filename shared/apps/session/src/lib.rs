//! The per-user session host: one process that hears what Windows and the
//! LyfeOS settings do, tells the other apps, and starts a background app again
//! when it crashes. This file has the messages and the rules; `windows` has the
//! named pipe, the hidden window and the processes.

#[cfg(windows)]
mod front;
mod gaming;
mod hub;
mod performance;
#[cfg(windows)]
mod windows;

pub use gaming::{gaming, Dwell, Gaming, Mode};
pub use hub::{Hub, Next};
pub use performance::{apply_mode, performance, Pc, Performance, Undo};
#[cfg(windows)]
pub use windows::{ask, default_pipe, game_runs, join, listen, look_again, run, watch, Config};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Raised only when an older program could misread a message. New events and
/// new fields do not need it: unknown ones are skipped.
pub const PROTOCOL: u32 = 1;
/// The longest line either side reads.
pub const MAX_LINE: u64 = 16 * 1024;

/// The one line a program sends after it connects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub protocol: u32,
    #[serde(flatten)]
    pub ask: Ask,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum Ask {
    /// Events from now on. With `app`, a Setup id, also start that app again
    /// if this process crashes.
    Watch {
        #[serde(default)]
        app: Option<String>,
    },
    Status,
    Stop,
}

/// The first line back. After [`Ask::Watch`], one [`Event`] per line follows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    Done,
    Status {
        running: Vec<Running>,
        /// The newest last.
        stopped: Vec<Stopped>,
        #[serde(default)]
        gaming: bool,
        #[serde(default)]
        performance: Performance,
    },
    Refused {
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Running {
    pub app: String,
    pub pid: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopped {
    pub app: String,
    pub code: u32,
    /// Whether Session starts it again.
    pub restarting: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Connected, also after Session itself came back. Anything may have
    /// changed before this, so read it again.
    Joined,
    /// The connection ended. Session does not send this; the app's side adds it.
    Left,
    /// Keys in the shared settings file, not their values.
    SettingsChanged {
        keys: Vec<String>,
    },
    DisplayChanged,
    PowerChanged {
        on_battery: bool,
    },
    Suspending,
    Resumed,
    Locked,
    Unlocked,
    /// A game runs, or no longer does. Which one is nobody's business. Comes
    /// right after [`Event::Joined`] when one runs already.
    Gaming {
        on: bool,
    },
    /// The user picked another mode. Comes right after [`Event::Joined`] when
    /// it is not the normal one.
    Performance {
        mode: Performance,
    },
    AppStarted(Running),
    AppStopped(Stopped),
    /// From a newer Session.
    #[serde(other)]
    Unknown,
}

/// Same rule as Setup's component ids, so an id can never be a path.
pub fn valid_app(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The app's current release as Setup installed it, else a build of it next to
/// this program.
pub fn find_app(install_root: &Path, own_folder: &Path, app: &str) -> Option<PathBuf> {
    setup_launcher::resolve(&install_root.join(app))
        .ok()
        .or_else(|| Some(own_folder.join(format!("{app}.exe"))))
        .filter(|exe| exe.is_file())
}

pub type Values = BTreeMap<String, serde_json::Value>;

/// LyfeOS keys Session keeps in the Jarvis file on the one-time import.
/// Same list as the settings screen, which owns the full Jarvis file.
const LEGACY_KEYS: &[&str] = &[
    "echo.engine",
    "echo.model",
    "echo.engine_url",
    "echo.big_engine",
    "echo.big_model",
    "echo.big_url",
    "echo.words",
    "jarvis.host.dflash2",
    "jarvis.host.engine_updates",
    "jarvis.host.push_to_talk_hotkey",
    "appearance.theme",
    "appearance.dark_when",
    "appearance.dark_from",
    "appearance.dark_until",
    "gaming.mode",
    "clipboard.hotkey",
    "screenshot.hotkey",
    "performance.mode",
];

/// The per-user Jarvis settings file: `APPDATA\\Jarvis\\settings.json` on
/// Windows, `$XDG_CONFIG_HOME/jarvis/settings.json` or `~/.config/Jarvis`
/// elsewhere. Same file the settings screen writes.
pub fn jarvis_settings_path() -> Result<PathBuf, String> {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    Ok(base
        .ok_or_else(|| "cannot determine the per-user configuration directory".to_string())?
        .join("Jarvis")
        .join("settings.json"))
}

fn jarvis_models_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share")));
    Ok(base
        .ok_or_else(|| "cannot determine the per-user data directory".to_string())?
        .join("Jarvis")
        .join("models"))
}

fn plain_value(value: &settings::SettingValue) -> serde_json::Value {
    use serde_json::Value;
    use settings::SettingValue;
    match value {
        SettingValue::Bool(value) => Value::Bool(*value),
        SettingValue::Integer(value) => Value::from(*value),
        SettingValue::String(value) => Value::String(value.clone()),
        SettingValue::StringList(values) => {
            Value::Array(values.iter().cloned().map(Value::String).collect())
        }
    }
}

/// Reads the LyfeOS v2 settings file once, read-only, using the LyfeOS
/// `settings` crate validation. A v1 file is skipped.
fn import_legacy_values(path: &Path) -> BTreeMap<String, serde_json::Value> {
    use settings::{PerUserConfigBackend, SettingsBackend};
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    if text.len() > 1024 * 1024 {
        return out;
    }
    let Ok(raw) = serde_json::from_str::<serde_json::Value>(&text) else {
        return out;
    };
    if raw.get("version").and_then(serde_json::Value::as_u64) != Some(2) {
        return out;
    }
    let Some(values) = raw.get("values").and_then(serde_json::Value::as_object) else {
        return out;
    };
    let keys: Vec<String> = values
        .keys()
        .filter(|key| {
            LEGACY_KEYS.contains(&key.as_str())
                || key.starts_with("echo.")
                || key.starts_with("jarvis.")
                || key.starts_with("hotkeys.")
        })
        .cloned()
        .collect();
    let mut backend = PerUserConfigBackend::new(path);
    for key in keys {
        if let Ok(Some(value)) = backend.read(&key) {
            out.insert(key, plain_value(&value));
        }
    }
    out
}

/// Makes the per-user Jarvis settings file if it is missing, with the same
/// one-time read-only LyfeOS import as the settings screen. `true` when it
/// created the file. An existing file is never changed.
pub fn ensure_jarvis_settings(path: &Path) -> Result<bool, String> {
    let legacy = settings::PerUserConfigBackend::default_path().ok();
    ensure_jarvis_settings_at(path, legacy.as_deref())
}

fn ensure_jarvis_settings_at(path: &Path, legacy: Option<&Path>) -> Result<bool, String> {
    if path.exists() {
        return Ok(false);
    }
    let legacy_values = legacy.map(import_legacy_values).unwrap_or_default();
    let models_dir = jarvis_models_dir()?;
    // Keep the old brain choices when they match a catalogue model, the same
    // mapping the settings screen makes on first run.
    let mut main_brain = "lfm3-1.7b";
    let mut bigger_brain = "gemma4-12b";
    if let Some(name) = legacy_values.get("echo.model").and_then(serde_json::Value::as_str) {
        if let Some(id) = catalog_model_for_text(name) {
            main_brain = id;
        }
    }
    if let Some(name) = legacy_values.get("echo.big_model").and_then(serde_json::Value::as_str) {
        if let Some(id) = catalog_model_for_text(name) {
            bigger_brain = id;
        }
    }
    let file = serde_json::json!({
        "version": 1,
        "main_brain": main_brain,
        "bigger_brain": bigger_brain,
        "models_dir": models_dir,
        "legacy_lyfeos": legacy_values,
    });
    let text = serde_json::to_string_pretty(&file).map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|error| format!("cannot write {}: {error}", tmp.display()))?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(true),
        Err(first) => {
            if path.exists() {
                std::fs::remove_file(path)
                    .and_then(|()| std::fs::rename(&tmp, path))
                    .map(|()| true)
                    .map_err(|error| format!("cannot write {}: {error}", path.display()))
            } else {
                let _ = std::fs::remove_file(&tmp);
                Err(format!("cannot write {}: {first}", path.display()))
            }
        }
    }
}

/// The same model keywords the settings catalogue uses for an old model name.
fn catalog_model_for_text(text: &str) -> Option<&'static str> {
    const MODELS: &[(&str, &[&str])] = &[
        ("lfm3-1.7b", &["lfm3", "lfm-3", "lfm+1.7b"]),
        ("gemma4-12b", &["gemma+12b"]),
        ("qwen3-1.7b", &["qwen3+1.7b", "qwen-3-1.7b"]),
        ("granite-4.0-1b", &["granite+1b", "granite-4.0-1b"]),
        ("smollm2-1.7b", &["smollm2"]),
        ("qwen3-0.6b", &["qwen3+0.6b", "qwen-3-0.6b"]),
    ];
    let text = text.to_ascii_lowercase();
    MODELS.iter().find_map(|(id, keywords)| {
        keywords
            .iter()
            .any(|keyword| match keyword.split_once('+') {
                Some((a, b)) => text.contains(a) && text.contains(b),
                None => text.contains(keyword),
            })
            .then_some(*id)
    })
}

/// The values in the Jarvis settings file, in the shape `Performance::of`,
/// `Mode::of` and the evening reader expect: `{"value": ...}` for each key.
/// With no path it uses the per-user Jarvis file (created on first run with
/// the one-time read-only LyfeOS import). `None` when the file is not readable
/// as a Jarvis settings file, so a broken file never looks like a change.
pub fn read_settings(path: Option<&Path>) -> Option<Values> {
    let file = match path {
        Some(path) => path.to_path_buf(),
        None => {
            let file = jarvis_settings_path().ok()?;
            ensure_jarvis_settings(&file).ok()?;
            file
        }
    };
    let text = std::fs::read_to_string(&file).ok()?;
    let raw: serde_json::Value = serde_json::from_str(&text).ok()?;
    let object = raw.as_object()?;
    if object.get("version").and_then(serde_json::Value::as_u64) != Some(1) {
        return None;
    }
    let legacy = object
        .get("legacy_lyfeos")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    Some(
        legacy
            .into_iter()
            .map(|(key, value)| (key, serde_json::json!({ "value": value })))
            .collect(),
    )
}

/// The keys added, removed or given another value.
pub fn changed_keys(before: &Values, after: &Values) -> Vec<String> {
    let mut keys: Vec<String> = before
        .iter()
        .filter(|(key, value)| after.get(*key) != Some(value))
        .map(|(key, _)| key.clone())
        .chain(
            after
                .keys()
                .filter(|key| !before.contains_key(*key))
                .cloned(),
        )
        .collect();
    keys.sort();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_keep_their_wire_form() {
        let request = Request {
            protocol: 1,
            ask: Ask::Watch {
                app: Some("helper".into()),
            },
        };
        let line = r#"{"protocol":1,"ask":"watch","app":"helper"}"#;
        assert_eq!(serde_json::to_string(&request).unwrap(), line);
        assert_eq!(serde_json::from_str::<Request>(line).unwrap(), request);

        let event = Event::AppStopped(Stopped {
            app: "helper".into(),
            code: 7,
            restarting: true,
        });
        let line = r#"{"event":"app_stopped","app":"helper","code":7,"restarting":true}"#;
        assert_eq!(serde_json::to_string(&event).unwrap(), line);
        assert_eq!(serde_json::from_str::<Event>(line).unwrap(), event);
    }

    #[test]
    fn an_older_app_skips_what_a_newer_session_adds() {
        let new = r#"{"event":"moon_phase","phase":3}"#;
        assert_eq!(serde_json::from_str::<Event>(new).unwrap(), Event::Unknown);
        let more = r#"{"event":"locked","by":"timeout"}"#;
        assert_eq!(serde_json::from_str::<Event>(more).unwrap(), Event::Locked);
    }

    #[test]
    fn an_id_is_never_a_path() {
        assert!(valid_app("control-centre"));
        for bad in [
            "", "-a", "Helper", "..", "a/b", "a\\b", "a.exe", "c:", "a b",
        ] {
            assert!(!valid_app(bad), "{bad}");
        }
    }

    #[test]
    fn finds_a_build_beside_this_program() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("nothing");
        assert_eq!(find_app(&missing, folder.path(), "clipboard"), None);
        let exe = folder.path().join("clipboard.exe");
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(find_app(&missing, folder.path(), "clipboard"), Some(exe));
    }

    #[test]
    fn settings_come_from_the_jarvis_file_with_a_read_only_legacy_import() {
        let folder = tempfile::tempdir().unwrap();
        let legacy = folder.path().join("LyfeOS/Settings/config.json");
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        let original = json!({
            "version": 2,
            "values": {
                "performance.mode": {"type": "string", "value": "gaming"},
                "gaming.mode": {"type": "string", "value": "off"},
                "echo.model": {"type": "string", "value": "Qwen3 1.7B"}
            }
        })
        .to_string();
        std::fs::write(&legacy, &original).unwrap();
        let file = folder.path().join("Jarvis/settings.json");

        // First run makes the Jarvis file with the one-time import.
        assert!(ensure_jarvis_settings_at(&file, Some(&legacy)).unwrap());
        let first = read_settings(Some(&file)).unwrap();
        assert_eq!(crate::Performance::of(&first), crate::Performance::Gaming);
        assert_eq!(first["gaming.mode"]["value"], "off");
        assert_eq!(first["performance.mode"]["value"], "gaming");
        // The LyfeOS file is read once and never written.
        assert_eq!(std::fs::read_to_string(&legacy).unwrap(), original);
        // The old brain choice is mapped to the catalogue id, like the screen.
        let created: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(created["main_brain"], "qwen3-1.7b");
        assert_eq!(created["legacy_lyfeos"]["echo.model"], "Qwen3 1.7B");
        // A second ensure keeps the existing Jarvis file.
        assert!(!ensure_jarvis_settings_at(&file, Some(&legacy)).unwrap());

        // A change in the Jarvis file is seen, and names its key.
        let mut raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        raw["legacy_lyfeos"]["performance.mode"] = json!("saver");
        std::fs::write(&file, raw.to_string()).unwrap();
        let second = read_settings(Some(&file)).unwrap();
        assert_eq!(crate::Performance::of(&second), crate::Performance::Saver);
        assert_eq!(changed_keys(&first, &second), ["performance.mode"]);
        assert!(changed_keys(&second, &second).is_empty());

        // A broken or foreign file never looks like a change.
        std::fs::write(&file, r#"{"version": 1, "val"#).unwrap();
        assert_eq!(read_settings(Some(&file)), None);
        std::fs::write(&file, r#"{"version": 2, "values": {}}"#).unwrap();
        assert_eq!(read_settings(Some(&file)), None);
    }
}
