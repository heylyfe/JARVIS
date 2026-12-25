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

/// The values in the shared settings file. `None` when it is not readable as
/// one, so a half-written or broken file never looks like a change.
pub fn read_values(path: &Path) -> Option<Values> {
    #[derive(Deserialize)]
    struct File {
        values: Values,
    }
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<File>(&bytes)
            .ok()
            .map(|file| file.values),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Values::new()),
        Err(_) => None,
    }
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
    fn a_settings_change_names_its_keys_and_a_broken_file_is_no_change() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("config.json");
        let nothing = read_values(&path).unwrap();
        assert!(nothing.is_empty());

        let save = |values| {
            let file = json!({"version": 2, "values": values});
            std::fs::write(&path, file.to_string()).unwrap();
            read_values(&path).unwrap()
        };
        let first = save(json!({"a": 1, "b": "x", "c": true}));
        assert_eq!(changed_keys(&nothing, &first), ["a", "b", "c"]);
        let second = save(json!({"a": 1, "b": "y", "d": []}));
        assert_eq!(changed_keys(&first, &second), ["b", "c", "d"]);
        assert!(changed_keys(&second, &second).is_empty());

        std::fs::write(&path, r#"{"version": 2, "val"#).unwrap();
        assert_eq!(read_values(&path), None);
    }
}
