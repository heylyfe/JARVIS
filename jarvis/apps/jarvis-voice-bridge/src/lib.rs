//! Wires JARVIS Core to the voice subsystem through `JARVIS-VOICE-CONTRACT 1`.
//!
//! Core keeps its own dependency-free voice traits (`jarvis_core::voice`). This
//! crate implements them on top of the `lyfe-voice` JSONL stdio worker transport,
//! so the GPL TinyASR and eSpeak NG providers stay in separate, optional worker
//! processes and are never linked into Core or into this crate.
//!
//! The bridge owns three adaptations:
//! - Core [`CancelToken`] -> voice [`CancellationToken`] (shared, live view).
//! - Voice errors <-> [`CoreError`], with `timeout`, `busy` and `cancelled`
//!   round-tripping exactly through the canonical [`ErrorCategory`].
//! - Canonical wire types <-> Core voice types (identical shapes, separate crates).

use std::time::{Duration, Instant};

use jarvis_core::{
    voice::{
        AudioFrame as CoreAudioFrame, SpeechEvent as CoreSpeechEvent,
        SpeechRequest as CoreSpeechRequest, SpeechToText as CoreSpeechToText,
        TextToSpeech as CoreTextToSpeech, TranscriptionEvent as CoreTranscriptionEvent,
        TranscriptionResult as CoreTranscriptionResult, VoiceSession as CoreVoiceSession,
    },
    CancelToken, CoreError, JarvisCore, Language as CoreLanguage, Result, TurnResult,
};
use lyfe_voice::{
    audio::CancellationToken,
    core_contract::{
        AudioFrame, ContractError, ErrorCategory, Language, ProcessSpeechToText,
        ProcessTextToSpeech, SpeechEvent, SpeechRequest, SpeechToText, TextToSpeech,
        TranscriptionEvent, TranscriptionResult, VoiceSession, WorkerProcessConfig,
        CORE_CONTRACT_ID,
    },
    error::VoiceError,
};
use serde::Serialize;

pub use lyfe_voice::core_contract::CORE_CONTRACT_ID as CONTRACT_ID;

/// Live view of a Core token: cancelling the Core token is observed by every
/// voice-side check, including the worker transport's 20 ms poll loop, which
/// then kills the worker process.
pub fn voice_cancellation(token: &CancelToken) -> CancellationToken {
    let token = token.clone();
    CancellationToken::from_check(move || token.is_cancelled())
}

/// Canonical category for a Core error, as reported to the voice UI.
pub fn core_error_category(error: &CoreError) -> ErrorCategory {
    match error {
        CoreError::Cancelled => ErrorCategory::Cancelled,
        CoreError::Timeout(_) => ErrorCategory::Timeout,
        CoreError::Busy(_) => ErrorCategory::Busy,
        CoreError::LanguageRequired => ErrorCategory::Language,
        _ => ErrorCategory::Internal,
    }
}

/// Canonical contract error for a Core error.
pub fn contract_error_from_core(
    session_id: u64,
    segment_id: Option<u64>,
    error: &CoreError,
) -> ContractError {
    ContractError::new(
        session_id,
        segment_id,
        core_error_category(error),
        error.to_string(),
    )
}

/// Core error for a canonical contract error.
///
/// `cancelled`, `timeout`, `busy` and `language` map to dedicated Core
/// variants and round-trip. `audio`, `asr`, `tts` and `internal` have no Core
/// counterpart; they become [`CoreError::Internal`] with the category kept as a
/// `voice <category>:` message prefix so the UI still sees which stage failed.
pub fn core_error_from_contract(error: ContractError) -> CoreError {
    match error.category {
        ErrorCategory::Cancelled => CoreError::Cancelled,
        ErrorCategory::Timeout => CoreError::Timeout(error.message),
        ErrorCategory::Busy => CoreError::Busy(error.message),
        ErrorCategory::Language => CoreError::LanguageRequired,
        other => CoreError::Internal(format!("voice {}: {}", other.as_str(), error.message)),
    }
}

/// Core error for a voice-side error.
pub fn core_error_from_voice(
    session_id: u64,
    segment_id: Option<u64>,
    error: &VoiceError,
) -> CoreError {
    core_error_from_contract(ContractError::from_voice(session_id, segment_id, error))
}

fn to_voice_language(language: CoreLanguage) -> Language {
    match language {
        CoreLanguage::English => Language::English,
        CoreLanguage::French => Language::French,
        CoreLanguage::Unknown => Language::Unknown,
    }
}

fn to_core_language(language: Language) -> CoreLanguage {
    match language {
        Language::English => CoreLanguage::English,
        Language::French => CoreLanguage::French,
        Language::Unknown => CoreLanguage::Unknown,
    }
}

