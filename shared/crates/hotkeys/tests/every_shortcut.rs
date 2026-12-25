//! A shortcut that is not in the list cannot be changed in Settings. These
//! fail when an app gets one of its own.

use hotkeys::{Keys, Saved, Shortcut};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Files that ask Windows for keys themselves, and why that is right.
const ALLOWED: &[(&str, &str)] = &[
    (
        "jarvis/apps/jarvis-host/src/hotkey.rs",
        "its keys come from the settings file it was started with",
    ),
    (
        "shared/apps/workspaces/src/windows.rs",
        "setups, whose keys are chosen in Workspaces",
    ),
];

/// Shortcuts whose apps are in the full LyfeOS tree, not in this repository.
/// Jarvis and Automation live here and are still checked below.
const OUTSIDE_THIS_REPO: &[Shortcut] = &[
    Shortcut::Search,
    Shortcut::Launcher,
    Shortcut::ControlCentre,
    Shortcut::Clipboard,
    Shortcut::Terminal,
    Shortcut::Park,
    Shortcut::Parked,
    Shortcut::Screenshot,
    Shortcut::CopyText,
    Shortcut::LastScreenshot,
    Shortcut::PinScreenshot,
    Shortcut::PickColour,
    Shortcut::ScreenshotToNotepad,
    Shortcut::PasteNext,
    Shortcut::Dictation,
    Shortcut::QuickNote,
    Shortcut::CopyResult,
    Shortcut::PlayMacro,
];

const WAYS: &[&str] = &[
    "RegisterHotKey(",
    "::take_keys(",
    "GlobalHotKeyManager",
    "globalShortcut.",
];

fn sources(folder: &Path, found: &mut Vec<(String, String)>, root: &Path) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if !["target", "node_modules", "tests"].contains(&&*name) && !name.starts_with('.') {
                sources(&path, found, root);
            }
        } else if ["rs", "cpp", "h", "js", "ts", "tsx", "patch"]
            .iter()
            .any(|end| path.extension().is_some_and(|own| own == *end))
        {
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            let own = path.strip_prefix(root).unwrap();
            found.push((own.to_string_lossy().replace('\\', "/"), text));
        }
    }
}

fn all_sources() -> Vec<(String, String)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut found = Vec::new();
    for folder in [
        "jarvis/apps",
        "jarvis/services",
        "echo/apps",
        "shared/apps",
        "shared/crates",
    ] {
        let path = root.join(folder);
        if path.is_dir() {
            sources(&path, &mut found, &root);
        }
    }
    // This crate is the list itself; it is the one place allowed to call Windows.
    found.retain(|(file, _)| !file.starts_with("shared/crates/hotkeys/"));
    found
}

#[test]
fn every_app_takes_its_shortcuts_from_the_list() {
    let mut used = HashSet::new();
    for (file, text) in all_sources() {
        let calls = text.lines().any(|line| {
            let line = line.replace("UnregisterHotKey", "");
            WAYS.iter().any(|way| line.contains(way))
        });
        if calls {
            let known = ALLOWED.iter().find(|(known, _)| *known == file);
            assert!(
                known.is_some(),
                "{file} takes a shortcut by itself. Add it to `Shortcut` and use \
                 `hotkeys::windows::take`, so that Settings can change it."
            );
            used.insert(file);
        }
    }
    for (file, _) in ALLOWED {
        assert!(used.contains(*file), "{file} no longer needs its exception");
    }
}

#[test]
fn every_listed_shortcut_belongs_to_an_app() {
    let sources = all_sources();
    for shortcut in Shortcut::ALL {
        if OUTSIDE_THIS_REPO.contains(&shortcut) {
            continue;
        }
        let name = format!("Shortcut::{shortcut:?}");
        let used = sources.iter().any(|(file, text)| {
            let ends = |rest: &str| !rest.starts_with(|c: char| c.is_alphanumeric());
            !file.starts_with("shared/apps/settings/")
                && !file.starts_with("jarvis/apps/jarvis-settings/")
                && text.split(&name).skip(1).any(ends)
        });
        assert!(used, "no app takes {name}");
    }
}

