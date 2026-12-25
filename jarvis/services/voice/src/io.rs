use crate::audio::{AudioData, CancellationToken};
use crate::error::{VoiceError, VoiceResult};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

pub trait AudioInput: Send + Sync {
    fn name(&self) -> &str;
    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>>;

    fn capture(
        &self,
        device_id: Option<&str>,
        target_sample_rate: u32,
        cancel: &CancellationToken,
        on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()>;
}

pub trait AudioOutput: Send + Sync {
    fn name(&self) -> &str;
    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>>;

    fn play(
        &self,
        device_id: Option<&str>,
        audio: AudioData,
        cancel: &CancellationToken,
    ) -> VoiceResult<()>;
}

#[derive(Clone, Debug)]
pub struct FileAudioInput {
    path: PathBuf,
    chunk_ms: u32,
    real_time: bool,
}

impl FileAudioInput {
    pub fn new(path: impl Into<PathBuf>, chunk_ms: u32, real_time: bool) -> VoiceResult<Self> {
        if chunk_ms == 0 {
            return Err(VoiceError::InvalidConfig(
                "file audio chunk duration must be positive".to_string(),
            ));
        }
        Ok(Self {
            path: path.into(),
            chunk_ms,
            real_time,
        })
    }
}

impl AudioInput for FileAudioInput {
    fn name(&self) -> &str {
        "file-input"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        Ok(vec![AudioDeviceInfo {
            id: self.path.to_string_lossy().into_owned(),
            name: self.path.display().to_string(),
            is_default: true,
        }])
    }

    fn capture(
        &self,
        _device_id: Option<&str>,
        target_sample_rate: u32,
        cancel: &CancellationToken,
        on_audio: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        let audio = AudioData::read(&self.path)?.resampled(target_sample_rate)?;
        let mono = audio.to_mono();
        let chunk_samples = (u64::from(target_sample_rate) * u64::from(self.chunk_ms) / 1000)
            .max(1) as usize;
        for chunk in mono.chunks(chunk_samples) {
            cancel.check()?;
            on_audio(AudioData::mono(chunk.to_vec(), target_sample_rate))?;
            if self.real_time {
                thread::sleep(Duration::from_millis(u64::from(self.chunk_ms)));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct NullAudioOutput;

impl AudioOutput for NullAudioOutput {
    fn name(&self) -> &str {
        "null-output"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        Ok(Vec::new())
    }

    fn play(
        &self,
        _device_id: Option<&str>,
        audio: AudioData,
        cancel: &CancellationToken,
    ) -> VoiceResult<()> {
        audio.validate()?;
        cancel.check()?;
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MockAudioOutput {
    played: Mutex<Vec<AudioData>>,
}

impl MockAudioOutput {
    pub fn played(&self) -> Vec<AudioData> {
        self.played.lock().expect("mock output lock").clone()
    }
}

impl AudioOutput for MockAudioOutput {
    fn name(&self) -> &str {
        "mock-output"
    }

    fn list_devices(&self) -> VoiceResult<Vec<AudioDeviceInfo>> {
        Ok(vec![AudioDeviceInfo {
            id: "mock".to_string(),
            name: "Mock output".to_string(),
            is_default: true,
        }])
    }

    fn play(
        &self,
        _device_id: Option<&str>,
        audio: AudioData,
        cancel: &CancellationToken,
    ) -> VoiceResult<()> {
        audio.validate()?;
        cancel.check()?;
        self.played.lock().expect("mock output lock").push(audio);
        cancel.check()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_file_input_is_downmixed_before_chunking() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stereo.wav");
        let samples = (0..320).flat_map(|_| [1.0, 0.0]).collect();
        AudioData::new(samples, 16_000, 2)
            .unwrap()
            .write_wav(&path)
            .unwrap();
        let input = FileAudioInput::new(&path, 10, false).unwrap();
        let mut chunk_lengths = Vec::new();
        let mut captured = Vec::new();
        input
            .capture(
                None,
                16_000,
                &CancellationToken::new(),
                &mut |audio| {
                    assert_eq!(audio.channels, 1);
                    chunk_lengths.push(audio.samples.len());
                    captured.extend(audio.samples);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(chunk_lengths, vec![160, 160]);
        assert_eq!(captured.len(), 320);
        assert!(captured.iter().all(|sample| (*sample - 0.5).abs() < 0.0001));
    }
}
