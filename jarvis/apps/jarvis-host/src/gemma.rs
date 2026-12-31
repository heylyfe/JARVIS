//! "Summon Gemma": hands the conversation to the bigger model picked in
//! Settings, until "back to LFM", some quiet minutes, or a game.
//!
//! Gemma only talks. JARVIS's rules, tools and questions stay in front.

use crate::quick_answers::asked;
use desktop_agent::chat::{message, BigChat, Found};
use desktop_agent::PlannerCancellation;
use jarvis_core::context::{ContextMessage, MessageRole};
use jarvis_core::model::Guest;
use jarvis_core::{CancelToken, CoreError, Language as CoreLanguage};
use jarvis_settings::backend::JarvisBackend;
use lyfe_voice::contract::Language::{self, English, French};
use settings::SettingsBackend;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

/// On the pill.
pub(crate) const NAME: &str = "Gemma";
/// What the model's name has to hold.
const MODEL: &str = "gemma";
/// Without a word for this long Gemma leaves, and gives its memory back.
pub(crate) const STAYS: Duration = Duration::from_secs(5 * 60);
/// Loading 8 GB takes a while. The pill gives up after 60 s.
const PATIENCE: Duration = Duration::from_secs(55);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    Come,
    Leave,
}

/// What speech recognition makes of "Gemma" and "LFM".
const GEMMAS: &[&str] = &["gemma", "jemma", "gema", "jema", "gemma 4", "gemma four"];
const LFMS: &[&str] = &[
    "lfm",
    "l f m",
    "lfm 3",
    "l f m 3",
    "lfm3",
    "lfm three",
    "lfm trois",
    "jarvis",
];

const COME: &[(&str, Language)] = &[
    ("summon", English),
    ("someone", English),
    ("bring in", English),
    ("bring me", English),
    ("get me", English),
    ("switch to", English),
    ("talk to", English),
    ("let me talk to", English),
    ("i want to talk to", English),
    ("invoque", French),
    ("convoque", French),
    ("appelle", French),
    ("fais venir", French),
    ("passe-moi", French),
    ("passe moi", French),
    ("passe à", French),
    ("je veux parler à", French),
];
const LEAVE: &[(&str, Language)] = &[
    ("dismiss", English),
    ("goodbye", English),
    ("good bye", English),
    ("bye", English),
    ("bye bye", English),
    ("send away", English),
    ("au revoir", French),
    ("renvoie", French),
    ("congédie", French),
];
const BACK: &[(&str, Language)] = &[
    ("back to", English),
    ("go back to", English),
    ("switch to", English),
    ("switch back to", English),
    ("summon", English),
    ("talk to", English),
    ("retour à", French),
    ("reviens à", French),
    ("retourne à", French),
    ("repasse à", French),
    ("passe à", French),
    ("invoque", French),
];

pub(crate) fn parse(text: &str) -> Option<(Ask, Language)> {
    let said = asked(text).replace(['.', ','], " ").replace('-', " ");
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let find = |starts: &[(&str, Language)], names: &[&str]| {
        starts.iter().find_map(|(start, language)| {
            let name = said
                .strip_prefix(&start.replace('-', " "))?
                .strip_prefix(' ')?;
            names.contains(&name).then_some(*language)
        })
    };
    find(COME, GEMMAS)
        .map(|language| (Ask::Come, language))
        .or_else(|| {
            find(LEAVE, GEMMAS)
                .or_else(|| find(BACK, LFMS))
                .map(|language| (Ask::Leave, language))
        })
}

/// What JARVIS says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Coming,
    Here,
    AlreadyHere,
    Left,
    NotHere,
    Lost,
    NoMemory,
    NotSetUp,
    EngineOff,
    NotDownloaded,
    CouldNotLoad,
}

