use super::{AsrCapabilities, AsrProvider};
use crate::audio::CancellationToken;
use crate::contract::{Language, Transcription};
use crate::error::{VoiceError, VoiceResult};
use crate::process::{ProcessError, TempDirectory, run_command};
use crate::resources::ResourceUsage;
use crate::vad::AudioSegment;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct ProcessAsrProvider {
    executable: PathBuf,
    arguments: Vec<String>,
    timeout: Duration,
    display_name: String,
    last_resources: Arc<Mutex<Option<ResourceUsage>>>,
}

impl ProcessAsrProvider {
    pub fn new(
        name: impl Into<String>,
        executable: impl Into<PathBuf>,
        arguments: Vec<String>,
        timeout: Duration,
    ) -> VoiceResult<Self> {
        let executable = executable.into();
        if executable.as_os_str().is_empty() {
            return Err(VoiceError::InvalidConfig(
                "ASR executable path is empty".to_string(),
            ));
        }
        if timeout.is_zero() {
            return Err(VoiceError::InvalidConfig(
                "ASR process timeout must be positive".to_string(),
            ));
        }
        if !arguments.iter().any(|argument| argument.contains("{audio}")) {
            return Err(VoiceError::InvalidConfig(
                "ASR arguments must contain one {audio} placeholder".to_string(),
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
        self.last_resources.lock().expect("ASR resources lock").clone()
    }

    fn resolve_arguments(
        &self,
        audio: &std::path::Path,
        output: &std::path::Path,
        language: Language,
    ) -> Vec<String> {
        let audio = audio.to_string_lossy();
        let output = output.to_string_lossy();
        self.arguments
            .iter()
            .map(|argument| {
                argument
                    .replace("{audio}", &audio)
                    .replace("{output}", &output)
                    .replace("{language}", language.as_str())
            })
            .collect()
    }
}

impl AsrProvider for ProcessAsrProvider {
    fn name(&self) -> &str {
        &self.display_name
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            offline: true,
            streaming: false,
            word_timestamps: false,
            confidence: false,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn last_resource_usage(&self) -> Option<ResourceUsage> {
        self.last_resources.lock().expect("ASR resources lock").clone()
    }

    fn transcribe(
        &self,
        segment: &AudioSegment,
        language: Language,
        cancel: &CancellationToken,
        _on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription> {
        cancel.check()?;
        let directory = TempDirectory::new().map_err(|error| VoiceError::Asr(error.to_string()))?;
        let audio_path = directory.path().join("input.wav");
        let output_path = directory.path().join("transcript.txt");
        crate::audio::AudioData::mono(segment.samples.clone(), segment.sample_rate)
            .write_wav(&audio_path)?;
        let arguments = self.resolve_arguments(&audio_path, &output_path, language);
        let completed = run_command(&self.executable, &arguments, cancel, self.timeout).map_err(
            |error| match error {
                ProcessError::Cancelled => VoiceError::Cancelled,
                error @ ProcessError::Timeout(_) => VoiceError::Timeout(error.to_string()),
                other => VoiceError::Asr(other.to_string()),
            },
        )?;
        *self.last_resources.lock().expect("ASR resources lock") = Some(completed.resources.clone());
        if !completed.status.success() {
            return Err(VoiceError::Asr(format!(
                "process exited with {}: {}",
                completed.status,
                String::from_utf8_lossy(&completed.stderr).trim()
            )));
        }
        cancel.check()?;
        let bytes = if self.arguments.iter().any(|argument| argument.contains("{output}")) {
            fs::read(&output_path)?
        } else {
            completed.stdout
        };
        let text = String::from_utf8(bytes)
            .map_err(|error| VoiceError::Asr(format!("transcript is not UTF-8: {error}")))?
            .trim()
            .to_string();
        let mut transcription = Transcription::new(
            segment.id,
            text,
            language,
            self.name().to_string(),
        );
        transcription.detected_language = (language != Language::Auto).then_some(language);
        transcription.start_ms = segment.start_ms();
        transcription.end_ms = segment.end_ms();
        transcription.is_final = true;
        Ok(transcription)
    }
}

#[cfg(test)]
mod tests {
    #![cfg(unix)]

    use super::*;
    use crate::vad::SegmentEndReason;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn native_process_stdout_becomes_a_final_transcript() {
        let provider = ProcessAsrProvider::new(
            "test-asr",
            "/bin/echo",
            vec!["mock transcript".to_string(), "{audio}".to_string()],
            Duration::from_secs(2),
        )
        .unwrap();
        let segment = AudioSegment {
            id: 9,
            samples: vec![0.0; 160],
            sample_rate: 16_000,
            start_sample: 0,
            end_sample: 160,
            reason: SegmentEndReason::EndOfStream,
        };
        let result = provider
            .transcribe(
                &segment,
                Language::English,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .unwrap();
        assert!(result.text.starts_with("mock transcript"));
        assert!(result.is_final);
        assert_eq!(result.segment_id, 9);
        assert!(provider.last_resource_usage().is_some());
    }

    #[test]
    fn running_process_can_be_cancelled() {
        let provider = ProcessAsrProvider::new(
            "test-asr",
            "/bin/sh",
            vec![
                "-c".to_string(),
                "exec sleep 2".to_string(),
                "voice-test".to_string(),
                "{audio}".to_string(),
            ],
            Duration::from_secs(5),
        )
        .unwrap();
        let segment = AudioSegment {
            id: 2,
            samples: vec![0.0; 160],
            sample_rate: 16_000,
            start_sample: 0,
            end_sample: 160,
            reason: SegmentEndReason::EndOfStream,
        };
        let cancel = CancellationToken::new();
        let cancelled = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            cancelled.cancel();
        });
        let started = Instant::now();
        assert!(matches!(
            provider.transcribe(&segment, Language::English, &cancel, &mut |_| {}),
            Err(VoiceError::Cancelled)
        ));
        assert!(started.elapsed() < Duration::from_millis(1_500));
    }

    #[test]
    fn running_process_timeout_has_a_distinct_error() {
        let provider = ProcessAsrProvider::new(
            "test-asr",
            "/bin/sh",
            vec![
                "-c".to_string(),
                "exec sleep 2".to_string(),
                "voice-test".to_string(),
                "{audio}".to_string(),
            ],
            Duration::from_millis(20),
        )
        .unwrap();
        let segment = AudioSegment {
            id: 3,
            samples: vec![0.0; 160],
            sample_rate: 16_000,
            start_sample: 0,
            end_sample: 160,
            reason: SegmentEndReason::EndOfStream,
        };
        assert!(matches!(
            provider.transcribe(
                &segment,
                Language::English,
                &CancellationToken::new(),
                &mut |_| {},
            ),
            Err(VoiceError::Timeout(_))
        ));
    }

    #[test]
    fn cancellation_happens_before_process_start() {
        let provider = ProcessAsrProvider::new(
            "test-asr",
            "/bin/echo",
            vec!["{audio}".to_string()],
            Duration::from_secs(2),
        )
        .unwrap();
        let segment = AudioSegment {
            id: 1,
            samples: Vec::new(),
            sample_rate: 16_000,
            start_sample: 0,
            end_sample: 0,
            reason: SegmentEndReason::EndOfStream,
        };
        let cancel = CancellationToken::new();
        cancel.cancel();
        assert!(matches!(
            provider.transcribe(&segment, Language::English, &cancel, &mut |_| {}),
            Err(VoiceError::Cancelled)
        ));
    }
}
