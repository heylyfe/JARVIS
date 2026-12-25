use crate::audio::CancellationToken;
use crate::contract::{Language, Transcription};
use crate::error::VoiceResult;
use crate::resources::ResourceUsage;
use crate::vad::AudioSegment;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

mod process;
mod served;

pub use process::ProcessAsrProvider;
pub use served::{ServedAsrProvider, ServedReply, ServedRequest};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsrCapabilities {
    pub offline: bool,
    pub streaming: bool,
    pub word_timestamps: bool,
    pub confidence: bool,
}

pub trait AsrProvider: Send + Sync {
    fn name(&self) -> &str;
    fn capabilities(&self) -> AsrCapabilities;
    fn supported_languages(&self) -> Vec<Language>;
    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        None
    }

    fn transcribe(
        &self,
        segment: &AudioSegment,
        language: Language,
        cancel: &CancellationToken,
        on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription>;
}

pub struct LanguageAsrRouter {
    providers: HashMap<Language, Arc<dyn AsrProvider>>,
    last_language: Mutex<Option<Language>>,
}

impl LanguageAsrRouter {
    pub fn new(providers: Vec<(Language, Arc<dyn AsrProvider>)>) -> VoiceResult<Self> {
        if providers.is_empty() {
            return Err(crate::error::VoiceError::InvalidConfig(
                "language router requires at least one provider".to_string(),
            ));
        }
        let mut mapped = HashMap::new();
        for (language, provider) in providers {
            if language == Language::Auto || mapped.contains_key(&language) {
                return Err(crate::error::VoiceError::InvalidConfig(
                    "language router keys must be unique explicit languages".to_string(),
                ));
            }
            mapped.insert(language, provider);
        }
        Ok(Self {
            providers: mapped,
            last_language: Mutex::new(None),
        })
    }
}

impl AsrProvider for LanguageAsrRouter {
    fn name(&self) -> &str {
        "language-router"
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            offline: self.providers.values().all(|provider| provider.capabilities().offline),
            streaming: self.providers.values().all(|provider| provider.capabilities().streaming),
            word_timestamps: self
                .providers
                .values()
                .all(|provider| provider.capabilities().word_timestamps),
            confidence: self
                .providers
                .values()
                .all(|provider| provider.capabilities().confidence),
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        let mut languages: Vec<Language> = self.providers.keys().copied().collect();
        languages.sort_by_key(|language| language.as_str());
        languages
    }

    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        let language = (*self.last_language.lock().expect("ASR router language lock"))?;
        self.providers
            .get(&language)?
            .last_resource_usage()
    }

    fn transcribe(
        &self,
        segment: &AudioSegment,
        language: Language,
        cancel: &CancellationToken,
        on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription> {
        if language == Language::Auto {
            return Err(crate::error::VoiceError::Language(
                "automatic language identification is not configured; select en or fr".to_string(),
            ));
        }
        let provider = self.providers.get(&language).ok_or_else(|| {
            crate::error::VoiceError::Language(format!(
                "no ASR provider is configured for {}",
                language.as_str()
            ))
        })?;
        *self.last_language.lock().expect("ASR router language lock") = Some(language);
        provider.transcribe(segment, language, cancel, on_partial)
    }
}

#[derive(Clone, Debug)]
pub struct MockAsrProvider {
    pub transcript: String,
    pub language: Language,
    pub partial: bool,
}

impl MockAsrProvider {
    pub fn new(transcript: impl Into<String>, language: Language) -> Self {
        Self {
            transcript: transcript.into(),
            language,
            partial: true,
        }
    }
}

impl AsrProvider for MockAsrProvider {
    fn name(&self) -> &str {
        "mock-asr"
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            offline: true,
            streaming: self.partial,
            word_timestamps: false,
            confidence: false,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn transcribe(
        &self,
        segment: &AudioSegment,
        language: Language,
        cancel: &CancellationToken,
        on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription> {
        cancel.check()?;
        let requested = if language == Language::Auto {
            self.language
        } else {
            language
        };
        let mut transcription = Transcription::new(
            segment.id,
            self.transcript.clone(),
            requested,
            self.name().to_string(),
        );
        transcription.detected_language = Some(requested);
        transcription.start_ms = segment.start_ms();
        transcription.end_ms = segment.end_ms();
        if self.partial {
            on_partial(transcription.clone());
        }
        cancel.check()?;
        transcription.is_final = true;
        Ok(transcription)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::VoiceError;
    use crate::vad::SegmentEndReason;

    fn segment() -> AudioSegment {
        AudioSegment {
            id: 1,
            samples: vec![0.0; 160],
            sample_rate: 16_000,
            start_sample: 0,
            end_sample: 160,
            reason: SegmentEndReason::EndOfStream,
        }
    }

    #[test]
    fn router_selects_explicit_language_and_rejects_auto() {
        let english: Arc<dyn AsrProvider> = Arc::new(MockAsrProvider::new(
            "hello",
            Language::English,
        ));
        let french: Arc<dyn AsrProvider> = Arc::new(MockAsrProvider::new(
            "bonjour",
            Language::French,
        ));
        let router = LanguageAsrRouter::new(vec![
            (Language::English, english),
            (Language::French, french),
        ])
        .unwrap();
        let result = router
            .transcribe(
                &segment(),
                Language::French,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(result.text, "bonjour");
        assert_eq!(result.detected_language, Some(Language::French));
        assert!(matches!(
            router.transcribe(
                &segment(),
                Language::Auto,
                &CancellationToken::new(),
                &mut |_| {},
            ),
            Err(VoiceError::Language(_))
        ));
    }
}
