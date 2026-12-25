//! Locking the PC, putting it to sleep and the performance modes by voice.
#![allow(unsafe_code)]

use crate::quick_answers::asked;
use jarvis_settings::backend::JarvisBackend;
use lyfe_voice::contract::Language::{self, English, French};
use settings::{SettingValue, SettingsBackend, PERFORMANCE_MODE, PERFORMANCE_MODES};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Lock,
    Sleep,
    Mode(&'static str),
    WhichMode,
}

/// Only what names the PC: "go to sleep" may be said to JARVIS.
#[rustfmt::skip]
const PHRASES: &[(Ask, Language, &[&str])] = &[
    (Ask::Lock, English, &[
        "lock the pc", "lock my pc", "lock pc", "lock the computer", "lock my computer",
        "lock the screen", "lock my screen", "lock windows",
    ]),
    (Ask::Lock, French, &[
        "verrouille le pc", "verrouille mon pc", "verrouille l'ordinateur", "verrouille l'écran",
        "verrouille la session",
    ]),
    (Ask::Sleep, English, &[
        "put the pc to sleep", "put my pc to sleep", "put the computer to sleep",
        "put my computer to sleep", "sleep the pc", "sleep the computer",
    ]),
    (Ask::Sleep, French, &[
        "mets le pc en veille", "mets mon pc en veille", "mets l'ordinateur en veille",
        "mets l'ordi en veille",
    ]),
    (Ask::WhichMode, English, &[
        "which mode am i in", "what mode am i in", "which mode is on", "what mode is on",
    ]),
    (Ask::WhichMode, French, &["quel mode est activé", "je suis en quel mode", "on est en quel mode"]),
];

const MODES: &[(&str, &[&str], &[&str])] = &[
    ("normal", &["normal"], &["normal"]),
    ("gaming", &["gaming", "game"], &["jeu", "gaming"]),
    (
        "saver",
        &["saver", "power saver", "saving", "power saving"],
        &["économie", "économie d'énergie", "éco"],
    ),
    ("minimal", &["minimal"], &["minimal"]),
    ("ai", &["ai", "a.i"], &["ia", "i.a"]),
];

fn parse(text: &str) -> Option<(Ask, Language)> {
    let said = asked(text);
    if let Some((ask, language, _)) = PHRASES
        .iter()
        .find(|(_, _, phrases)| phrases.contains(&said.as_str()))
    {
        return Some((*ask, *language));
    }
    let after = |starts: &[&str]| {
        let rest = starts.iter().find_map(|start| said.strip_prefix(start));
        rest.unwrap_or(&said).to_string()
    };
    // "Turn off gaming mode" goes back to Normal.
    if let Some(mode) = ["turn off ", "leave ", "exit ", "stop "]
        .iter()
        .find_map(|start| said.strip_prefix(start))
    {
        let known = mode
            .strip_suffix(" mode")
            .and_then(|name| mode_named(name, English));
        return known.map(|_| (Ask::Mode("normal"), English));
    }
    if let Some(mode) = ["quitte le mode ", "désactive le mode ", "arrête le mode "]
        .iter()
        .find_map(|start| said.strip_prefix(start))
    {
        return mode_named(mode, French).map(|_| (Ask::Mode("normal"), French));
    }
    let english = after(&[
        "turn on ",
        "switch to ",
        "go to ",
        "go back to ",
        "back to ",
        "set ",
        "start ",
        "use ",
        "activate ",
    ]);
    let english = english.strip_suffix(" on").unwrap_or(&english);
    if let Some(mode) = english
        .strip_suffix(" mode")
        .and_then(|name| mode_named(name, English))
    {
        return Some((Ask::Mode(mode), English));
    }
    let french = after(&[
        "passe en ",
        "active le ",
        "mets le ",
        "mets-toi en ",
        "reviens en ",
        "repasse en ",
    ]);
    let mode = mode_named(french.strip_prefix("mode ")?, French)?;
    Some((Ask::Mode(mode), French))
}

fn mode_named(name: &str, language: Language) -> Option<&'static str> {
    MODES
        .iter()
        .find(|(_, english, french)| {
            if language == French { french } else { english }.contains(&name)
        })
        .map(|(mode, ..)| *mode)
}

pub(crate) fn sorry(error: &str, language: Language) -> String {
    eprintln!("jarvis-host: a spoken command failed: {error}");
    match language {
        French => "Désolé, ça n'a pas marché.".into(),
        _ => "Sorry, that didn't work.".into(),
    }
}

