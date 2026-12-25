use lyfe_voice::audio::{AudioData, CancellationToken};
use lyfe_voice::contract::{Language, TtsRequest};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::tts::{TtsCapabilities, TtsProvider};
use espeak_ng::EspeakNg;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDirectory {
    path: PathBuf,
}

impl TempDirectory {
    fn new() -> std::io::Result<Self> {
        let base = std::env::temp_dir();
        for _ in 0..100 {
            let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("espeak-voice-{}-{counter}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
                    }
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not allocate a unique temporary directory",
        ))
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub struct EspeakNgProvider {
    data: TempDirectory,
}

impl EspeakNgProvider {
    pub fn new() -> VoiceResult<Self> {
        let data = TempDirectory::new()?;
        espeak_ng::install_bundled_languages(data.path(), &["en", "fr"])
            .map_err(|error| VoiceError::Tts(format!("cannot install bundled data: {error}")))?;
        for language in ["en", "fr"] {
            EspeakNg::with_data_dir(language, data.path())
                .map_err(|error| VoiceError::Tts(format!("cannot load {language}: {error}")))?;
        }
        Ok(Self { data })
    }

    fn engine(&self, request: &TtsRequest, cancel: &CancellationToken) -> VoiceResult<EspeakNg> {
        request.validate().map_err(VoiceError::InvalidConfig)?;
        let language = match request.language {
            Language::English | Language::French => request.language,
            Language::Auto => {
                return Err(VoiceError::Language(
                    "eSpeak NG requires an explicit English or French language".to_string(),
                ));
            }
        };
        let voice = request.voice.as_deref().unwrap_or(language.as_str());
        if !voice
            .trim()
            .to_ascii_lowercase()
            .starts_with(language.as_str())
        {
            return Err(VoiceError::Tts(format!(
                "voice {voice:?} does not match requested language {}",
                language.as_str()
            )));
        }
        cancel.check()?;
        EspeakNg::with_data_dir(voice, self.data.path())
            .map_err(|error| VoiceError::Tts(format!("cannot load voice {voice}: {error}")))
    }
}

impl TtsProvider for EspeakNgProvider {
    fn name(&self) -> &str {
        "espeak-ng/0.3.0-pure-rust"
    }

    fn capabilities(&self) -> TtsCapabilities {
        TtsCapabilities {
            offline: true,
            streaming: true,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        let mut samples = Vec::new();
        let mut sample_rate = None;
        self.synthesize_streaming(request, cancel, &mut |audio| {
            if sample_rate.is_some_and(|rate| rate != audio.sample_rate) {
                return Err(VoiceError::Tts(
                    "eSpeak NG changed sample rate within one utterance".to_string(),
                ));
            }
            sample_rate = Some(audio.sample_rate);
            samples.extend(audio.samples);
            Ok(())
        })?;
        AudioData::new(
            samples,
            sample_rate.ok_or_else(|| {
                VoiceError::Tts("eSpeak NG produced no audio samples".to_string())
            })?,
            1,
        )
    }

    fn synthesize_streaming(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        let engine = self.engine(request, cancel)?;
        let sample_rate = engine.sample_rate();
        let mut received_audio = false;
        let mut callback_error = None;
        let result = engine.synth_streaming(&request.text, |chunk, _| {
            if cancel.is_cancelled() {
                return true;
            }
            if chunk.is_empty() {
                return false;
            }
            received_audio = true;
            let samples = chunk
                .iter()
                .map(|sample| f32::from(*sample) / 32_768.0)
                .collect();
            match AudioData::new(samples, sample_rate, 1)
                .and_then(|audio| on_chunk(audio))
            {
                Ok(()) => false,
                Err(error) => {
                    callback_error = Some(error);
                    true
                }
            }
        });
        if let Some(error) = callback_error {
            return Err(error);
        }
        result.map_err(|error| VoiceError::Tts(format!("synthesis failed: {error}")))?;
        cancel.check()?;
        if !received_audio {
            return Err(VoiceError::Tts(
                "eSpeak NG produced no audio samples".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesizes_non_silent_english_and_french_speech() {
        let provider = EspeakNgProvider::new().unwrap();
        let mut outputs = Vec::new();
        for (language, text) in [
            (Language::English, "Hello. This is real speech synthesis."),
            (Language::French, "Bonjour. Ceci est une vraie synthèse vocale."),
        ] {
            let request = TtsRequest::new(1, text.to_string(), language);
            let audio = provider
                .synthesize(&request, &CancellationToken::new())
                .unwrap();
            assert_eq!(audio.sample_rate, 22_050);
            assert_eq!(audio.channels, 1);
            assert!(audio.duration_ms() > 100);
            assert!(audio.samples.iter().any(|sample| sample.abs() > 0.01));
            assert!(audio.samples.iter().all(|sample| sample.is_finite()));
            outputs.push(audio.samples);
        }
        assert_ne!(outputs[0], outputs[1]);
    }

    #[test]
    fn rejects_auto_language_and_honours_pre_cancellation() {
        let provider = EspeakNgProvider::new().unwrap();
        let auto = TtsRequest::new(1, "hello".to_string(), Language::Auto);
        assert!(matches!(
            provider.synthesize(&auto, &CancellationToken::new()),
            Err(VoiceError::Language(_))
        ));
        let request = TtsRequest::new(2, "hello".to_string(), Language::English);
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(matches!(
            provider.synthesize(&request, &cancel),
            Err(VoiceError::Cancelled)
        ));
    }
}
