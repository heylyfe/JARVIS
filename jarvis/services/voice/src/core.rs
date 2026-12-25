use crate::audio::CancellationToken;
use crate::contract::{Language, Transcription, TtsRequest, VoiceInputEvent, VOICE_CONTRACT_VERSION};
use crate::error::{VoiceError, VoiceResult};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, PartialEq)]
pub enum CoreDirective {
    None,
    Speak(TtsRequest),
    CancelSpeech { reason: String },
}

pub trait CoreAdapter: Send + Sync {
    fn name(&self) -> &str;
    fn handle_event(
        &self,
        event: &VoiceInputEvent,
        cancel: &CancellationToken,
    ) -> VoiceResult<CoreDirective>;

    /// Like `handle_event`, and may `say` the first sentences of a long answer
    /// before the rest exists. `say` never waits: false means it had no room,
    /// so that text must come later. The directive then holds only what is left.
    fn handle_event_early(
        &self,
        event: &VoiceInputEvent,
        cancel: &CancellationToken,
        _say: &mut dyn FnMut(TtsRequest) -> VoiceResult<bool>,
    ) -> VoiceResult<CoreDirective> {
        self.handle_event(event, cancel)
    }

    /// True to have each pause transcribed while the person may still talk.
    fn wants_drafts(&self) -> bool {
        false
    }

    /// What was said so far. It may go on, so this may only prepare, or do what
    /// is already clear and harmless. True to hear more before the next pause.
    fn draft(&self, _said: &Transcription) -> bool {
        false
    }

    /// True while something runs that a spoken "stop" must end, also when the
    /// talk key is up.
    fn listens_for_stop(&self) -> bool {
        false
    }

    /// Short words heard then. They may only stop things: nobody pressed a key
    /// to say them, so anything else must be forgotten.
    fn heard_without_key(&self, _said: &Transcription) {}
}

#[derive(Debug)]
pub struct MockCoreAdapter {
    next_request_id: AtomicU64,
    voice: Option<String>,
}

impl MockCoreAdapter {
    pub fn new() -> Self {
        Self {
            next_request_id: AtomicU64::new(1),
            voice: None,
        }
    }

    pub fn with_voice(mut self, voice: Option<String>) -> Self {
        self.voice = voice;
        self
    }

    fn validate(event: &VoiceInputEvent) -> VoiceResult<()> {
        let version = match event {
            VoiceInputEvent::ListeningStarted { contract_version, .. }
            | VoiceInputEvent::ListeningStopped { contract_version, .. }
            | VoiceInputEvent::PushToTalk { contract_version, .. }
            | VoiceInputEvent::WakeWord { contract_version, .. }
            | VoiceInputEvent::SegmentStarted { contract_version, .. }
            | VoiceInputEvent::TranscriptionPartial { contract_version, .. }
            | VoiceInputEvent::TranscriptionFinal { contract_version, .. }
            | VoiceInputEvent::Cancelled { contract_version, .. }
            | VoiceInputEvent::Error { contract_version, .. } => contract_version,
        };
        if version != VOICE_CONTRACT_VERSION {
            return Err(VoiceError::Core(format!(
                "unsupported voice contract {version}; expected {VOICE_CONTRACT_VERSION}"
            )));
        }
        Ok(())
    }
}

impl Default for MockCoreAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreAdapter for MockCoreAdapter {
    fn name(&self) -> &str {
        "mock-core-echo"
    }

    fn handle_event(
        &self,
        event: &VoiceInputEvent,
        cancel: &CancellationToken,
    ) -> VoiceResult<CoreDirective> {
        cancel.check()?;
        Self::validate(event)?;
        let VoiceInputEvent::TranscriptionFinal { transcription, .. } = event else {
            return Ok(CoreDirective::None);
        };
        if transcription.text.trim().is_empty() {
            return Ok(CoreDirective::None);
        }
        let language = transcription
            .detected_language
            .unwrap_or(transcription.language);
        let text = match language {
            Language::French => format!("J’ai bien reçu : {}", transcription.text),
            Language::English | Language::Auto => format!("I heard: {}", transcription.text),
        };
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        let mut request = TtsRequest::new(request_id, text, language);
        request.segment_id = Some(transcription.segment_id);
        request.voice = self.voice.clone();
        request.interrupt_previous = false;
        Ok(CoreDirective::Speak(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Transcription;

    #[test]
    fn mock_core_preserves_french() {
        let core = MockCoreAdapter::new();
        let transcription = Transcription::new(
            7,
            "Ouvrir l’explorateur".to_string(),
            Language::French,
            "test".to_string(),
        );
        let event = VoiceInputEvent::TranscriptionFinal {
            contract_version: VOICE_CONTRACT_VERSION.to_string(),
            transcription,
        };
        let directive = core
            .handle_event(&event, &CancellationToken::new())
            .unwrap();
        let CoreDirective::Speak(request) = directive else {
            panic!("expected speech");
        };
        assert_eq!(request.language, Language::French);
        assert_eq!(request.segment_id, Some(7));
        assert!(request.text.contains("Ouvrir l’explorateur"));
    }
}
