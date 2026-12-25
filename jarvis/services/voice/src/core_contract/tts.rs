use super::{Language, SpeechEvent, SpeechRequest, TextToSpeech};
use crate::audio::{AudioData, CancellationToken, StreamingResampler};
use crate::contract::{Language as VoiceLanguage, TtsRequest};
use crate::error::{VoiceError, VoiceResult};
use crate::tts::TtsProvider;
use std::collections::HashMap;
use std::sync::Arc;

pub struct ContractTextToSpeech {
    provider: Arc<dyn TtsProvider>,
    chunk_frames: usize,
    active: HashMap<u64, ActiveSpeech>,
}

struct ActiveSpeech {
    cancel: CancellationToken,
    interruptible: bool,
}

impl ContractTextToSpeech {
    pub fn new(provider: Arc<dyn TtsProvider>) -> VoiceResult<Self> {
        Self::with_chunk_frames(provider, 3_200)
    }

    pub fn with_chunk_frames(
        provider: Arc<dyn TtsProvider>,
        chunk_frames: usize,
    ) -> VoiceResult<Self> {
        if chunk_frames == 0 || chunk_frames > 1_000_000 {
            return Err(VoiceError::InvalidConfig(
                "TTS chunk size must be between 1 and 1000000 frames".to_string(),
            ));
        }
        Ok(Self {
            provider,
            chunk_frames,
            active: HashMap::new(),
        })
    }

    pub fn cancel_interruptible(&mut self) {
        for active in self.active.values() {
            if active.interruptible {
                active.cancel.cancel();
            }
        }
    }
}

