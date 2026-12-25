use crate::audio::CancellationToken;
use crate::contract::{Language as VoiceLanguage, Transcription as VoiceTranscription};
use crate::error::{VoiceError, VoiceResult};
use serde::{Deserialize, Serialize};

pub const CORE_CONTRACT_ID: &str = "JARVIS-VOICE-CONTRACT 1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    Audio,
    Asr,
    Language,
    Cancelled,
    Timeout,
    Tts,
    Busy,
    Internal,
}

impl ErrorCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Asr => "asr",
            Self::Language => "language",
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
            Self::Tts => "tts",
            Self::Busy => "busy",
            Self::Internal => "internal",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractError {
    pub session_id: u64,
    pub segment_id: Option<u64>,
    pub category: ErrorCategory,
    pub message: String,
}

impl ContractError {
    pub fn new(
        session_id: u64,
        segment_id: Option<u64>,
        category: ErrorCategory,
        message: impl Into<String>,
    ) -> Self {
        Self {
            session_id,
            segment_id,
            category,
            message: message.into(),
        }
    }

    pub fn from_voice(session_id: u64, segment_id: Option<u64>, error: &VoiceError) -> Self {
        Self::new(
            session_id,
            segment_id,
            error_category(error),
            error.to_string(),
        )
    }

