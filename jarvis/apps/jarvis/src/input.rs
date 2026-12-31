use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Unknown,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "fr")]
    French,
}

/// Removes a leading name or greeting ("Jarvis,", "hey Jarvis") and polite
/// wording ("please", "can you") so routing sees the actual request.
pub(crate) fn strip_request_prefixes(text: &str) -> String {
    let mut said = text.trim().trim_matches(['.', '!', '?', ',']).trim();
    loop {
        let mut changed = false;
        for prefix in [
            "hey jarvis",
            "ok jarvis",
            "okay jarvis",
            "hi jarvis",
            "hello jarvis",
            "jarvis",
        ] {
            if let Some(rest) = strip_prefix_ci(said, prefix) {
                let boundary = rest
                    .chars()
                    .next()
                    .is_none_or(|ch| ch.is_whitespace() || matches!(ch, ',' | ':' | '-' | '.' | '!'));
                let rest = rest.trim_start_matches([' ', ',', ':', '-']).trim();
                if boundary && !rest.is_empty() && rest.len() != said.len() {
                    said = rest;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    loop {
        let mut changed = false;
        for prefix in [
            "please ",
            "can you ",
            "could you ",
            "would you ",
            "will you ",
            "i want you to ",
            "i'd like you to ",
            "i would like you to ",
        ] {
            if let Some(rest) = strip_prefix_ci(said, prefix) {
                let rest = rest.trim_start_matches([' ', ',', ':', '-']).trim();
                if !rest.is_empty() && rest.len() != said.len() {
                    said = rest;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    said.to_string()
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    Some(&text[prefix.len()..])
}

impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::English => "en",
            Self::French => "fr",
        }
    }

    pub fn is_supported(self) -> bool {
        matches!(self, Self::English | Self::French)
    }
}

impl Display for Language {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessedInput {
    pub text: String,
    pub language: Language,
}

#[derive(Clone, Debug)]
pub struct InputProcessor {
    max_chars: usize,
}

impl Default for InputProcessor {
    fn default() -> Self {
        Self { max_chars: 4096 }
    }
}

impl InputProcessor {
    pub fn process(&self, raw: &str) -> Result<ProcessedInput> {
        self.process_with_hint(raw, None)
    }

    pub fn process_with_hint(
        &self,
        raw: &str,
        language_hint: Option<Language>,
    ) -> Result<ProcessedInput> {
        if raw.chars().any(|ch| ch.is_control() && !ch.is_whitespace()) {
            return Err(CoreError::InvalidInput(
                "Input contains unsupported control characters".to_string(),
            ));
        }
        let text = raw.trim().to_string();
        if text.is_empty() {
            return Err(CoreError::InvalidInput("Input is empty".to_string()));
        }
        if text.chars().count() > self.max_chars {
            return Err(CoreError::InvalidInput(format!(
                "Input exceeds the {} character limit",
                self.max_chars
            )));
        }
        let language = match language_hint {
            Some(Language::Unknown) | None => detect_language(&text),
            Some(language) => language,
        };
        Ok(ProcessedInput { text, language })
    }
}

pub(crate) fn detect_language(text: &str) -> Language {
    let lower = text.to_lowercase();
    let words = lower
        .split(|ch: char| !ch.is_alphabetic() && ch != '\'')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    let french_markers = [
        "le",
        "la",
        "les",
        "des",
        "une",
        "un",
        "pour",
        "avec",
        "dans",
        "est",
        "suis",
        "es",
        "être",
        "etre",
        "je",
        "nous",
        "vous",
        "peux",
        "puis",
        "ouvre",
        "ouvrir",
        "cherche",
        "recherche",
        "rechercher",
        "trouve",
        "crée",
        "creer",
        "créer",
        "dossier",
        "fichier",
        "utilisation",
        "mémoire",
        "bonjour",
        "merci",
        "comment",
        "pourquoi",
        "quel",
        "quelle",
        "quels",
        "quelles",
        "aide",
        "aider",
        "voici",
        "voila",
        "voilà",
        "oui",
        "non",
        "très",
        "tres",
        "et",
        "du",
        "au",
        "aux",
        "mon",
        "ma",
        "mes",
        "ton",
        "ta",
        "tes",
        "son",
        "sa",
        "ses",
        "cela",
        "cette",
        "ceci",
    ];
    let english_markers = [
        "the",
        "and",
        "for",
        "with",
        "please",
        "open",
        "find",
        "search",
        "create",
        "folder",
        "file",
        "what",
        "how",
        "why",
        "hello",
        "show",
        "usage",
        "memory",
        "inspect",
        "is",
        "are",
        "am",
        "i",
        "you",
        "your",
        "can",
        "could",
        "would",
        "this",
        "that",
        "here",
        "there",
        "my",
        "me",
        "to",
        "of",
        "in",
        "on",
        "it",
        "sure",
        "certainly",
        "goodbye",
        "help",
        "equals",
    ];
    let french = words
        .iter()
        .filter(|word| french_markers.contains(word))
        .count()
        + lower
            .chars()
            .filter(|ch| "àâçéèêëîïôûùüÿœ".contains(*ch))
            .count();
    let english = words
        .iter()
        .filter(|word| english_markers.contains(word))
        .count();
    if french > english {
        Language::French
    } else if english > french {
        Language::English
    } else {
        Language::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_language_detection_is_conservative() {
        assert_eq!(detect_language("Hello! How can I help?"), Language::English);
        assert_eq!(
            detect_language("Bonjour ! Comment puis-je vous aider ?"),
            Language::French
        );
        assert_eq!(detect_language("JARVIS"), Language::Unknown);
    }
}
