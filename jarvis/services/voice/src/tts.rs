use crate::audio::{AudioData, CancellationToken};
use crate::contract::{Language, TtsRequest};
use crate::error::{VoiceError, VoiceResult};
use crate::process::{ProcessError, TempDirectory, run_command};
use crate::resources::ResourceUsage;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TtsCapabilities {
    pub offline: bool,
    pub streaming: bool,
}

pub trait TtsProvider: Send + Sync {
    fn name(&self) -> &str;
    fn capabilities(&self) -> TtsCapabilities;
    fn supported_languages(&self) -> Vec<Language>;
    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        None
    }
    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData>;

    fn synthesize_streaming(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        let audio = self.synthesize(request, cancel)?;
        on_chunk(audio)
    }
}

#[derive(Clone, Debug)]
pub struct MockTtsProvider {
    pub sample_rate: u32,
}

impl Default for MockTtsProvider {
    fn default() -> Self {
        Self { sample_rate: 16_000 }
    }
}

impl TtsProvider for MockTtsProvider {
    fn name(&self) -> &str {
        "mock-tts-tone"
    }

    fn capabilities(&self) -> TtsCapabilities {
        TtsCapabilities {
            offline: true,
            streaming: false,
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
        request.validate().map_err(VoiceError::InvalidConfig)?;
        cancel.check()?;
        let duration_ms = (request.text.chars().count() as u64 * 35).clamp(120, 2_000);
        let frequency = if request.language == Language::French {
            440.0
        } else {
            660.0
        };
        Ok(AudioData::synthetic_tone(
            self.sample_rate,
            duration_ms,
            frequency,
        ))
    }
}

#[derive(Clone, Debug)]
pub struct ProcessTtsProvider {
    executable: PathBuf,
    arguments: Vec<String>,
    timeout: Duration,
    display_name: String,
    last_resources: Arc<Mutex<Option<ResourceUsage>>>,
}

impl ProcessTtsProvider {
    pub fn new(
        name: impl Into<String>,
        executable: impl Into<PathBuf>,
        arguments: Vec<String>,
        timeout: Duration,
    ) -> VoiceResult<Self> {
        let executable = executable.into();
        if executable.as_os_str().is_empty() {
            return Err(VoiceError::InvalidConfig(
                "TTS executable path is empty".to_string(),
            ));
        }
        if timeout.is_zero() {
            return Err(VoiceError::InvalidConfig(
                "TTS process timeout must be positive".to_string(),
            ));
        }
        if !arguments.iter().any(|argument| argument.contains("{output}")) {
            return Err(VoiceError::InvalidConfig(
                "TTS arguments must contain one {output} placeholder".to_string(),
            ));
        }
        Ok(Self {
            executable,
            arguments,
            timeout,
            display_name: name.into(),
            last_resources: Arc::new(Mutex::new(None)),
        })
    }

    pub fn last_resource_usage(&self) -> Option<ResourceUsage> {
        self.last_resources.lock().expect("TTS resources lock").clone()
    }

    fn resolve_arguments(&self, request: &TtsRequest, output: &Path) -> VoiceResult<Vec<String>> {
        if request.language == Language::Auto {
            return Err(VoiceError::Tts(
                "TTS requires an explicit English or French language".to_string(),
            ));
        }
        let language = request.language.as_str();
        let voice = request.voice.as_deref().unwrap_or("");
        let output = output.to_string_lossy();
        Ok(self
            .arguments
            .iter()
            .map(|argument| {
                argument
                    .replace("{text}", &request.text)
                    .replace("{language}", language)
                    .replace("{voice}", voice)
                    .replace("{output}", &output)
            })
            .collect())
    }
}

impl TtsProvider for ProcessTtsProvider {
    fn name(&self) -> &str {
        &self.display_name
    }

    fn capabilities(&self) -> TtsCapabilities {
        TtsCapabilities {
            offline: true,
            streaming: false,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        self.last_resources.lock().expect("TTS resources lock").clone()
    }

    fn synthesize(
        &self,
        request: &TtsRequest,
        cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        request.validate().map_err(VoiceError::InvalidConfig)?;
        cancel.check()?;
        let directory = TempDirectory::new().map_err(|error| VoiceError::Tts(error.to_string()))?;
        let output = directory.path().join("speech.wav");
        let arguments = self.resolve_arguments(request, &output)?;
        let completed = run_command(&self.executable, &arguments, cancel, self.timeout)
            .map_err(map_process_error)?;
        *self.last_resources.lock().expect("TTS resources lock") = Some(completed.resources.clone());
        if !completed.status.success() {
            return Err(VoiceError::Tts(format!(
                "process exited with {}: {}",
                completed.status,
                String::from_utf8_lossy(&completed.stderr).trim()
            )));
        }
        cancel.check()?;
        let audio = AudioData::read_wav(&output)?;
        if audio.samples.is_empty() {
            return Err(VoiceError::Tts(
                "process produced an empty WAV file".to_string(),
            ));
        }
        Ok(audio)
    }
}

fn map_process_error(error: ProcessError) -> VoiceError {
    match error {
        ProcessError::Cancelled => VoiceError::Cancelled,
        error @ ProcessError::Timeout(_) => VoiceError::Timeout(error.to_string()),
        other => VoiceError::Tts(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{ProcessError, TempDirectory};

    #[test]
    fn process_arguments_are_not_shell_interpreted() {
        let provider = ProcessTtsProvider::new(
            "test",
            "/bin/echo",
            vec![
                "--text".to_string(),
                "{text}".to_string(),
                "{output}".to_string(),
            ],
            Duration::from_secs(1),
        )
        .unwrap();
        let request = TtsRequest::new(
            1,
            "hello; $(touch should-not-run)".to_string(),
            Language::English,
        );
        let directory = TempDirectory::new().unwrap();
        let args = provider
            .resolve_arguments(&request, &directory.path().join("out.wav"))
            .unwrap();
        assert_eq!(args[1], request.text);
    }

    #[cfg(unix)]
    #[test]
    fn native_process_wav_becomes_output_audio() {
        let directory = TempDirectory::new().unwrap();
        let input = directory.path().join("input.wav");
        AudioData::mono(vec![0.0, 0.25, -0.25], 16_000)
            .write_wav(&input)
            .unwrap();
        let provider = ProcessTtsProvider::new(
            "test-tts",
            "/bin/cp",
            vec![input.to_string_lossy().into_owned(), "{output}".to_string()],
            Duration::from_secs(2),
        )
        .unwrap();
        let request = TtsRequest::new(1, "test".to_string(), Language::English);
        let audio = provider
            .synthesize(&request, &CancellationToken::new())
            .unwrap();
        assert_eq!(audio.samples.len(), 3);
        assert!(provider.last_resource_usage().is_some());
    }

    #[test]
    fn process_timeout_maps_to_a_distinct_error() {
        assert!(matches!(
            map_process_error(ProcessError::Timeout(Duration::from_millis(20))),
            VoiceError::Timeout(_)
        ));
    }

    #[test]
    fn mock_tts_is_explicitly_a_tone() {
        let provider = MockTtsProvider::default();
        let request = TtsRequest::new(1, "Bonjour".to_string(), Language::French);
        let audio = provider
            .synthesize(&request, &CancellationToken::new())
            .unwrap();
        assert_eq!(provider.name(), "mock-tts-tone");
        assert!(!audio.samples.is_empty());
    }
}
