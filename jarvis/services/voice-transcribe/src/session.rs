use lyfe_voice::audio::CancellationToken;
use lyfe_voice::core_contract::{
    validate_audio_frame, AudioFrame, Language, SpeechToText, TranscriptionEvent,
    TranscriptionResult, VoiceSession,
};
use lyfe_voice::error::{VoiceError, VoiceResult};
use std::ops::Range;

const SAMPLE_RATE: usize = 16_000;
const MAX_RECORDING: usize = 60 * SAMPLE_RATE;
const MAX_CHUNK: usize = 30 * SAMPLE_RATE;
const PADDING: usize = SAMPLE_RATE / 5;

pub trait SpeechEngine: Send {
    /// Speech ranges in time order, each at most `max_samples` long.
    fn find_speech(&mut self, pcm: &[f32], max_samples: usize)
        -> Result<Vec<Range<usize>>, String>;
    fn transcribe(&mut self, pcm: &[f32], language: &str) -> Result<String, String>;
}

/// Handles one push-to-talk recording at a time. The whole recording is kept
/// until `finish_session`, so the speech model sees complete sentences.
pub struct Worker<E> {
    engine: E,
    active: Option<Active>,
}

struct Active {
    id: u64,
    language: Language,
    last_sequence: Option<u64>,
    pcm: Vec<f32>,
}

impl<E: SpeechEngine> Worker<E> {
    pub fn new(engine: E) -> Self {
        Self {
            engine,
            active: None,
        }
    }
}

impl<E: SpeechEngine> SpeechToText for Worker<E> {
    fn start_session(
        &mut self,
        session: VoiceSession,
        cancel: &CancellationToken,
    ) -> VoiceResult<()> {
        cancel.check()?;
        if session.session_id == 0 {
            return Err(VoiceError::InvalidConfig(
                "session_id must be non-zero".into(),
            ));
        }
        if self.active.is_some() {
            return Err(VoiceError::QueueFull);
        }
        let language = session
            .requested_language
            .filter(|language| language.is_supported())
            .ok_or_else(|| VoiceError::Language("choose en or fr".into()))?;
        self.active = Some(Active {
            id: session.session_id,
            language,
            last_sequence: None,
            pcm: Vec::new(),
        });
        Ok(())
    }

    fn push_audio(
        &mut self,
        frame: AudioFrame<'_>,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        cancel.check()?;
        validate_audio_frame(&frame)?;
        let active = self
            .active
            .as_mut()
            .filter(|active| active.id == frame.session_id)
            .ok_or_else(unknown_session)?;
        if frame.sample_rate_hz as usize != SAMPLE_RATE || frame.channels != 1 {
            return Err(VoiceError::AudioInput("audio must be 16 kHz mono".into()));
        }
        if active
            .last_sequence
            .is_some_and(|last| frame.sequence <= last)
        {
            return Err(VoiceError::InvalidConfig(
                "audio sequence numbers must increase".into(),
            ));
        }
        if active.pcm.len() + frame.samples.len() > MAX_RECORDING {
            return Err(VoiceError::AudioInput(
                "the recording is longer than 60 seconds".into(),
            ));
        }
        active.last_sequence = Some(frame.sequence);
        active.pcm.extend(
            frame
                .samples
                .iter()
                .map(|&sample| f32::from(sample) / 32_768.0),
        );
        Ok(Vec::new())
    }

    fn finish_session(
        &mut self,
        session_id: u64,
        cancel: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        cancel.check()?;
        let active = self
            .active
            .take_if(|active| active.id == session_id)
            .ok_or_else(unknown_session)?;
        // The speech model invents sentences on silence, so it only ever gets
        // audio in which the voice detector found speech.
        let speech = self
            .engine
            .find_speech(&active.pcm, MAX_CHUNK - 2 * PADDING)
            .map_err(VoiceError::Asr)?;
        let mut events = Vec::new();
        for range in chunks(&speech, active.pcm.len()) {
            let text = self
                .engine
                .transcribe(&active.pcm[range.clone()], active.language.as_str())
                .map_err(VoiceError::Asr)?;
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            events.push(TranscriptionEvent::Final(TranscriptionResult {
                session_id,
                segment_id: events.len() as u64 + 1,
                text,
                language: active.language,
                language_confidence: None,
                is_final: true,
                start_ms: (range.start * 1_000 / SAMPLE_RATE) as u64,
                end_ms: (range.end * 1_000 / SAMPLE_RATE) as u64,
            }));
        }
        Ok(events)
    }

    fn cancel_session(&mut self, session_id: u64) -> VoiceResult<()> {
        self.active.take_if(|active| active.id == session_id);
        Ok(())
    }
}

/// Answers every session with the reason the models could not be loaded.
pub struct Unavailable(pub String);

impl SpeechToText for Unavailable {
    fn start_session(&mut self, _: VoiceSession, _: &CancellationToken) -> VoiceResult<()> {
        Err(VoiceError::Model(self.0.clone()))
    }

    fn push_audio(
        &mut self,
        _: AudioFrame<'_>,
        _: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        Err(VoiceError::Model(self.0.clone()))
    }

    fn finish_session(
        &mut self,
        _: u64,
        _: &CancellationToken,
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        Err(VoiceError::Model(self.0.clone()))
    }

    fn cancel_session(&mut self, _: u64) -> VoiceResult<()> {
        Ok(())
    }
}