    pub fn into_voice_error(self) -> VoiceError {
        match self.category {
            ErrorCategory::Audio => VoiceError::AudioInput(self.message),
            ErrorCategory::Asr => VoiceError::Asr(self.message),
            ErrorCategory::Language => VoiceError::Language(self.message),
            ErrorCategory::Cancelled => VoiceError::Cancelled,
            ErrorCategory::Timeout => VoiceError::Timeout(self.message),
            ErrorCategory::Tts => VoiceError::Tts(self.message),
            ErrorCategory::Busy => VoiceError::QueueFull,
            ErrorCategory::Internal => VoiceError::Core(self.message),
        }
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceSession {
    pub session_id: u64,
    pub requested_language: Option<Language>,
    pub streaming: bool,
    pub wake_word_enabled: bool,
    pub push_to_talk: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioFrame<'a> {
    pub session_id: u64,
    pub sequence: u64,
    pub timestamp_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub samples: &'a [i16],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptionResult {
    pub session_id: u64,
    pub segment_id: u64,
    pub text: String,
    pub language: Language,
    pub language_confidence: Option<f32>,
    pub is_final: bool,
    pub start_ms: u64,
    pub end_ms: u64,
}

impl TranscriptionResult {
    pub(crate) fn from_voice(
        value: VoiceTranscription,
        session_id: u64,
    ) -> VoiceResult<Self> {
        let VoiceTranscription {
            segment_id,
            text,
            language: requested,
            detected_language,
            language_confidence,
            start_ms,
            end_ms,
            is_final,
            ..
        } = value;
        let detected = detected_language.or(
            (requested != VoiceLanguage::Auto).then_some(requested),
        );
        let language = match detected {
            Some(VoiceLanguage::English) => Language::English,
            Some(VoiceLanguage::French) => Language::French,
            Some(VoiceLanguage::Auto) | None => Language::Unknown,
        };
        let result = Self {
            session_id,
            segment_id,
            text,
            language,
            language_confidence,
            is_final,
            start_ms,
            end_ms,
        };
        validate_transcription_metadata(&result)?;
        Ok(result)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TranscriptionEvent {
    Partial(TranscriptionResult),
    Final(TranscriptionResult),
    Cancelled { session_id: u64, segment_id: u64 },
    Error {
        session_id: u64,
        segment_id: Option<u64>,
        category: String,
        message: String,
    },
}

pub trait SpeechToText: Send {
    fn start_session(
        &mut self,
        session: VoiceSession,
        cancel: &CancellationToken,
    ) -> VoiceResult<()>;
    fn push_audio(
        &mut self,
        frame: AudioFrame<'_>,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>>;
    fn finish_session(
        &mut self,
        session_id: u64,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>>;
    fn cancel_session(&mut self, session_id: u64) -> VoiceResult<()>;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechRequest {
    pub utterance_id: u64,
    pub session_id: u64,
    pub text: String,
    pub language: Language,
    pub voice_id: Option<String>,
    pub interruptible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SpeechEvent {
    Started {
        utterance_id: u64,
    },
    AudioChunk {
        utterance_id: u64,
        sequence: u64,
        sample_rate_hz: u32,
        channels: u16,
        pcm_i16: Vec<i16>,
    },
    Finished {
        utterance_id: u64,
    },
    Cancelled {
        utterance_id: u64,
    },
}

pub trait TextToSpeech: Send {
    fn speak(
        &mut self,
        request: SpeechRequest,
        cancel: &CancellationToken,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> VoiceResult<()>;
    fn cancel_speech(&mut self, utterance_id: u64) -> VoiceResult<()>;
}

pub fn validate_audio_frame(frame: &AudioFrame<'_>) -> VoiceResult<()> {
    if frame.session_id == 0
        || frame.sample_rate_hz == 0
        || frame.channels == 0
        || frame.samples.is_empty()
        || frame.samples.len() > 1_000_000
        || frame.samples.len() % usize::from(frame.channels) != 0
    {
        return Err(VoiceError::InvalidConfig(
            "audio frame IDs, format and bounded sample count are invalid".to_string(),
        ));
    }
    Ok(())
}

pub fn validate_final_transcription(transcript: &TranscriptionResult) -> VoiceResult<()> {
    validate_transcription_metadata(transcript)?;
    if !transcript.is_final {
        return Err(VoiceError::Core(
            "partial transcripts cannot be routed as commands".to_string(),
        ));
    }
    if transcript.text.trim().is_empty() {
        return Err(VoiceError::Core(
            "final transcript text is empty".to_string(),
        ));
    }
    if !transcript.language.is_supported() {
        return Err(VoiceError::Language(
            "final transcript language is unknown or unsupported".to_string(),
        ));
    }
    Ok(())
}

fn validate_transcription_metadata(transcript: &TranscriptionResult) -> VoiceResult<()> {
    if transcript.session_id == 0 || transcript.segment_id == 0 {
        return Err(VoiceError::Core(
            "transcript session and segment IDs must be non-zero".to_string(),
        ));
    }
    if transcript.language_confidence.is_some_and(|confidence| {
        !confidence.is_finite() || !(0.0..=1.0).contains(&confidence)
    }) {
        return Err(VoiceError::Core(
            "language confidence must be finite and between 0 and 1".to_string(),
        ));
    }
    if transcript.end_ms < transcript.start_ms {
        return Err(VoiceError::Core(
            "transcript timestamps are invalid".to_string(),
        ));
    }
    Ok(())
}

pub fn error_category(error: &VoiceError) -> ErrorCategory {
    match error {
        VoiceError::AudioInput(_) | VoiceError::Io(_) | VoiceError::Wav(_) => ErrorCategory::Audio,
        VoiceError::Asr(_) | VoiceError::Model(_) => ErrorCategory::Asr,
        VoiceError::Language(_) => ErrorCategory::Language,
        VoiceError::Cancelled => ErrorCategory::Cancelled,
        VoiceError::Timeout(_) => ErrorCategory::Timeout,
        VoiceError::QueueFull => ErrorCategory::Busy,
        VoiceError::AudioOutput(_) | VoiceError::Tts(_) => ErrorCategory::Tts,
        VoiceError::InvalidConfig(_)
        | VoiceError::WakeWord(_)
        | VoiceError::Core(_)
        | VoiceError::Disconnected => ErrorCategory::Internal,
    }
}

pub(crate) fn transcription_error(
    session_id: u64,
    segment_id: Option<u64>,
    error: &VoiceError,
) -> TranscriptionEvent {
    TranscriptionEvent::Error {
        session_id,
        segment_id,
        category: error_category(error).as_str().to_string(),
        message: error.to_string(),
    }
}

pub(crate) fn requested_voice_language(language: Option<Language>) -> VoiceLanguage {
    match language {
        Some(Language::English) => VoiceLanguage::English,
        Some(Language::French) => VoiceLanguage::French,
        Some(Language::Unknown) | None => VoiceLanguage::Auto,
    }
}

mod asr;
mod process;
mod tts;

pub use asr::ContractSpeechToText;
pub use process::{
    OwnedAudioFrame, ProcessSpeechToText, ProcessTextToSpeech, WorkerCommand,
    WorkerProcessConfig, WorkerResponseBody, WireRequest, WireResponse, run_asr_stdio_worker,
    run_tts_stdio_worker,
};
pub use tts::ContractTextToSpeech;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Transcription;
    use crate::error::ErrorInfo;

    #[test]
    fn language_json_matches_core() {
        assert_eq!(serde_json::to_string(&Language::Unknown).unwrap(), "\"unknown\"");
        assert_eq!(serde_json::to_string(&Language::English).unwrap(), "\"en\"");
        assert_eq!(serde_json::to_string(&Language::French).unwrap(), "\"fr\"");
        assert!(serde_json::from_str::<Language>("\"auto\"").is_err());
    }

    #[test]
    fn final_language_is_detected_not_automatic_request() {
        let mut internal = Transcription::new(
            11,
            "Bonjour".to_string(),
            VoiceLanguage::Auto,
            "test".to_string(),
        );
        internal.is_final = true;
        let unknown = TranscriptionResult::from_voice(internal.clone(), 7).unwrap();
        assert_eq!(unknown.language, Language::Unknown);
        assert!(matches!(
            validate_final_transcription(&unknown),
            Err(VoiceError::Language(_))
        ));
        internal.detected_language = Some(VoiceLanguage::French);
        let french = TranscriptionResult::from_voice(internal, 7).unwrap();
        assert_eq!(french.language, Language::French);
        validate_final_transcription(&french).unwrap();
    }

    #[test]
    fn explicit_provider_language_is_final_when_detection_is_unavailable() {
        let mut internal = Transcription::new(
            11,
            "Hello".to_string(),
            VoiceLanguage::English,
            "test".to_string(),
        );
        internal.is_final = true;
        let result = TranscriptionResult::from_voice(internal, 7).unwrap();
        assert_eq!(result.language, Language::English);
        validate_final_transcription(&result).unwrap();
    }

    #[test]
    fn canonical_errors_round_trip_timeout_busy_and_cancellation() {
        for (error, category) in [
            (VoiceError::Timeout("deadline".to_string()), ErrorCategory::Timeout),
            (VoiceError::QueueFull, ErrorCategory::Busy),
            (VoiceError::Cancelled, ErrorCategory::Cancelled),
        ] {
            let contract = ContractError::from_voice(7, Some(11), &error);
            assert_eq!(contract.category, category);
            assert_eq!(contract.session_id, 7);
            assert_eq!(contract.segment_id, Some(11));
            let encoded = serde_json::to_string(&contract).unwrap();
            assert!(encoded.contains(category.as_str()));
            let decoded: ContractError = serde_json::from_str(&encoded).unwrap();
            assert!(matches!(
                (decoded.into_voice_error(), error),
                (VoiceError::Timeout(_), VoiceError::Timeout(_))
                    | (VoiceError::QueueFull, VoiceError::QueueFull)
                    | (VoiceError::Cancelled, VoiceError::Cancelled)
            ));
        }
        let info = ErrorInfo::new(&VoiceError::Timeout("deadline".to_string()), None);
        assert_eq!(info.code, "timeout");
    }

    #[test]
    fn audio_frame_validation_is_bounded() {
        let samples = [0_i16; 160];
        let frame = AudioFrame {
            session_id: 1,
            sequence: 1,
            timestamp_ms: 0,
            sample_rate_hz: 16_000,
            channels: 1,
            samples: &samples,
        };
        validate_audio_frame(&frame).unwrap();
        let invalid = AudioFrame {
            samples: &[],
            ..frame
        };
        assert!(validate_audio_frame(&invalid).is_err());
        let misaligned = AudioFrame {
            channels: 2,
            samples: &samples[..1],
            ..frame
        };
        assert!(validate_audio_frame(&misaligned).is_err());
    }
}