fn to_core_transcript(value: TranscriptionResult) -> CoreTranscriptionResult {
    CoreTranscriptionResult {
        session_id: value.session_id,
        segment_id: value.segment_id,
        text: value.text,
        language: to_core_language(value.language),
        language_confidence: value.language_confidence,
        is_final: value.is_final,
        start_ms: value.start_ms,
        end_ms: value.end_ms,
    }
}

fn to_core_transcription_event(event: TranscriptionEvent) -> CoreTranscriptionEvent {
    match event {
        TranscriptionEvent::Partial(result) => {
            CoreTranscriptionEvent::Partial(to_core_transcript(result))
        }
        TranscriptionEvent::Final(result) => {
            CoreTranscriptionEvent::Final(to_core_transcript(result))
        }
        TranscriptionEvent::Cancelled {
            session_id,
            segment_id,
        } => CoreTranscriptionEvent::Cancelled {
            session_id,
            segment_id,
        },
        TranscriptionEvent::Error {
            session_id,
            segment_id,
            category,
            message,
        } => CoreTranscriptionEvent::Error {
            session_id,
            segment_id,
            category,
            message,
        },
    }
}

fn to_core_speech_event(event: SpeechEvent) -> CoreSpeechEvent {
    match event {
        SpeechEvent::Started { utterance_id } => CoreSpeechEvent::Started { utterance_id },
        SpeechEvent::AudioChunk {
            utterance_id,
            sequence,
            sample_rate_hz,
            channels,
            pcm_i16,
        } => CoreSpeechEvent::AudioChunk {
            utterance_id,
            sequence,
            sample_rate_hz,
            channels,
            pcm_i16,
        },
        SpeechEvent::Finished { utterance_id } => CoreSpeechEvent::Finished { utterance_id },
        SpeechEvent::Cancelled { utterance_id } => CoreSpeechEvent::Cancelled { utterance_id },
    }
}

/// Core [`CoreSpeechToText`] backed by a separate ASR worker process
/// (for example `tinyasr-worker`), one process per session.
pub struct WorkerSpeechToText {
    inner: ProcessSpeechToText,
}

impl WorkerSpeechToText {
    pub fn new(config: WorkerProcessConfig) -> Self {
        Self {
            inner: ProcessSpeechToText::new(config),
        }
    }
}

impl CoreSpeechToText for WorkerSpeechToText {
    fn start_session(&mut self, session: CoreVoiceSession, cancel: &CancelToken) -> Result<()> {
        let session_id = session.session_id;
        self.inner
            .start_session(
                VoiceSession {
                    session_id,
                    requested_language: session.requested_language.map(to_voice_language),
                    streaming: session.streaming,
                    wake_word_enabled: session.wake_word_enabled,
                    push_to_talk: session.push_to_talk,
                },
                &voice_cancellation(cancel),
            )
            .map_err(|error| core_error_from_voice(session_id, None, &error))
    }

    fn push_audio(
        &mut self,
        frame: CoreAudioFrame<'_>,
        cancel: &CancelToken,
    ) -> Result<Vec<CoreTranscriptionEvent>> {
        jarvis_core::voice::validate_audio_frame(&frame)?;
        let session_id = frame.session_id;
        self.inner
            .push_audio(
                AudioFrame {
                    session_id,
                    sequence: frame.sequence,
                    timestamp_ms: frame.timestamp_ms,
                    sample_rate_hz: frame.sample_rate_hz,
                    channels: frame.channels,
                    samples: frame.samples,
                },
                &voice_cancellation(cancel),
            )
            .map(|events| {
                events
                    .into_iter()
                    .map(to_core_transcription_event)
                    .collect()
            })
            .map_err(|error| core_error_from_voice(session_id, None, &error))
    }

    fn finish_session(
        &mut self,
        session_id: u64,
        cancel: &CancelToken,
    ) -> Result<Vec<CoreTranscriptionEvent>> {
        self.inner
            .finish_session(session_id, &voice_cancellation(cancel))
            .map(|events| {
                events
                    .into_iter()
                    .map(to_core_transcription_event)
                    .collect()
            })
            .map_err(|error| core_error_from_voice(session_id, None, &error))
    }

    fn cancel_session(&mut self, session_id: u64) -> Result<()> {
        self.inner
            .cancel_session(session_id)
            .map_err(|error| core_error_from_voice(session_id, None, &error))
    }
}

