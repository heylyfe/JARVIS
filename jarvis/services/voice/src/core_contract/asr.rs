use super::{
    AudioFrame, SpeechToText, TranscriptionEvent, TranscriptionResult, VoiceSession,
    requested_voice_language, transcription_error, validate_audio_frame,
    validate_final_transcription,
};
use crate::asr::AsrProvider;
use crate::audio::{AudioData, CancellationToken};
use crate::contract::Language as VoiceLanguage;
use crate::error::{VoiceError, VoiceResult};
use crate::vad::{AudioSegment, VadConfig, VadEvent, VadSegmenter};
use std::collections::HashMap;
use std::sync::Arc;

pub struct ContractSpeechToText {
    provider: Arc<dyn AsrProvider>,
    vad_config: VadConfig,
    sessions: HashMap<u64, SessionState>,
}

struct SessionState {
    requested_language: VoiceLanguage,
    streaming: bool,
    vad: VadSegmenter,
    next_sequence: Option<u64>,
    cancel: CancellationToken,
}

impl ContractSpeechToText {
    pub fn new(provider: Arc<dyn AsrProvider>, vad_config: VadConfig) -> VoiceResult<Self> {
        vad_config.validate()?;
        if vad_config.sample_rate != 16_000 {
            return Err(VoiceError::InvalidConfig(
                "the canonical audio contract requires 16000 Hz VAD configuration".to_string(),
            ));
        }
        Ok(Self {
            provider,
            vad_config,
            sessions: HashMap::new(),
        })
    }

    pub fn with_defaults(provider: Arc<dyn AsrProvider>) -> VoiceResult<Self> {
        Self::new(provider, VadConfig::default())
    }
}

impl SpeechToText for ContractSpeechToText {
    fn start_session(
        &mut self,
        session: VoiceSession,
        cancel: &CancellationToken,
    ) -> VoiceResult<()> {
        cancel.check()?;
        if session.session_id == 0 {
            return Err(VoiceError::InvalidConfig(
                "session_id must be non-zero".to_string(),
            ));
        }
        if self.sessions.contains_key(&session.session_id) {
            return Err(VoiceError::QueueFull);
        }
        let state = SessionState {
            requested_language: requested_voice_language(session.requested_language),
            streaming: session.streaming,
            vad: VadSegmenter::new(self.vad_config.clone())?,
            next_sequence: None,
            cancel: cancel.child(),
        };
        self.sessions.insert(session.session_id, state);
        Ok(())
    }

    fn push_audio(
        &mut self,
        frame: AudioFrame<'_>,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        validate_audio_frame(&frame)?;
        cancel.check()?;
        let provider = self.provider.as_ref();
        let state = self
            .sessions
            .get_mut(&frame.session_id)
            .ok_or_else(|| VoiceError::InvalidConfig("unknown voice session".to_string()))?;
        state.cancel.check()?;
        if state
            .next_sequence
            .is_some_and(|previous| frame.sequence <= previous)
        {
            return Err(VoiceError::InvalidConfig(
                "audio sequence numbers must increase strictly within a session".to_string(),
            ));
        }
        let samples: Vec<f32> = frame
            .samples
            .iter()
            .map(|sample| f32::from(*sample) / 32_768.0)
            .collect();
        let audio = AudioData::new(samples, frame.sample_rate_hz, frame.channels)?
            .resampled(16_000)?;
        let mono = audio.to_mono();
        state.next_sequence = Some(frame.sequence);
        let events = state.vad.push(&mono);
        Ok(process_vad_events(
            provider,
            frame.session_id,
            state,
            events,
        ))
    }

    fn finish_session(
        &mut self,
        session_id: u64,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        cancel.check()?;
        let mut state = self
            .sessions
            .remove(&session_id)
            .ok_or_else(|| VoiceError::InvalidConfig("unknown voice session".to_string()))?;
        state.cancel.check()?;
        let events = state.vad.finish();
        Ok(process_vad_events(
            self.provider.as_ref(),
            session_id,
            &mut state,
            events,
        ))
    }

    fn cancel_session(&mut self, session_id: u64) -> VoiceResult<()> {
        if let Some(state) = self.sessions.remove(&session_id) {
            state.cancel.cancel();
        }
        Ok(())
    }
}

