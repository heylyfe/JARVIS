use lyfe_voice::contract::Language;
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::resources::ResourceUsage;
use lyfe_voice::tts::{ProcessTtsProvider, TtsCapabilities, TtsProvider};
use lyfe_voice::{AudioData, CancellationToken, TtsRequest};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Prints each answer in the terminal, then passes it on to be spoken. Linux
/// has no pill window, so the terminal is where answers can be read.
pub struct ConsoleTts {
    inner: Arc<dyn TtsProvider>,
}

impl ConsoleTts {
    pub fn new(inner: Arc<dyn TtsProvider>) -> Self {
        Self { inner }
    }
}

impl TtsProvider for ConsoleTts {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn capabilities(&self) -> TtsCapabilities {
        self.inner.capabilities()
    }

    fn supported_languages(&self) -> Vec<Language> {
        self.inner.supported_languages()
    }

    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        self.inner.last_resource_usage()
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        println!("Jarvis: {}", request.text);
        self.inner.synthesize(request, cancel)
    }

    fn synthesize_streaming(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        println!("Jarvis: {}", request.text);
        self.inner.synthesize_streaming(request, cancel, on_chunk)
    }
}

/// Wraps the selected TTS provider. While the quiet-hours flag is set, every
/// synthesis returns 10 ms of silence instead of speech, so Jarvis (and Echo,
/// which speaks through the same host voice) stays quiet without changing
/// Echo or the voice pipeline.
pub struct QuietTts {
    inner: Arc<dyn TtsProvider>,
    quiet: Arc<AtomicBool>,
}

impl QuietTts {
    pub fn new(inner: Arc<dyn TtsProvider>, quiet: Arc<AtomicBool>) -> Self {
        Self { inner, quiet }
    }

    fn silence() -> AudioData {
        AudioData::mono(vec![0.0; 160], 16_000)
    }

    fn muted(&self) -> bool {
        self.quiet.load(Ordering::Acquire)
    }
}

impl TtsProvider for QuietTts {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn capabilities(&self) -> TtsCapabilities {
        self.inner.capabilities()
    }

    fn supported_languages(&self) -> Vec<Language> {
        self.inner.supported_languages()
    }

    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        self.inner.last_resource_usage()
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        if self.muted() {
            cancel.check()?;
            return Ok(Self::silence());
        }
        self.inner.synthesize(request, cancel)
    }

    fn synthesize_streaming(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        if self.muted() {
            cancel.check()?;
            return on_chunk(Self::silence());
        }
        self.inner.synthesize_streaming(request, cancel, on_chunk)
    }
}

pub struct RestartingTtsProvider {
    inner: ProcessTtsProvider,
}

impl RestartingTtsProvider {
    pub fn new(inner: ProcessTtsProvider) -> Self {
        Self { inner }
    }
}

impl TtsProvider for RestartingTtsProvider {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn capabilities(&self) -> TtsCapabilities {
        self.inner.capabilities()
    }

    fn supported_languages(&self) -> Vec<Language> {
        self.inner.supported_languages()
    }

    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        self.inner.last_resource_usage()
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        match self.inner.synthesize(request, cancel) {
            Err(VoiceError::Tts(_) | VoiceError::Disconnected) => {
                self.inner.synthesize(request, cancel)
            }
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyfe_voice::tts::MockTtsProvider;

    #[test]
    fn quiet_tts_replaces_speech_with_short_silence_only_while_quiet() {
        let quiet = Arc::new(AtomicBool::new(true));
        let provider = QuietTts::new(Arc::new(MockTtsProvider::default()), Arc::clone(&quiet));
        let request = TtsRequest::new(1, "hello there".to_string(), Language::English);
        let cancel = CancellationToken::new();
        let muted = provider.synthesize(&request, &cancel).unwrap();
        assert_eq!(muted.sample_rate, 16_000);
        assert_eq!(muted.duration_ms(), 10, "short silent clip, not spoken words");
        assert!(muted.samples.iter().all(|sample| *sample == 0.0));
        let mut chunks = Vec::new();
        provider
            .synthesize_streaming(&request, &cancel, &mut |audio| {
                chunks.push(audio);
                Ok(())
            })
            .unwrap();
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].samples.iter().all(|sample| *sample == 0.0));

        quiet.store(false, Ordering::Release);
        let spoken = provider.synthesize(&request, &cancel).unwrap();
        assert!(spoken.duration_ms() >= 120, "speech returns when quiet hours end");
        assert!(spoken.samples.iter().any(|sample| sample.abs() > 0.0));
    }
}
