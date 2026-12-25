use crate::error::ErrorInfo;
use serde::{Deserialize, Serialize};

pub const VOICE_CONTRACT_VERSION: &str = "1.0.0";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Language {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "fr")]
    French,
}

impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::English => "en",
            Self::French => "fr",
        }
    }

    pub fn from_code(code: &str) -> Self {
        let normalized = code.trim().to_ascii_lowercase();
        if normalized.starts_with("en") {
            Self::English
        } else if normalized.starts_with("fr") {
            Self::French
        } else {
            Self::Auto
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WordTiming {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Transcription {
    pub contract_version: String,
    pub segment_id: u64,
    pub text: String,
    pub language: Language,
    pub detected_language: Option<Language>,
    pub language_confidence: Option<f32>,
    pub confidence: Option<f32>,
    pub words: Vec<WordTiming>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub is_final: bool,
    pub provider: String,
}

impl Transcription {
    pub fn new(segment_id: u64, text: String, language: Language, provider: String) -> Self {
        Self {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            segment_id,
            text,
            language,
            detected_language: None,
            language_confidence: None,
            confidence: None,
            words: Vec::new(),
            start_ms: 0,
            end_ms: 0,
            is_final: false,
            provider,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TtsRequest {
    pub contract_version: String,
    pub request_id: u64,
    pub segment_id: Option<u64>,
    pub text: String,
    pub language: Language,
    pub voice: Option<String>,
    pub interrupt_previous: bool,
}

impl TtsRequest {
    pub fn new(request_id: u64, text: String, language: Language) -> Self {
        Self {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            request_id,
            segment_id: None,
            text,
            language,
            voice: None,
            interrupt_previous: true,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.contract_version != VOICE_CONTRACT_VERSION {
            return Err(format!(
                "unsupported contract version {}",
                self.contract_version
            ));
        }
        if self.text.trim().is_empty() {
            return Err("TTS text is empty".to_string());
        }
        if self.text.chars().count() > 8_000 {
            return Err("TTS text exceeds 8000 characters".to_string());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WakeWordEvent {
    pub name: String,
    pub score: f32,
    pub timestamp_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VoiceInputEvent {
    ListeningStarted {
        contract_version: String,
        mode: String,
    },
    ListeningStopped {
        contract_version: String,
        reason: String,
    },
    PushToTalk {
        contract_version: String,
        pressed: bool,
    },
    WakeWord {
        contract_version: String,
        event: WakeWordEvent,
    },
    SegmentStarted {
        contract_version: String,
        segment_id: u64,
        start_ms: u64,
    },
    TranscriptionPartial {
        contract_version: String,
        transcription: Transcription,
    },
    TranscriptionFinal {
        contract_version: String,
        transcription: Transcription,
    },
    Cancelled {
        contract_version: String,
        segment_id: Option<u64>,
        reason: String,
    },
    Error {
        contract_version: String,
        error: ErrorInfo,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AudioOutputEvent {
    SynthesisStarted {
        contract_version: String,
        request_id: u64,
    },
    PlaybackStarted {
        contract_version: String,
        request_id: u64,
        sample_rate: u32,
        duration_ms: u64,
    },
    PlaybackFinished {
        contract_version: String,
        request_id: u64,
    },
    Cancelled {
        contract_version: String,
        request_id: u64,
    },
    Error {
        contract_version: String,
        request_id: u64,
        error: ErrorInfo,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "direction", rename_all = "snake_case")]
pub enum VoiceEvent {
    Input(VoiceInputEvent),
    Output(AudioOutputEvent),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_json_has_one_type_and_a_direction() {
        let event = VoiceEvent::Input(VoiceInputEvent::ListeningStarted {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            mode: "continuous".to_string(),
        });
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value["direction"], "input");
        assert_eq!(value["type"], "listening_started");
        assert_eq!(value["contract_version"], VOICE_CONTRACT_VERSION);
        let decoded: VoiceEvent = serde_json::from_value(value).unwrap();
        assert_eq!(decoded, event);
    }

    #[test]
    fn push_to_talk_json_round_trips() {
        let event = VoiceEvent::Input(VoiceInputEvent::PushToTalk {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            pressed: true,
        });
        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value["direction"], "input");
        assert_eq!(value["type"], "push_to_talk");
        assert_eq!(value["pressed"], true);
        let decoded: VoiceEvent = serde_json::from_value(value).unwrap();
        assert_eq!(decoded, event);
    }

    #[test]
    fn language_uses_standard_codes() {
        assert_eq!(serde_json::to_string(&Language::English).unwrap(), "\"en\"");
        assert_eq!(serde_json::to_string(&Language::French).unwrap(), "\"fr\"");
        assert_eq!(serde_json::from_str::<Language>("\"fr\"").unwrap(), Language::French);
    }
}