impl Line {
    pub(crate) fn text(self, language: Language) -> &'static str {
        let (english, french) = match self {
            Self::Coming => ("Calling Gemma.", "J'appelle Gemma."),
            Self::Here => (
                "Gemma is here. Go ahead.",
                "Gemma est là. Je vous écoute.",
            ),
            Self::AlreadyHere => ("Gemma is already here.", "Gemma est déjà là."),
            Self::Left => (
                "Gemma has left. You are back with me.",
                "Gemma est partie. Vous êtes de retour avec moi.",
            ),
            Self::NotHere => (
                "Gemma isn't here. You are talking with me.",
                "Gemma n'est pas là. Vous parlez avec moi.",
            ),
            Self::Lost => (
                "Gemma stopped answering, so you are back with me. Please ask again.",
                "Gemma ne répond plus, vous êtes de retour avec moi. Reposez votre question.",
            ),
            Self::NoMemory => (
                "Gemma can't come now, your PC needs its memory. You are still with me.",
                "Gemma ne peut pas venir, le PC a besoin de sa mémoire. Vous restez avec moi.",
            ),
            Self::NotSetUp => (
                "Gemma isn't set up. Choose Gemma as the bigger model in Settings, under JARVIS. You are still with me.",
                "Gemma n'est pas installée. Choisissez-la comme grand modèle dans les réglages, page JARVIS. Vous restez avec moi.",
            ),
            Self::EngineOff => (
                "The program that runs Gemma is closed. Open it and ask again. You are still with me.",
                "Le programme qui fait tourner Gemma est fermé. Ouvrez-le et redemandez. Vous restez avec moi.",
            ),
            Self::NotDownloaded => (
                "Gemma isn't downloaded yet. You are still with me.",
                "Gemma n'est pas encore téléchargée. Vous restez avec moi.",
            ),
            Self::CouldNotLoad => (
                "Gemma could not load. It may need more free memory, or more time. You are still with me.",
                "Gemma n'a pas pu se charger. Il lui faut peut-être plus de mémoire ou de temps. Vous restez avec moi.",
            ),
        };
        if language == French {
            french
        } else {
            english
        }
    }
}

/// The bigger model picked in the Jarvis settings file.
pub(crate) struct GemmaPick {
    pub engine: String,
    pub url: String,
    pub model: String,
    key_file: PathBuf,
    /// The settings window runs this one, but its file is not on the PC.
    missing: bool,
}

/// Reads `echo.big_engine`, `echo.big_url` and `echo.big_model` from the
/// Jarvis settings file (including the values derived from the bigger brain
/// and engine port). None when no bigger model is picked locally.
pub(crate) fn pick(settings: Option<&Path>) -> Result<Option<GemmaPick>, String> {
    let (mut backend, _status) = JarvisBackend::load(settings)?;
    let text = |backend: &mut JarvisBackend, key: &str| -> Result<String, String> {
        match backend.read(key).map_err(|error| error.to_string())? {
            Some(settings::SettingValue::String(value)) => Ok(value),
            Some(other) => Err(format!("{key} must be text, got {other}")),
            None => Ok(String::new()),
        }
    };
    let engine = text(&mut backend, settings::ECHO_BIG_ENGINE)?;
    let engine = engine.trim().to_string();
    if engine.is_empty()
        || engine == settings::ECHO_ENGINE_FROM_FILE
        || engine == settings::ECHO_BIG_ENGINE_OFF
    {
        return Ok(None);
    }
    let model = text(&mut backend, settings::ECHO_BIG_MODEL)?;
    if model.trim().is_empty() {
        return Ok(None);
    }
    let url = text(&mut backend, settings::ECHO_BIG_URL)?;
    let own = format!("http://127.0.0.1:{}", backend.settings().bigger_port());
    Ok(Some(GemmaPick {
        missing: url == own && backend.settings().bigger_on_llama().is_none(),
        key_file: backend.paths().api_key_file.clone(),
        engine,
        url,
        model,
    }))
}

pub(crate) struct Gemma(BigChat);

impl Gemma {
    /// Finds Gemma and waits for one answer, so the model is loaded.
    pub(crate) fn summon(
        picked: Option<&GemmaPick>,
        language: Language,
        cancel: &CancelToken,
    ) -> Result<Self, Line> {
        let Some(picked) = picked else {
            return Err(Line::NotSetUp);
        };
        let chat = match BigChat::from_picked(MODEL, &picked.engine, &picked.url, &picked.model, Some(&picked.key_file)) {
            Ok(Some(chat)) => chat,
            Ok(None) => return Err(Line::NotSetUp),
            Err(error) => {
                eprintln!("jarvis-host: cannot use the bigger model: {error}");
                return Err(Line::NotSetUp);
            }
        };
        match chat.find(MODEL) {
            Found::Yes => {}
            Found::Missing => return Err(Line::NotDownloaded),
            Found::EngineOff if picked.missing => return Err(Line::NotDownloaded),
            Found::EngineOff => return Err(Line::EngineOff),
        }
        let hello = match language {
            French => ("Bonjour.", CoreLanguage::French),
            _ => ("Hello.", CoreLanguage::English),
        };
        let gemma = Self(chat);
        match gemma.answer(hello.0, hello.1, &[], cancel, &mut |_| {}) {
            Ok(_) => Ok(gemma),
            Err(error) => {
                eprintln!("jarvis-host: Gemma did not load: {error}");
                gemma.unload();
                Err(Line::CouldNotLoad)
            }
        }
    }

