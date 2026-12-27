use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};

#[derive(Debug)]
pub enum VoiceError {
    InvalidConfig(String),
    AudioInput(String),
    AudioOutput(String),
    Asr(String),
    Language(String),
    Tts(String),
    WakeWord(String),
    Core(String),
    Model(String),
    Io(std::io::Error),
    Wav(hound::Error),
    Cancelled,
    Timeout(String),
    QueueFull,
    Disconnected,
}

pub type VoiceResult<T> = Result<T, VoiceError>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
    pub segment_id: Option<u64>,
    pub recoverable: bool,
}

impl ErrorInfo {
    pub fn new(error: &VoiceError, segment_id: Option<u64>) -> Self {
        let (code, recoverable) = match error {
            VoiceError::InvalidConfig(_) => ("invalid_config", false),
            VoiceError::AudioInput(_) => ("audio_input", true),
            VoiceError::AudioOutput(_) => ("audio_output", true),
            VoiceError::Asr(_) => ("asr", true),
            VoiceError::Language(_) => ("language", true),
            VoiceError::Tts(_) => ("tts", true),
            VoiceError::WakeWord(_) => ("wake_word", true),
            VoiceError::Core(_) => ("core", true),
            VoiceError::Model(_) => ("model", false),
            VoiceError::Io(_) => ("io", true),
            VoiceError::Wav(_) => ("wav", false),
            VoiceError::Cancelled => ("cancelled", true),
            VoiceError::Timeout(_) => ("timeout", true),
            VoiceError::QueueFull => ("queue_full", true),
            VoiceError::Disconnected => ("disconnected", false),
        };
        Self {
            code: code.to_string(),
            message: error.to_string(),
            segment_id,
            recoverable,
        }
    }
}

impl Display for VoiceError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidConfig(message) => write!(f, "invalid configuration: {message}"),
            Self::AudioInput(message) => write!(f, "Microphone problem: {message}"),
            Self::AudioOutput(message) => write!(f, "Speaker problem: {message}"),
            Self::Asr(message) => write!(f, "speech recognition: {message}"),
            Self::Language(message) => write!(f, "language: {message}"),
            Self::Tts(message) => write!(f, "speech synthesis: {message}"),
            Self::WakeWord(message) => write!(f, "wake word: {message}"),
            Self::Core(message) => write!(f, "core adapter: {message}"),
            Self::Model(message) => write!(f, "model: {message}"),
            Self::Io(error) => write!(f, "I/O: {error}"),
            Self::Wav(error) => write!(f, "WAV: {error}"),
            Self::Cancelled => write!(f, "cancelled"),
            Self::Timeout(message) => write!(f, "timeout: {message}"),
            Self::QueueFull => write!(f, "queue full"),
            Self::Disconnected => write!(f, "worker disconnected"),
        }
    }
}

impl std::error::Error for VoiceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Wav(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for VoiceError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<hound::Error> for VoiceError {
    fn from(value: hound::Error) -> Self {
        Self::Wav(value)
    }
}
