use serde::{Deserialize, Serialize};

use crate::{
    cancellation::CancelToken,
    core::{JarvisCore, TurnResult},
    error::{CoreError, Result},
    input::Language,
};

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

#[derive(Clone, Debug, PartialEq)]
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
    fn start_session(&mut self, session: VoiceSession, cancel: &CancelToken) -> Result<()>;
    fn push_audio(
        &mut self,
        frame: AudioFrame<'_>,
        cancel: &CancelToken,
    ) -> Result<Vec<TranscriptionEvent>>;
    fn finish_session(
        &mut self,
        session_id: u64,
        cancel: &CancelToken,
    ) -> Result<Vec<TranscriptionEvent>>;
    fn cancel_session(&mut self, session_id: u64) -> Result<()>;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpeechEvent {
    Started { utterance_id: u64 },
    AudioChunk {
        utterance_id: u64,
        sequence: u64,
        sample_rate_hz: u32,
        channels: u16,
        pcm_i16: Vec<i16>,
    },
    Finished { utterance_id: u64 },
    Cancelled { utterance_id: u64 },
}

pub trait TextToSpeech: Send {
    fn speak(
        &mut self,
        request: SpeechRequest,
        cancel: &CancelToken,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> Result<()>;
    fn cancel_speech(&mut self, utterance_id: u64) -> Result<()>;
}

impl JarvisCore {
    pub fn handle_transcription(
        &mut self,
        transcript: &TranscriptionResult,
        cancel: &CancelToken,
    ) -> Result<TurnResult> {
        self.handle_transcription_streaming(transcript, cancel, None)
    }

    /// `on_words` gets the words of a model's reply as they are written, before
    /// the turn ends. Actions and fixed replies only come with the result.
    pub fn handle_transcription_streaming(
        &mut self,
        transcript: &TranscriptionResult,
        cancel: &CancelToken,
        on_words: Option<&mut dyn FnMut(&str)>,
    ) -> Result<TurnResult> {
        if !transcript.is_final {
            return Err(CoreError::InvalidInput(
                "Partial transcripts cannot be routed as commands".to_string(),
            ));
        }
        if !transcript.language.is_supported() {
            return Err(CoreError::LanguageRequired);
        }
        if transcript.text.trim().is_empty() {
            return Err(CoreError::InvalidInput(
                "Final transcript text is empty".to_string(),
            ));
        }
        if transcript.language_confidence.is_some_and(|confidence| {
            !confidence.is_finite() || !(0.0..=1.0).contains(&confidence)
        }) {
            return Err(CoreError::InvalidInput(
                "Language confidence must be between 0 and 1".to_string(),
            ));
        }
        if transcript.end_ms < transcript.start_ms {
            return Err(CoreError::InvalidInput(
                "Transcript timestamps are invalid".to_string(),
            ));
        }
        self.handle_internal(
            &transcript.text,
            Some(transcript.language),
            cancel,
            on_words,
        )
    }
}

pub fn validate_audio_frame(frame: &AudioFrame<'_>) -> Result<()> {
    if frame.session_id == 0
        || frame.sample_rate_hz == 0
        || frame.channels == 0
        || frame.samples.is_empty()
        || frame.samples.len() > 1_000_000
    {
        return Err(CoreError::InvalidInput(
            "Audio frame IDs, format and bounded sample count are invalid".to_string(),
        ));
    }
    Ok(())
}
