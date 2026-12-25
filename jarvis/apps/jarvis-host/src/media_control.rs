//! Pause, play and skip in whatever app is playing, through Windows' own media
//! controls. No key is sent, so this needs no safety gate.

use desktop_agent::instant::spoken;
use lyfe_voice::contract::Language::{self, English, French};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaCommand {
    Play,
    Pause,
    Next,
    Previous,
}

type Phrases = (
    MediaCommand,
    Language,
    &'static str,
    &'static [&'static str],
);

const PHRASES: &[Phrases] = &[
    (
        MediaCommand::Pause,
        English,
        "Paused.",
        &[
            "pause",
            "pause it",
            "pause that",
            "pause the music",
            "pause the song",
            "pause the video",
            "pause the movie",
            "stop the music",
            "stop the song",
            "stop the video",
            "stop playing",
        ],
    ),
    (
        MediaCommand::Pause,
        French,
        "En pause.",
        &[
            "mets en pause",
            "mets la musique en pause",
            "mets la vidéo en pause",
            "arrête la musique",
            "arrête la vidéo",
            "coupe la musique",
        ],
    ),
    (
        MediaCommand::Play,
        English,
        "Playing.",
        &[
            "play",
            "resume",
            "unpause",
            "continue playing",
            "keep playing",
            "resume the music",
            "resume the song",
            "resume the video",
            "play the video",
            "play the song",
        ],
    ),
    (
        MediaCommand::Play,
        French,
        "C'est reparti.",
        &[
            "lecture",
            "reprends",
            "reprends la musique",
            "reprends la vidéo",
            "remets la musique",
            "relance la musique",
        ],
    ),
    (
        MediaCommand::Next,
        English,
        "Next one.",
        &[
            "next song",
            "next track",
            "next video",
            "skip",
            "skip this",
            "skip it",
            "skip this song",
            "skip the song",
            "play the next song",
            "play the next one",
        ],
    ),
    (
        MediaCommand::Next,
        French,
        "Suivante.",
        &[
            "chanson suivante",
            "musique suivante",
            "morceau suivant",
            "vidéo suivante",
            "passe la chanson",
            "passe cette chanson",
        ],
    ),
    (
        MediaCommand::Previous,
        English,
        "Back one.",
        &[
            "previous song",
            "previous track",
            "last song",
            "play the last song",
            "play the previous song",
            "play that again",
        ],
    ),
    (
        MediaCommand::Previous,
        French,
        "La précédente.",
        &[
            "chanson précédente",
            "musique précédente",
            "morceau précédent",
            "remets la chanson",
        ],
    ),
];

/// Does what was asked and says how it went. None when it is no media command.
pub(crate) fn answer(text: &str) -> Option<(String, Language)> {
    let (command, language, done) = parse(text)?;
    let said = match control(command) {
        Ok(true) => done.to_string(),
        Ok(false) if language == French => "Rien n'est en lecture.".to_string(),
        Ok(false) => "Nothing is playing.".to_string(),
        Err(error) => {
            eprintln!("jarvis-host: media controls failed: {error}");
            match language {
                French => "Je n'arrive pas à contrôler la lecture.".to_string(),
                _ => "I can't reach the media controls.".to_string(),
            }
        }
    };
    Some((said, language))
}

fn parse(text: &str) -> Option<(MediaCommand, Language, &'static str)> {
    let said = spoken(text);
    PHRASES
        .iter()
        .find(|(_, _, _, phrases)| phrases.contains(&said.as_str()))
        .map(|(command, language, done, _)| (*command, *language, *done))
}

/// False when no app is playing or paused, or the app refused.
#[cfg(windows)]
fn control(command: MediaCommand) -> Result<bool, String> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;

    let run = || -> windows::core::Result<bool> {
        let manager = Manager::RequestAsync()?.join()?;
        let Ok(session) = manager.GetCurrentSession() else {
            return Ok(false);
        };
        match command {
            MediaCommand::Play => session.TryPlayAsync()?.join(),
            MediaCommand::Pause => session.TryPauseAsync()?.join(),
            MediaCommand::Next => session.TrySkipNextAsync()?.join(),
            MediaCommand::Previous => session.TrySkipPreviousAsync()?.join(),
        }
    };
    run().map_err(|error| error.to_string())
}

#[cfg(not(windows))]
fn control(_command: MediaCommand) -> Result<bool, String> {
    Err("media controls need Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_phrase_is_heard_once() {
        let mut seen = std::collections::HashSet::new();
        for (command, language, done, phrases) in PHRASES {
            for phrase in *phrases {
                assert!(seen.insert(*phrase), "{phrase:?} is listed twice");
                assert_eq!(parse(phrase), Some((*command, *language, *done)));
                assert!(!desktop_agent::instant::is_command(phrase), "{phrase:?}");
            }
        }
        assert_eq!(
            parse("Pause the music, please.").unwrap().0,
            MediaCommand::Pause
        );
        assert_eq!(parse("play daft punk on youtube"), None);
        assert_eq!(parse("play music"), None, "this opens the Media app");
    }
}