#[test]
fn defaults_are_good_keys_that_differ() {
    let (mut keys, mut names) = (HashSet::new(), HashSet::new());
    for shortcut in Shortcut::ALL {
        let about = shortcut.about();
        let default = shortcut.default_keys();
        assert_eq!(shortcut.check(default), Ok(()), "{shortcut:?}");
        assert_eq!(default.to_string(), about.keys);
        assert!(keys.insert(about.keys), "{} twice", about.keys);
        assert!(names.insert(about.name), "{} twice", about.name);
        assert_eq!(Shortcut::of(about.key), Some(shortcut));
    }
}

#[test]
fn keys_are_read_shown_and_refused() {
    let read = |text: &str| Keys::parse(text).unwrap();
    assert_eq!(read("shift + control+f24").to_string(), "Ctrl+Shift+F24");
    assert_eq!(read("Ctrl+Alt+ArrowLeft"), read("ctrl+alt+left"));
    assert_eq!(read("Win+j").to_string(), "Win+J");
    for bad in [
        "", "Ctrl", "Ctrl+A+B", "Ctrl+F25", "Ctrl+F0", "Ctrl+é", "Ctrl++",
    ] {
        assert!(Keys::parse(bad).is_err(), "{bad}");
    }
    for good in [
        "PrintScreen",
        "F13",
        "Alt+Space",
        "Ctrl+Shift+F5",
        "Ctrl+Space",
    ] {
        assert_eq!(read(good).check(), Ok(()), "{good}");
    }
    for bad in [
        "A",
        "Shift+A",
        "F5",
        "Ctrl+C",
        "Ctrl+Shift+T",
        "Alt+Tab",
        "Alt+F4",
        "Ctrl+Alt+Delete",
        "Win+J",
        "Alt+PrintScreen",
        "Ctrl+Esc",
    ] {
        assert!(read(bad).check().is_err(), "{bad}");
    }
    assert!(Shortcut::Jarvis.check(read("Alt+F6")).is_err());
    assert!(Shortcut::Dictation.check(read("Ctrl+Alt+Enter")).is_err());
}

#[test]
fn a_choice_wins_over_the_old_places_and_nonsense_counts_as_none() {
    let folder = std::env::temp_dir().join(format!("hotkeys-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = |name: &str, text: &str| {
        let path = folder.join(name);
        std::fs::write(&path, text).unwrap();
        path
    };
    let launcher = file("launcher.json", r#"{"hotkey":"Ctrl+Shift+F6"}"#);
    let search = file("search.txt", "# hotkey=Alt+F1\nhotkey = Ctrl+Alt+F\n");
    let shared = file(
        "config.json",
        r#"{"version":2,"values":{
            "hotkeys.launcher":{"type":"string","value":"Ctrl+Alt+L"},
            "hotkeys.park":{"type":"string","value":"nonsense"},
            "hotkeys.windows_key":{"type":"string","value":"search"}}}"#,
    );
    let shown = |saved: &Saved, it| saved.keys(it).to_string();

    let old = Saved::read(Path::new("none"), &launcher, &search);
    assert_eq!(shown(&old, Shortcut::Launcher), "Ctrl+Shift+F6");
    assert_eq!(shown(&old, Shortcut::Search), "Ctrl+Alt+F");
    assert_eq!(old.windows_key(), None);

    let new = Saved::read(&shared, &launcher, &search);
    assert_eq!(shown(&new, Shortcut::Launcher), "Ctrl+Alt+L");
    assert_eq!(shown(&new, Shortcut::Park), "Ctrl+Alt+Down");
    assert_eq!(new.windows_key(), Some(Shortcut::Search));
    let taken = Keys::parse("Ctrl+Alt+L").unwrap();
    assert_eq!(new.clash(Shortcut::Park, taken), Some(Shortcut::Launcher));
    assert_eq!(new.clash(Shortcut::Launcher, taken), None);
    std::fs::remove_dir_all(folder).unwrap();
}