    pub(crate) fn unload(&self) -> Option<JoinHandle<()>> {
        self.0.unload()
    }
}

impl Guest for Gemma {
    fn answer(
        &self,
        said: &str,
        language: CoreLanguage,
        history: &[ContextMessage],
        cancel: &CancelToken,
        on_words: &mut dyn FnMut(&str),
    ) -> jarvis_core::Result<String> {
        let messages = conversation(said, language, history)
            .into_iter()
            .map(|(role, text)| message(role, &text))
            .collect();
        let stop = PlannerCancellation::from(cancel.flag());
        let answer = self.0.ask(messages, PATIENCE, &stop, on_words);
        cancel.check()?;
        answer.map_err(CoreError::ModelUnavailable)
    }
}

/// Gemma's chat format wants the two sides in turns, the person first. A
/// question that got no answer would break that.
fn conversation(
    said: &str,
    language: CoreLanguage,
    history: &[ContextMessage],
) -> Vec<(&'static str, String)> {
    let tongue = match language {
        CoreLanguage::French => "French",
        _ => "English",
    };
    let mut turns = vec![(
        "system",
        format!(
            "You are Gemma, a voice assistant on this person's PC. They called you into their \
             conversation with JARVIS, and you see what was said before. Your words are spoken \
             aloud: answer in {tongue}, in a few plain sentences, without lists, symbols or \
             emoji. You cannot see the screen or do anything on the PC, so never say that you \
             did. If they want something done there, tell them to say Echo and then the task."
        ),
    )];
    let before = history.iter().map(|message| match message.role {
        MessageRole::User => ("user", message.text.as_str()),
        MessageRole::Assistant => ("assistant", message.text.as_str()),
    });
    for (role, text) in before.chain([("user", said)]) {
        match turns.last_mut() {
            Some((last, words)) if *last == role => {
                words.push('\n');
                words.push_str(text);
            }
            Some(("system", _)) if role == "assistant" => {}
            _ => turns.push((role, text.to_string())),
        }
    }
    turns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemma_comes_and_leaves_in_two_languages() {
        for (said, ask, language) in [
            ("Summon Gemma.", Ask::Come, English),
            ("Jarvis, summon Jemma!", Ask::Come, English),
            ("can you summon Gemma please", Ask::Come, English),
            ("Switch to Gemma 4.", Ask::Come, English),
            ("Invoque Gemma.", Ask::Come, French),
            ("Passe-moi Gemma, s'il te plaît.", Ask::Come, French),
            ("Back to LFM.", Ask::Leave, English),
            ("go back to L.F.M. 3", Ask::Leave, English),
            ("Summon LFM three.", Ask::Leave, English),
            ("Goodbye, Gemma.", Ask::Leave, English),
            ("Retour à LFM 3.", Ask::Leave, French),
            ("Au revoir Gemma", Ask::Leave, French),
        ] {
            assert_eq!(parse(said), Some((ask, language)), "{said}");
        }
        for said in [
            "who is Gemma",
            "summon Gemma and ask her about Rome",
            "summon the elevator",
            "back to normal mode",
            "switch to headphones",
            "thank you Gemma",
        ] {
            assert_eq!(parse(said), None, "{said}");
        }
    }

    #[test]
    fn the_two_sides_take_turns_and_the_person_begins() {
        let old = |role, text: &str| ContextMessage {
            role,
            text: text.into(),
            language: CoreLanguage::English,
        };
        let history = [
            old(MessageRole::Assistant, "cut off"),
            old(MessageRole::User, "no answer"),
            old(MessageRole::User, "one"),
            old(MessageRole::Assistant, "two"),
        ];
        let turns = conversation("three", CoreLanguage::French, &history);
        assert!(turns[0].1.contains("French"));
        let rest: Vec<_> = turns[1..]
            .iter()
            .map(|(role, text)| (*role, &**text))
            .collect();
        assert_eq!(
            rest,
            [
                ("user", "no answer\none"),
                ("assistant", "two"),
                ("user", "three")
            ]
        );
    }
}