/// Core [`CoreTextToSpeech`] backed by a separate TTS worker process
/// (for example `espeak-ng-worker`), one process per utterance. Chunks reach
/// the sink as the worker flushes them, not after synthesis completes.
pub struct WorkerTextToSpeech {
    inner: ProcessTextToSpeech,
}

impl WorkerTextToSpeech {
    pub fn new(config: WorkerProcessConfig) -> Self {
        Self {
            inner: ProcessTextToSpeech::new(config),
        }
    }
}

impl CoreTextToSpeech for WorkerTextToSpeech {
    fn speak(
        &mut self,
        request: CoreSpeechRequest,
        cancel: &CancelToken,
        sink: &mut dyn FnMut(CoreSpeechEvent),
    ) -> Result<()> {
        let session_id = request.session_id;
        self.inner
            .speak(
                SpeechRequest {
                    utterance_id: request.utterance_id,
                    session_id,
                    text: request.text,
                    language: to_voice_language(request.language),
                    voice_id: request.voice_id,
                    interruptible: request.interruptible,
                },
                &voice_cancellation(cancel),
                &mut |event| sink(to_core_speech_event(event)),
            )
            .map_err(|error| core_error_from_voice(session_id, None, &error))
    }

    fn cancel_speech(&mut self, utterance_id: u64) -> Result<()> {
        self.inner
            .cancel_speech(utterance_id)
            .map_err(|error| core_error_from_voice(0, None, &error))
    }
}

/// Per-stage timings for one spoken turn. All durations are wall-clock.
#[derive(Clone, Debug, Default, Serialize)]
pub struct VoiceTurnTimings {
    pub asr_start_ms: f64,
    pub asr_push_ms: f64,
    pub asr_finish_ms: f64,
    pub core_turn_ms: f64,
    pub tts_first_chunk_ms: Option<f64>,
    pub tts_total_ms: f64,
    pub end_to_end_ms: f64,
}

/// Outcome of [`run_voice_turn`].
#[derive(Debug)]
pub struct VoiceTurn {
    pub transcript: CoreTranscriptionResult,
    pub turn: TurnResult,
    pub speech_language: CoreLanguage,
    pub speech_chunks: usize,
    pub speech_sample_rate_hz: Option<u32>,
    pub speech_pcm: Vec<i16>,
    pub speech_finished: bool,
    pub timings: VoiceTurnTimings,
}

/// Settings for one push-to-talk style turn.
#[derive(Clone, Debug)]
pub struct VoiceTurnRequest {
    pub session_id: u64,
    pub utterance_id: u64,
    pub requested_language: Option<CoreLanguage>,
    /// Frame size in samples (mono 16 kHz). 160 = 10 ms.
    pub frame_samples: usize,
}