pub(crate) fn answer(text: &str) -> Option<(String, Language)> {
    let (ask, language) = parse(text)?;
    let done = match ask {
        Ask::Lock => lock().map(|()| ("Locked.".to_string(), "C'est verrouillé.".to_string())),
        Ask::Sleep => sleep_soon().map(|()| {
            (
                "The PC goes to sleep in 5 seconds.".into(),
                "Le PC se met en veille dans 5 secondes.".into(),
            )
        }),
        Ask::Mode(_) | Ask::WhichMode => JarvisBackend::load(None)
            .and_then(|(mut backend, _status)| {
                mode(ask, &mut backend, session_core::gaming().is_some())
            }),
    };
    let said = match (done, language) {
        (Ok((_, french)), French) => french,
        (Ok((english, _)), _) => english,
        (Err(error), language) => sorry(&error, language),
    };
    Some((said, language))
}

/// Saves the setting in the Jarvis settings file, or reads it. In English and French.
fn mode(
    ask: Ask,
    backend: &mut JarvisBackend,
    session_runs: bool,
) -> Result<(String, String), String> {
    let mode = match ask {
        Ask::Mode(mode) => {
            backend
                .write(PERFORMANCE_MODE, &SettingValue::from(mode), false)
                .map_err(|error| error.to_string())?;
            mode.to_string()
        }
        _ => match backend
            .read(PERFORMANCE_MODE)
            .map_err(|error| error.to_string())?
        {
            Some(SettingValue::String(mode)) => mode,
            _ => "normal".into(),
        },
    };
    let name = PERFORMANCE_MODES
        .iter()
        .find(|(id, ..)| *id == mode)
        .map_or(mode.as_str(), |(_, name, _)| *name);
    if mode != "normal" && !session_runs {
        return Ok((
            format!("{name} mode is chosen, but Session has to run for it. Open Control Centre to start it."),
            format!("Le mode {name} est choisi, mais il lui faut Session. Ouvrez Control Centre pour la lancer."),
        ));
    }
    Ok((
        format!("{name} mode is on."),
        format!("Le mode {name} est activé."),
    ))
}

#[cfg(windows)]
fn lock() -> Result<(), String> {
    unsafe { windows::Win32::System::Shutdown::LockWorkStation() }
        .map_err(|error| error.to_string())
}

/// Later, so that JARVIS can still say it.
#[cfg(windows)]
fn sleep_soon() -> Result<(), String> {
    std::thread::Builder::new()
        .name("sleep".into())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(5));
            // Sleep, not hibernate, and timers of Windows may still wake it.
            if unsafe { windows::Win32::System::Power::SetSuspendState(0, 0, 0) } == 0 {
                eprintln!(
                    "jarvis-host: Windows did not go to sleep: {}",
                    std::io::Error::last_os_error()
                );
            }
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn lock() -> Result<(), String> {
    Err("locking needs Windows".into())
}

#[cfg(not(windows))]
fn sleep_soon() -> Result<(), String> {
    Err("sleep needs Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_told_apart_from_talk() {
        for (text, ask) in [
            ("Lock my PC.", Ask::Lock),
            ("Mets le PC en veille", Ask::Sleep),
            ("Gaming mode", Ask::Mode("gaming")),
            ("Turn on power saver mode, please.", Ask::Mode("saver")),
            ("switch to AI mode", Ask::Mode("ai")),
            ("turn off gaming mode", Ask::Mode("normal")),
            ("back to normal mode", Ask::Mode("normal")),
            ("Passe en mode jeu", Ask::Mode("gaming")),
            ("quitte le mode jeu", Ask::Mode("normal")),
            ("which mode am I in?", Ask::WhichMode),
        ] {
            assert_eq!(parse(text).map(|(ask, _)| ask), Some(ask), "{text}");
        }
        for text in [
            "go to sleep",
            "dark mode",
            "turn off dark mode",
            "sleep",
            "lock",
            "mode sombre",
            "game",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_mode_is_saved_in_the_jarvis_settings_file() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("Jarvis/settings.json");
        let (mut backend, status) = JarvisBackend::load(Some(&path)).unwrap();
        assert!(status.created);
        let said = mode(Ask::Mode("saver"), &mut backend, true).unwrap();
        assert_eq!(said.0, "Saver mode is on.");
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["legacy_lyfeos"][PERFORMANCE_MODE], "saver");
        let (mut again, _) = JarvisBackend::load(Some(&path)).unwrap();
        assert_eq!(
            mode(Ask::WhichMode, &mut again, true).unwrap().1,
            "Le mode Saver est activé."
        );
        let waits = mode(Ask::Mode("ai"), &mut again, false).unwrap();
        assert!(waits.0.contains("Session has to run"), "{}", waits.0);
        for (id, ..) in PERFORMANCE_MODES {
            assert!(MODES.iter().any(|(mode, ..)| *mode == id), "{id}");
        }
    }
}