impl TextToSpeech for ContractTextToSpeech {
    fn speak(
        &mut self,
        request: SpeechRequest,
        cancel: &CancellationToken,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> VoiceResult<()> {
        if request.utterance_id == 0 || request.session_id == 0 {
            return Err(VoiceError::InvalidConfig(
                "utterance and session IDs must be non-zero".to_string(),
            ));
        }
        if request.text.trim().is_empty() {
            return Err(VoiceError::InvalidConfig(
                "TTS text is empty".to_string(),
            ));
        }
        let language = match request.language {
            Language::English => VoiceLanguage::English,
            Language::French => VoiceLanguage::French,
            Language::Unknown => {
                return Err(VoiceError::Language(
                    "TTS requires English or French".to_string(),
                ));
            }
        };
        if self.active.contains_key(&request.utterance_id) {
            return Err(VoiceError::QueueFull);
        }
        cancel.check()?;
        let utterance_id = request.utterance_id;
        let mut internal = TtsRequest::new(utterance_id, request.text, language);
        internal.voice = request.voice_id;
        internal.interrupt_previous = false;
        let local_cancel = cancel.child();
        self.active.insert(
            utterance_id,
            ActiveSpeech {
                cancel: local_cancel.clone(),
                interruptible: request.interruptible,
            },
        );
        sink(SpeechEvent::Started { utterance_id });
        let result = (|| {
            local_cancel.check()?;
            let mut converter = ChunkConverter::new(self.chunk_frames);
            self.provider.synthesize_streaming(
                &internal,
                &local_cancel,
                &mut |audio| {
                    local_cancel.check()?;
                    converter.push(audio, utterance_id, sink)
                },
            )?;
            local_cancel.check()?;
            converter.finish(utterance_id, sink)
        })();
        self.active.remove(&utterance_id);
        match result {
            Ok(()) => {
                sink(SpeechEvent::Finished { utterance_id });
                Ok(())
            }
            Err(VoiceError::Cancelled) => {
                sink(SpeechEvent::Cancelled { utterance_id });
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn cancel_speech(&mut self, utterance_id: u64) -> VoiceResult<()> {
        if let Some(active) = self.active.get(&utterance_id) {
            active.cancel.cancel();
        }
        Ok(())
    }
}

struct ChunkConverter {
    chunk_frames: usize,
    source_rate: Option<u32>,
    resampler: Option<StreamingResampler>,
    pending: Vec<f32>,
    sequence: u64,
    received_audio: bool,
}

impl ChunkConverter {
    fn new(chunk_frames: usize) -> Self {
        Self {
            chunk_frames,
            source_rate: None,
            resampler: None,
            pending: Vec::new(),
            sequence: 0,
            received_audio: false,
        }
    }

    fn push(
        &mut self,
        audio: AudioData,
        utterance_id: u64,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> VoiceResult<()> {
        audio.validate()?;
        if audio.samples.is_empty() {
            return Ok(());
        }
        if self.source_rate.is_some_and(|rate| rate != audio.sample_rate) {
            return Err(VoiceError::Tts(
                "streaming TTS changed sample rate within one utterance".to_string(),
            ));
        }
        self.source_rate = Some(audio.sample_rate);
        self.received_audio = true;
        let mono = audio.to_mono();
        let converted = if audio.sample_rate == 16_000 {
            mono
        } else {
            if self.resampler.is_none() {
                self.resampler = Some(StreamingResampler::new(audio.sample_rate, 16_000)?);
            }
            self.resampler
                .as_mut()
                .expect("streaming resampler initialized")
                .push(&mono)
        };
        self.emit(converted, utterance_id, sink);
        Ok(())
    }

    fn finish(
        &mut self,
        utterance_id: u64,
        sink: &mut dyn FnMut(SpeechEvent),
    ) -> VoiceResult<()> {
        if !self.received_audio {
            return Err(VoiceError::Tts(
                "streaming TTS produced no audio samples".to_string(),
            ));
        }
        let converted = self
            .resampler
            .as_mut()
            .map(|resampler| resampler.finish())
            .unwrap_or_default();
        self.emit(converted, utterance_id, sink);
        if !self.pending.is_empty() {
            let chunk = std::mem::take(&mut self.pending);
            self.emit_chunk(chunk, utterance_id, sink);
        }
        Ok(())
    }

    fn emit(
        &mut self,
        samples: Vec<f32>,
        utterance_id: u64,
        sink: &mut dyn FnMut(SpeechEvent),
    ) {
        self.pending.extend(samples);
        while self.pending.len() >= self.chunk_frames {
            let remainder = self.pending.split_off(self.chunk_frames);
            let chunk = std::mem::replace(&mut self.pending, remainder);
            self.emit_chunk(chunk, utterance_id, sink);
        }
    }

    fn emit_chunk(
        &mut self,
        chunk: Vec<f32>,
        utterance_id: u64,
        sink: &mut dyn FnMut(SpeechEvent),
    ) {
        let sequence = self.sequence;
        self.sequence += 1;
        sink(SpeechEvent::AudioChunk {
            utterance_id,
            sequence,
            sample_rate_hz: 16_000,
            channels: 1,
            pcm_i16: chunk.iter().map(|sample| float_to_i16(*sample)).collect(),
        });
    }
}

fn float_to_i16(sample: f32) -> i16 {
    if sample <= -1.0 {
        i16::MIN
    } else if sample >= 1.0 {
        i16::MAX
    } else {
        (sample * f32::from(i16::MAX)).round() as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioData;
    use crate::tts::{MockTtsProvider, TtsCapabilities};
    use std::sync::atomic::{AtomicBool, Ordering};

    fn request() -> SpeechRequest {
        SpeechRequest {
            utterance_id: 9,
            session_id: 7,
            text: "Bonjour Jarvis".to_string(),
            language: Language::French,
            voice_id: None,
            interruptible: true,
        }
    }

    #[test]
    fn complete_audio_becomes_ordered_canonical_pcm_chunks() {
        let mut adapter = ContractTextToSpeech::new(Arc::new(MockTtsProvider::default())).unwrap();
        let mut events = Vec::new();
        adapter
            .speak(request(), &CancellationToken::new(), &mut |event| {
                events.push(event);
            })
            .unwrap();
        assert!(matches!(events.first(), Some(SpeechEvent::Started { utterance_id: 9 })));
        assert!(matches!(events.last(), Some(SpeechEvent::Finished { utterance_id: 9 })));
        let chunks: Vec<&SpeechEvent> = events
            .iter()
            .filter(|event| matches!(event, SpeechEvent::AudioChunk { .. }))
            .collect();
        assert!(chunks.len() >= 2);
        for (sequence, event) in chunks.iter().enumerate() {
            let SpeechEvent::AudioChunk {
                utterance_id,
                sequence: actual_sequence,
                sample_rate_hz,
                channels,
                pcm_i16,
            } = event
            else {
                unreachable!()
            };
            assert_eq!(*utterance_id, 9);
            assert_eq!(*actual_sequence, sequence as u64);
            assert_eq!(*sample_rate_hz, 16_000);
            assert_eq!(*channels, 1);
            assert!(!pcm_i16.is_empty());
        }
    }

    struct IncrementalTts {
        first_emitted: Arc<AtomicBool>,
        samples: Vec<f32>,
    }

    impl TtsProvider for IncrementalTts {
        fn name(&self) -> &str {
            "incremental-test-tts"
        }

        fn capabilities(&self) -> TtsCapabilities {
            TtsCapabilities {
                offline: true,
                streaming: true,
            }
        }

        fn supported_languages(&self) -> Vec<VoiceLanguage> {
            vec![VoiceLanguage::French]
        }

        fn synthesize(
            &self,
            _request: &TtsRequest,
            _cancel: &CancellationToken,
        ) -> VoiceResult<AudioData> {
            Ok(AudioData::mono(self.samples.clone(), 22_050))
        }

        fn synthesize_streaming(
            &self,
            _request: &TtsRequest,
            _cancel: &CancellationToken,
            on_chunk: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
        ) -> VoiceResult<()> {
            for chunk in self.samples.chunks(2_048) {
                on_chunk(AudioData::mono(chunk.to_vec(), 22_050))?;
                if !self.first_emitted.load(Ordering::Acquire) {
                    return Err(VoiceError::Tts(
                        "first audio was buffered until synthesis returned".to_string(),
                    ));
                }
            }
            Ok(())
        }
    }

    #[test]
    fn incremental_provider_emits_early_and_matches_complete_audio() {
        let samples: Vec<f32> = (0..8_000)
            .map(|index| (index as f32 / 97.0).sin() * 0.25)
            .collect();
        let first_emitted = Arc::new(AtomicBool::new(false));
        let provider = Arc::new(IncrementalTts {
            first_emitted: Arc::clone(&first_emitted),
            samples: samples.clone(),
        });
        let mut adapter = ContractTextToSpeech::with_chunk_frames(provider, 1_000).unwrap();
        let flag = Arc::clone(&first_emitted);
        let mut streaming_pcm = Vec::new();
        adapter
            .speak(request(), &CancellationToken::new(), &mut |event| {
                if let SpeechEvent::AudioChunk { pcm_i16, .. } = event {
                    flag.store(true, Ordering::Release);
                    streaming_pcm.extend(pcm_i16);
                }
            })
            .unwrap();

        struct CompleteTts(Vec<f32>);
        impl TtsProvider for CompleteTts {
            fn name(&self) -> &str {
                "complete-test-tts"
            }

            fn capabilities(&self) -> TtsCapabilities {
                TtsCapabilities {
                    offline: true,
                    streaming: false,
                }
            }

            fn supported_languages(&self) -> Vec<VoiceLanguage> {
                vec![VoiceLanguage::French]
            }

            fn synthesize(
                &self,
                _request: &TtsRequest,
                _cancel: &CancellationToken,
            ) -> VoiceResult<AudioData> {
                Ok(AudioData::mono(self.0.clone(), 22_050))
            }
        }

        let mut complete = ContractTextToSpeech::with_chunk_frames(
            Arc::new(CompleteTts(samples)),
            1_000,
        )
        .unwrap();
        let mut complete_pcm = Vec::new();
        complete
            .speak(request(), &CancellationToken::new(), &mut |event| {
                if let SpeechEvent::AudioChunk { pcm_i16, .. } = event {
                    complete_pcm.extend(pcm_i16);
                }
            })
            .unwrap();
        assert_eq!(streaming_pcm, complete_pcm);
        assert!(streaming_pcm.iter().any(|sample| *sample != 0));
    }

    struct CancelDuringSynthesis;

    impl TtsProvider for CancelDuringSynthesis {
        fn name(&self) -> &str {
            "cancel-during-synthesis"
        }

        fn capabilities(&self) -> TtsCapabilities {
            TtsCapabilities {
                offline: true,
                streaming: false,
            }
        }

        fn supported_languages(&self) -> Vec<VoiceLanguage> {
            vec![VoiceLanguage::French]
        }

        fn synthesize(
            &self,
            _request: &TtsRequest,
            cancel: &CancellationToken,
        ) -> VoiceResult<AudioData> {
            cancel.cancel();
            Err(VoiceError::Cancelled)
        }
    }

    #[test]
    fn cancellation_has_an_explicit_event() {
        let mut adapter = ContractTextToSpeech::new(Arc::new(CancelDuringSynthesis)).unwrap();
        let mut events = Vec::new();
        adapter
            .speak(request(), &CancellationToken::new(), &mut |event| {
                events.push(event);
            })
            .unwrap();
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], SpeechEvent::Started { utterance_id: 9 }));
        assert!(matches!(events[1], SpeechEvent::Cancelled { utterance_id: 9 }));
    }

}