impl Default for VoiceTurnRequest {
    fn default() -> Self {
        Self {
            session_id: 1,
            utterance_id: 1,
            requested_language: None,
            frame_samples: 160,
        }
    }
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

/// Runs one spoken turn: mono 16 kHz PCM -> ASR worker -> Core -> TTS worker.
///
/// Only the first non-empty final transcript is routed; partials never reach
/// Core. An ASR `Error` event is surfaced as a Core error, never as an empty
/// command. The same Core token governs every stage, so cancelling it stops the
/// active worker or model request.
pub fn run_voice_turn(
    core: &mut JarvisCore,
    stt: &mut dyn CoreSpeechToText,
    tts: &mut dyn CoreTextToSpeech,
    request: &VoiceTurnRequest,
    pcm_16k_mono: &[i16],
    cancel: &CancelToken,
) -> Result<VoiceTurn> {
    if request.frame_samples == 0 || pcm_16k_mono.is_empty() {
        return Err(CoreError::InvalidInput(
            "voice turn needs audio and a positive frame size".to_string(),
        ));
    }
    let session_id = request.session_id;
    let mut timings = VoiceTurnTimings::default();
    let started = Instant::now();

    let stage = Instant::now();
    stt.start_session(
        CoreVoiceSession {
            session_id,
            requested_language: request.requested_language,
            streaming: true,
            wake_word_enabled: false,
            push_to_talk: true,
        },
        cancel,
    )?;
    timings.asr_start_ms = millis(stage.elapsed());

    let mut events = Vec::new();
    let stage = Instant::now();
    let pushed = (|| {
        for (index, chunk) in pcm_16k_mono.chunks(request.frame_samples).enumerate() {
            let sequence = index as u64 + 1;
            events.extend(stt.push_audio(
                CoreAudioFrame {
                    session_id,
                    sequence,
                    timestamp_ms: (index * request.frame_samples) as u64 * 1_000 / 16_000,
                    sample_rate_hz: 16_000,
                    channels: 1,
                    samples: chunk,
                },
                cancel,
            )?);
        }
        Ok(())
    })();
    if let Err(error) = pushed {
        let _ = stt.cancel_session(session_id);
        return Err(error);
    }
    timings.asr_push_ms = millis(stage.elapsed());
    let stage = Instant::now();
    events.extend(stt.finish_session(session_id, cancel)?);
    timings.asr_finish_ms = millis(stage.elapsed());

    let transcript = merge_final_transcripts(session_id, events)?;

    let stage = Instant::now();
    let turn = core.handle_transcription(&transcript, cancel)?;
    timings.core_turn_ms = millis(stage.elapsed());

    let speech_language = if turn.language.is_supported() {
        turn.language
    } else {
        transcript.language
    };
    let stage = Instant::now();
    let mut speech_chunks = 0;
    let mut speech_pcm = Vec::new();
    let mut speech_sample_rate_hz = None;
    let mut speech_finished = false;
    let mut first_chunk = None;
    tts.speak(
        CoreSpeechRequest {
            utterance_id: request.utterance_id,
            session_id,
            text: turn.response.clone(),
            language: speech_language,
            voice_id: None,
            interruptible: true,
        },
        cancel,
        &mut |event| match event {
            CoreSpeechEvent::AudioChunk {
                sample_rate_hz,
                pcm_i16,
                ..
            } => {
                if first_chunk.is_none() {
                    first_chunk = Some(stage.elapsed());
                }
                speech_chunks += 1;
                speech_sample_rate_hz.get_or_insert(sample_rate_hz);
                speech_pcm.extend_from_slice(&pcm_i16);
            }
            CoreSpeechEvent::Finished { .. } => speech_finished = true,
            _ => {}
        },
    )?;
    timings.tts_total_ms = millis(stage.elapsed());
    timings.tts_first_chunk_ms = first_chunk.map(millis);
    timings.end_to_end_ms = millis(started.elapsed());

    Ok(VoiceTurn {
        transcript,
        turn,
        speech_language,
        speech_chunks,
        speech_sample_rate_hz,
        speech_pcm,
        speech_finished,
        timings,
    })
}

/// Collapses one push-to-talk session into a single Core command.
///
/// The ASR worker's VAD can split one utterance into several segments, each
/// with its own final. Routing only the first would silently drop the rest of
/// what the person said, and routing each separately would run several Core
/// turns for one press. Non-empty finals are therefore joined in segment order:
/// the result keeps the first segment ID, spans first start to last end, and
/// keeps the language only when every segment agrees (otherwise `unknown`,
/// which Core refuses). The lowest supplied confidence is kept. An `Error` or
/// `Cancelled` event fails the whole turn; partials are ignored.
pub fn merge_final_transcripts(
    session_id: u64,
    events: Vec<CoreTranscriptionEvent>,
) -> Result<CoreTranscriptionResult> {
    let mut finals: Vec<CoreTranscriptionResult> = Vec::new();
    for event in events {
        match event {
            CoreTranscriptionEvent::Final(result) => {
                if result.session_id != session_id {
                    return Err(CoreError::InvalidInput(
                        "ASR worker returned a transcript for another session".to_string(),
                    ));
                }
                if finals
                    .iter()
                    .any(|seen| seen.segment_id == result.segment_id)
                {
                    return Err(CoreError::InvalidInput(format!(
                        "ASR worker sent a duplicate final for segment {}",
                        result.segment_id
                    )));
                }
                if !result.text.trim().is_empty() {
                    finals.push(result);
                }
            }
            CoreTranscriptionEvent::Error {
                category, message, ..
            } => {
                return Err(core_error_from_contract(ContractError::new(
                    session_id,
                    None,
                    parse_category(&category),
                    message,
                )));
            }
            CoreTranscriptionEvent::Cancelled { .. } => return Err(CoreError::Cancelled),
            CoreTranscriptionEvent::Partial(_) => {}
        }
    }
    finals.sort_by_key(|result| result.segment_id);
    let mut iter = finals.into_iter();
    let mut merged = iter.next().ok_or_else(|| {
        CoreError::Internal("voice asr: no non-empty final transcript".to_string())
    })?;
    merged.text = merged.text.trim().to_string();
    for next in iter {
        merged.text.push(' ');
        merged.text.push_str(next.text.trim());
        merged.end_ms = merged.end_ms.max(next.end_ms);
        if next.language != merged.language {
            merged.language = CoreLanguage::Unknown;
        }
        merged.language_confidence = match (merged.language_confidence, next.language_confidence) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    Ok(merged)
}

fn parse_category(category: &str) -> ErrorCategory {
    serde_json::from_value(serde_json::Value::String(category.to_string()))
        .unwrap_or(ErrorCategory::Internal)
}

/// Guard against silent contract drift between the two crates.
pub fn contract_ids_match() -> bool {
    CORE_CONTRACT_ID == "JARVIS-VOICE-CONTRACT 1"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_busy_and_cancelled_round_trip_core_contract_core() {
        for error in [
            CoreError::Timeout("deadline".to_string()),
            CoreError::Busy("session active".to_string()),
            CoreError::Cancelled,
        ] {
            let contract = contract_error_from_core(7, Some(3), &error);
            assert_eq!(contract.category.as_str(), error.category());
            let wire = serde_json::to_string(&contract).unwrap();
            let decoded: ContractError = serde_json::from_str(&wire).unwrap();
            assert_eq!(core_error_from_contract(decoded), error);
        }
    }

    #[test]
    fn timeout_busy_and_cancelled_round_trip_voice_core_voice() {
        for (voice, category) in [
            (VoiceError::Timeout("deadline".to_string()), "timeout"),
            (VoiceError::QueueFull, "busy"),
            (VoiceError::Cancelled, "cancelled"),
        ] {
            let core = core_error_from_voice(7, None, &voice);
            assert_eq!(core.category(), category);
            let back = contract_error_from_core(7, None, &core).into_voice_error();
            assert_eq!(
                std::mem::discriminant(&back),
                std::mem::discriminant(&voice)
            );
        }
    }

    #[test]
    fn non_core_voice_categories_stay_visible() {
        let error = core_error_from_voice(1, None, &VoiceError::Asr("decoder failed".into()));
        let CoreError::Internal(message) = &error else {
            panic!("unexpected {error:?}")
        };
        assert!(message.starts_with("voice asr: "), "{message}");
        assert!(message.contains("decoder failed"), "{message}");
        assert_eq!(
            core_error_from_voice(1, None, &VoiceError::Language("unknown".into())),
            CoreError::LanguageRequired
        );
    }

    #[test]
    fn core_token_cancellation_is_seen_by_voice_token() {
        let core = CancelToken::new();
        let voice = voice_cancellation(&core);
        assert!(!voice.is_cancelled());
        core.cancel();
        assert!(voice.is_cancelled());
        assert!(matches!(voice.check(), Err(VoiceError::Cancelled)));
    }

    fn final_event(
        segment_id: u64,
        text: &str,
        language: CoreLanguage,
        start: u64,
        end: u64,
    ) -> CoreTranscriptionEvent {
        CoreTranscriptionEvent::Final(CoreTranscriptionResult {
            session_id: 7,
            segment_id,
            text: text.to_string(),
            language,
            language_confidence: None,
            is_final: true,
            start_ms: start,
            end_ms: end,
        })
    }

    #[test]
    fn vad_segments_join_into_one_command() {
        let merged = merge_final_transcripts(
            7,
            vec![
                final_event(2, " world ", CoreLanguage::English, 900, 1500),
                final_event(1, "hello", CoreLanguage::English, 100, 800),
                final_event(3, "  ", CoreLanguage::English, 1600, 1700),
            ],
        )
        .unwrap();
        assert_eq!(merged.text, "hello world");
        assert_eq!(
            (merged.segment_id, merged.start_ms, merged.end_ms),
            (1, 100, 1500)
        );
        assert_eq!(merged.language, CoreLanguage::English);
    }

    #[test]
    fn mixed_language_segments_become_unknown() {
        let merged = merge_final_transcripts(
            7,
            vec![
                final_event(1, "hello", CoreLanguage::English, 0, 1),
                final_event(2, "bonjour", CoreLanguage::French, 2, 3),
            ],
        )
        .unwrap();
        assert_eq!(merged.language, CoreLanguage::Unknown);
    }

    #[test]
    fn duplicate_finals_errors_and_empty_sessions_fail_closed() {
        assert!(merge_final_transcripts(
            7,
            vec![
                final_event(1, "a", CoreLanguage::English, 0, 1),
                final_event(1, "b", CoreLanguage::English, 0, 1),
            ],
        )
        .is_err());
        let error = merge_final_transcripts(
            7,
            vec![CoreTranscriptionEvent::Error {
                session_id: 7,
                segment_id: None,
                category: "busy".to_string(),
                message: "queue full".to_string(),
            }],
        )
        .unwrap_err();
        assert!(matches!(error, CoreError::Busy(_)));
        assert!(merge_final_transcripts(7, Vec::new()).is_err());
    }

    #[test]
    fn contract_ids_agree() {
        assert!(contract_ids_match());
    }
}
