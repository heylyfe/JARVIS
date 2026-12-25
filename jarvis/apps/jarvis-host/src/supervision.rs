use lyfe_voice::contract::Language;
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::resources::ResourceUsage;
use lyfe_voice::tts::{ProcessTtsProvider, TtsCapabilities, TtsProvider};
use lyfe_voice::{AudioData, CancellationToken, TtsRequest};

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