fn process_vad_events(
    provider: &dyn AsrProvider,
    session_id: u64,
    state: &mut SessionState,
    events: Vec<VadEvent>,
) -> Vec<TranscriptionEvent> {
    let mut output = Vec::new();
    for event in events {
        if let VadEvent::SegmentReady(segment) = event {
            output.extend(transcribe_segment(provider, session_id, state, segment));
        }
    }
    output
}

fn transcribe_segment(
    provider: &dyn AsrProvider,
    session_id: u64,
    state: &SessionState,
    segment: AudioSegment,
) -> Vec<TranscriptionEvent> {
    let segment_id = segment.id;
    let mut events = Vec::new();
    let streaming = state.streaming;
    let result = {
        let mut on_partial = |value| {
            if !streaming {
                return;
            }
            match TranscriptionResult::from_voice(value, session_id) {
                Ok(transcript) => events.push(TranscriptionEvent::Partial(transcript)),
                Err(error) => {
                    events.push(transcription_error(session_id, Some(segment_id), &error));
                }
            }
        };
        provider.transcribe(
            &segment,
            state.requested_language,
            &state.cancel,
            &mut on_partial,
        )
    };
    match result {
        Ok(value) => {
            let converted = TranscriptionResult::from_voice(value, session_id)
                .and_then(|transcript| {
                    validate_final_transcription(&transcript)?;
                    Ok(transcript)
                });
            match converted {
                Ok(transcript) => events.push(TranscriptionEvent::Final(transcript)),
                Err(error) => {
                    events.push(transcription_error(session_id, Some(segment_id), &error));
                }
            }
        }
        Err(VoiceError::Cancelled) => {
            events.push(TranscriptionEvent::Cancelled {
                session_id,
                segment_id,
            });
        }
        Err(error) => events.push(transcription_error(session_id, Some(segment_id), &error)),
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::MockAsrProvider;
    use crate::core_contract::Language;

    fn session() -> VoiceSession {
        VoiceSession {
            session_id: 7,
            requested_language: Some(Language::French),
            streaming: true,
            wake_word_enabled: false,
            push_to_talk: true,
        }
    }

    #[test]
    fn sequenced_frames_produce_partial_and_final_events() {
        let provider = Arc::new(MockAsrProvider::new(
            "Bonjour Jarvis",
            VoiceLanguage::French,
        ));
        let mut adapter = ContractSpeechToText::with_defaults(provider).unwrap();
        let cancel = CancellationToken::new();
        adapter.start_session(session(), &cancel).unwrap();
        let samples = vec![8_192_i16; 160];
        let mut events = Vec::new();
        for sequence in 1..=100 {
            let frame = AudioFrame {
                session_id: 7,
                sequence,
                timestamp_ms: sequence * 10,
                sample_rate_hz: 16_000,
                channels: 1,
                samples: &samples,
            };
            events.extend(adapter.push_audio(frame, &cancel).unwrap());
        }
        events.extend(adapter.finish_session(7, &cancel).unwrap());
        assert!(events.iter().any(|event| matches!(event, TranscriptionEvent::Partial(_))));
        let final_event = events
            .iter()
            .find(|event| matches!(event, TranscriptionEvent::Final(_)))
            .unwrap();
        let TranscriptionEvent::Final(transcript) = final_event else {
            unreachable!()
        };
        assert_eq!(transcript.session_id, 7);
        assert_eq!(transcript.language, Language::French);
        assert_eq!(transcript.text, "Bonjour Jarvis");
    }

    #[test]
    fn duplicate_sequences_and_unknown_sessions_are_rejected() {
        let provider = Arc::new(MockAsrProvider::new("test", VoiceLanguage::English));
        let mut adapter = ContractSpeechToText::with_defaults(provider).unwrap();
        let cancel = CancellationToken::new();
        adapter.start_session(session(), &cancel).unwrap();
        let samples = [0_i16; 160];
        let frame = AudioFrame {
            session_id: 7,
            sequence: 4,
            timestamp_ms: 0,
            sample_rate_hz: 16_000,
            channels: 1,
            samples: &samples,
        };
        adapter.push_audio(frame, &cancel).unwrap();
        assert!(adapter.push_audio(frame, &cancel).is_err());
        adapter.cancel_session(7).unwrap();
        assert!(adapter.finish_session(7, &cancel).is_err());
    }
}