fn unknown_session() -> VoiceError {
    VoiceError::InvalidConfig("unknown voice session".into())
}

/// Joins neighbouring speech into chunks of at most `MAX_CHUNK` samples, cut in
/// the pauses. Padding never reaches into a neighbouring chunk's speech.
fn chunks(speech: &[Range<usize>], len: usize) -> Vec<Range<usize>> {
    let mut joined: Vec<Range<usize>> = Vec::new();
    for part in speech {
        match joined.last_mut() {
            Some(last) if part.end - last.start + 2 * PADDING <= MAX_CHUNK => last.end = part.end,
            _ => joined.push(part.clone()),
        }
    }
    (0..joined.len())
        .map(|index| {
            let floor = index.checked_sub(1).map_or(0, |i| joined[i].end);
            let ceiling = joined.get(index + 1).map_or(len, |next| next.start);
            let range = &joined[index];
            range.start.saturating_sub(PADDING).max(floor)..(range.end + PADDING).min(ceiling)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeEngine {
        speech: Vec<Range<usize>>,
        text: &'static str,
        calls: Vec<(usize, String)>,
    }

    impl SpeechEngine for FakeEngine {
        fn find_speech(&mut self, _: &[f32], _: usize) -> Result<Vec<Range<usize>>, String> {
            Ok(self.speech.clone())
        }

        fn transcribe(&mut self, pcm: &[f32], language: &str) -> Result<String, String> {
            self.calls.push((pcm.len(), language.into()));
            Ok(self.text.into())
        }
    }

    fn start(worker: &mut Worker<FakeEngine>, language: Option<Language>) -> VoiceResult<()> {
        worker.start_session(
            VoiceSession {
                session_id: 1,
                requested_language: language,
                streaming: false,
                wake_word_enabled: false,
                push_to_talk: true,
            },
            &CancellationToken::new(),
        )
    }

    fn push(
        worker: &mut Worker<FakeEngine>,
        sequence: u64,
        rate: u32,
        samples: &[i16],
    ) -> VoiceResult<Vec<TranscriptionEvent>> {
        worker.push_audio(
            AudioFrame {
                session_id: 1,
                sequence,
                timestamp_ms: 0,
                sample_rate_hz: rate,
                channels: 1,
                samples,
            },
            &CancellationToken::new(),
        )
    }

    fn finish(worker: &mut Worker<FakeEngine>) -> Vec<TranscriptionEvent> {
        worker.finish_session(1, &CancellationToken::new()).unwrap()
    }

    #[test]
    fn silence_is_empty_and_never_reaches_the_speech_model() {
        let mut worker = Worker::new(FakeEngine {
            text: "invented words",
            ..Default::default()
        });
        start(&mut worker, Some(Language::French)).unwrap();
        push(&mut worker, 1, 16_000, &[0; 48_000]).unwrap();
        assert_eq!(finish(&mut worker), vec![]);
        assert!(worker.engine.calls.is_empty());
    }

    #[test]
    fn speech_is_transcribed_once_in_the_chosen_language() {
        let mut worker = Worker::new(FakeEngine {
            speech: vec![8_000..16_000, 20_000..40_000],
            text: " Bonjour,\nça va ? ",
            ..Default::default()
        });
        start(&mut worker, Some(Language::French)).unwrap();
        push(&mut worker, 1, 16_000, &[500; 48_000]).unwrap();
        let events = finish(&mut worker);
        let [TranscriptionEvent::Final(result)] = events.as_slice() else {
            panic!("expected one final transcript, got {events:?}");
        };
        assert_eq!(result.text, "Bonjour, ça va ?");
        assert_eq!(result.language, Language::French);
        assert_eq!((result.start_ms, result.end_ms), (300, 2_700));
        assert_eq!(worker.engine.calls, vec![(38_400, "fr".to_string())]);
        // The worker is ready for the next recording.
        start(&mut worker, Some(Language::English)).unwrap();
    }

    #[test]
    fn a_language_must_be_chosen() {
        let mut worker = Worker::new(FakeEngine::default());
        for language in [None, Some(Language::Unknown)] {
            assert!(matches!(
                start(&mut worker, language),
                Err(VoiceError::Language(_))
            ));
        }
    }

    #[test]
    fn bad_audio_is_refused() {
        let mut worker = Worker::new(FakeEngine::default());
        assert!(push(&mut worker, 1, 16_000, &[0; 160]).is_err());
        start(&mut worker, Some(Language::English)).unwrap();
        assert!(push(&mut worker, 1, 48_000, &[0; 160]).is_err());
        push(&mut worker, 1, 16_000, &[0; 160]).unwrap();
        assert!(push(&mut worker, 1, 16_000, &[0; 160]).is_err());
        assert!(push(&mut worker, 2, 16_000, &vec![0; MAX_RECORDING]).is_err());
    }

    #[test]
    fn long_recordings_are_cut_in_pauses_without_losing_speech() {
        let second = SAMPLE_RATE;
        let speech = [
            0..14 * second,
            15 * second..28 * second,
            28 * second + 10..50 * second,
        ];
        let chunks = chunks(&speech, 60 * second);
        assert_eq!(
            chunks,
            vec![0..28 * second + 10, 28 * second..50 * second + PADDING]
        );
        assert!(chunks.iter().all(|chunk| chunk.len() <= MAX_CHUNK));
    }
}
