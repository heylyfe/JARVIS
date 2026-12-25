use crate::error::{VoiceError, VoiceResult};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(feature = "corpus-codecs")]
mod codecs;

#[derive(Clone)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
    parent: Option<Arc<CancellationToken>>,
    external: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}

impl std::fmt::Debug for CancellationToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            parent: None,
            external: None,
        }
    }

    pub fn from_check(check: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            parent: None,
            external: Some(Arc::new(check)),
        }
    }

    pub fn child(&self) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            parent: Some(Arc::new(self.clone())),
            external: None,
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
            || self
                .parent
                .as_ref()
                .is_some_and(|parent| parent.is_cancelled())
            || self.external.as_ref().is_some_and(|check| check())
    }

    /// True for the same token, not only for the same state.
    pub(crate) fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
    }

    pub fn check(&self) -> VoiceResult<()> {
        if self.is_cancelled() {
            Err(VoiceError::Cancelled)
        } else {
            Ok(())
        }
    }
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AudioData {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
}

impl AudioData {
    pub fn new(samples: Vec<f32>, sample_rate: u32, channels: u16) -> VoiceResult<Self> {
        let audio = Self {
            samples,
            sample_rate,
            channels,
        };
        audio.validate()?;
        Ok(audio)
    }

    pub fn mono(samples: Vec<f32>, sample_rate: u32) -> Self {
        Self {
            samples,
            sample_rate,
            channels: 1,
        }
    }

    pub fn validate(&self) -> VoiceResult<()> {
        if self.sample_rate == 0 || self.sample_rate > 384_000 {
            return Err(VoiceError::InvalidConfig(format!(
                "unsupported sample rate {}",
                self.sample_rate
            )));
        }
        if self.channels == 0 {
            return Err(VoiceError::InvalidConfig(
                "audio must have at least one channel".to_string(),
            ));
        }
        if self.samples.len() % usize::from(self.channels) != 0 {
            return Err(VoiceError::InvalidConfig(
                "interleaved audio length is not divisible by channel count".to_string(),
            ));
        }
        if self.samples.iter().any(|sample| !sample.is_finite()) {
            return Err(VoiceError::InvalidConfig(
                "audio contains non-finite samples".to_string(),
            ));
        }
        Ok(())
    }

    pub fn duration_ms(&self) -> u64 {
        let frames = self.samples.len() / usize::from(self.channels);
        (frames as u128 * 1000 / u128::from(self.sample_rate)) as u64
    }

    pub fn to_mono(&self) -> Vec<f32> {
        if self.channels == 1 {
            return self.samples.clone();
        }
        self.samples
            .chunks_exact(usize::from(self.channels))
            .map(|frame| frame.iter().sum::<f32>() / f32::from(self.channels))
            .collect()
    }

    pub fn resampled(&self, target_rate: u32) -> VoiceResult<Self> {
        self.validate()?;
        if target_rate == 0 {
            return Err(VoiceError::InvalidConfig(
                "target sample rate must be positive".to_string(),
            ));
        }
        if target_rate == self.sample_rate {
            return Ok(self.clone());
        }
        let mono = self.to_mono();
        let samples = resample(&mono, self.sample_rate, target_rate)?;
        Ok(Self::mono(samples, target_rate))
    }

    pub fn read(path: impl AsRef<Path>) -> VoiceResult<Self> {
        let path = path.as_ref();
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match extension.as_str() {
            "wav" => Self::read_wav(path),
            #[cfg(feature = "corpus-codecs")]
            "flac" => Self::read_flac(path),
            #[cfg(feature = "corpus-codecs")]
            "opus" | "ogg" => Self::read_opus(path),
            _ => Err(VoiceError::InvalidConfig(format!(
                "unsupported audio format {extension:?}; WAV is always supported, and FLAC/Opus require the corpus-codecs feature"
            ))),
        }
    }

    pub fn read_wav(path: impl AsRef<Path>) -> VoiceResult<Self> {
        let reader = hound::WavReader::new(BufReader::new(File::open(path)?))?;
        let spec = reader.spec();
        if spec.channels == 0 || spec.sample_rate == 0 {
            return Err(VoiceError::InvalidConfig(
                "WAV has an invalid stream format".to_string(),
            ));
        }
        let samples = match spec.sample_format {
            hound::SampleFormat::Float => reader
                .into_samples::<f32>()
                .map(|sample| sample.map_err(VoiceError::from))
                .collect::<VoiceResult<Vec<_>>>()?,
            hound::SampleFormat::Int => {
                let bits = spec.bits_per_sample;
                if bits == 0 || bits > 32 {
                    return Err(VoiceError::InvalidConfig(format!(
                        "unsupported integer WAV depth {bits}"
                    )));
                }
                let scale = 2_f32.powi(i32::from(bits) - 1);
                reader
                    .into_samples::<i32>()
                    .map(|sample| {
                        sample
                            .map(|value| value as f32 / scale)
                            .map_err(VoiceError::from)
                    })
                    .collect::<VoiceResult<Vec<_>>>()?
            }
        };
        Self::new(samples, spec.sample_rate, spec.channels)
    }

    pub fn write_wav(&self, path: impl AsRef<Path>) -> VoiceResult<()> {
        self.validate()?;
        let spec = hound::WavSpec {
            channels: self.channels,
            sample_rate: self.sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(BufWriter::new(File::create(path)?), spec)?;
        for sample in &self.samples {
            let clamped = sample.clamp(-1.0, 1.0);
            let value = (clamped * f32::from(i16::MAX)).round() as i16;
            writer.write_sample(value)?;
        }
        writer.finalize()?;
        Ok(())
    }

    pub fn synthetic_tone(sample_rate: u32, duration_ms: u64, frequency_hz: f32) -> Self {
        let count = (u128::from(sample_rate) * u128::from(duration_ms) / 1000) as usize;
        let samples = (0..count)
            .map(|index| {
                let time = index as f32 / sample_rate as f32;
                (2.0 * PI as f32 * frequency_hz * time).sin() * 0.1
            })
            .collect();
        Self::mono(samples, sample_rate)
    }
}

pub fn resample(samples: &[f32], source_rate: u32, target_rate: u32) -> VoiceResult<Vec<f32>> {
    if source_rate == 0 || target_rate == 0 {
        return Err(VoiceError::InvalidConfig(
            "sample rates must be positive".to_string(),
        ));
    }
    if samples.is_empty() || source_rate == target_rate {
        return Ok(samples.to_vec());
    }
    let mut resampler = StreamingResampler::new(source_rate, target_rate)?;
    let mut output = resampler.push(samples);
    output.extend(resampler.finish());
    Ok(output)
}

#[derive(Debug)]
pub struct StreamingResampler {
    source_rate: u32,
    target_rate: u32,
    step: f64,
    cursor: f64,
    buffered: Vec<f32>,
    finished: bool,
}

impl StreamingResampler {
    pub fn new(source_rate: u32, target_rate: u32) -> VoiceResult<Self> {
        if source_rate == 0 || target_rate == 0 || source_rate > 384_000 || target_rate > 384_000 {
            return Err(VoiceError::InvalidConfig(format!(
                "invalid resampler rates {source_rate} -> {target_rate}"
            )));
        }
        Ok(Self {
            source_rate,
            target_rate,
            step: f64::from(source_rate) / f64::from(target_rate),
            cursor: 0.0,
            buffered: Vec::new(),
            finished: false,
        })
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        if self.finished || samples.is_empty() {
            return Vec::new();
        }
        self.buffered.extend_from_slice(samples);
        let mut output = Vec::with_capacity(
            (samples.len() as f64 * f64::from(self.target_rate) / f64::from(self.source_rate)) as usize
                + 1,
        );
        while self.cursor + 1.0 < self.buffered.len() as f64 {
            let left = self.cursor.floor() as usize;
            let fraction = (self.cursor - left as f64) as f32;
            let a = self.buffered[left];
            let b = self.buffered[left + 1];
            output.push(a + (b - a) * fraction);
            self.cursor += self.step;
        }
        let keep_from = self.buffered.len().saturating_sub(1).min(self.cursor.floor() as usize);
        if keep_from > 0 {
            self.buffered.drain(..keep_from);
            self.cursor -= keep_from as f64;
        }
        output
    }

    pub fn finish(&mut self) -> Vec<f32> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        if self.buffered.is_empty() {
            return Vec::new();
        }
        let mut output = Vec::new();
        while (self.cursor.floor() as usize) < self.buffered.len() {
            let left = self.cursor.floor() as usize;
            let fraction = (self.cursor - left as f64) as f32;
            let a = self.buffered[left];
            let b = self.buffered.get(left + 1).copied().unwrap_or(a);
            output.push(a + (b - a) * fraction);
            self.cursor += self.step;
        }
        self.buffered.clear();
        output
    }
}

#[derive(Clone, Debug)]
pub struct BoundedAudioBuffer {
    capacity: usize,
    samples: std::collections::VecDeque<f32>,
    dropped_samples: u64,
}

impl BoundedAudioBuffer {
    pub fn new(capacity: usize) -> VoiceResult<Self> {
        if capacity == 0 {
            return Err(VoiceError::InvalidConfig(
                "audio buffer capacity must be positive".to_string(),
            ));
        }
        Ok(Self {
            capacity,
            samples: std::collections::VecDeque::with_capacity(capacity),
            dropped_samples: 0,
        })
    }

    pub fn push(&mut self, samples: &[f32]) {
        for sample in samples {
            if self.samples.len() == self.capacity {
                self.samples.pop_front();
                self.dropped_samples += 1;
            }
            self.samples.push_back(*sample);
        }
    }

    pub fn drain(&mut self) -> Vec<f32> {
        self.samples.drain(..).collect()
    }

    pub fn snapshot(&self) -> Vec<f32> {
        self.samples.iter().copied().collect()
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn dropped_samples(&self) -> u64 {
        self.dropped_samples
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_cancellation_tracks_parent_without_cancelling_siblings() {
        let parent = CancellationToken::new();
        let child = parent.child();
        let sibling = parent.child();
        child.cancel();
        assert!(child.is_cancelled());
        assert!(!parent.is_cancelled());
        assert!(!sibling.is_cancelled());
        parent.cancel();
        assert!(sibling.is_cancelled());
    }

    #[test]
    fn external_cancellation_can_map_a_core_token() {
        let core_cancelled = Arc::new(AtomicBool::new(false));
        let core_flag = Arc::clone(&core_cancelled);
        let token = CancellationToken::from_check(move || core_flag.load(Ordering::Acquire));
        assert!(!token.is_cancelled());
        core_cancelled.store(true, Ordering::Release);
        assert!(matches!(token.check(), Err(crate::error::VoiceError::Cancelled)));
    }

    #[test]
    fn resampler_preserves_duration_and_streaming_matches_batch() {
        let input: Vec<f32> = (0..48_000).map(|index| (index as f32 / 100.0).sin()).collect();
        let batch = resample(&input, 48_000, 16_000).unwrap();
        let mut streaming = StreamingResampler::new(48_000, 16_000).unwrap();
        let mut streamed = Vec::new();
        for chunk in input.chunks(257) {
            streamed.extend(streaming.push(chunk));
        }
        streamed.extend(streaming.finish());
        assert_eq!(batch, streamed);
        assert!((batch.len() as i64 - 16_000).abs() <= 1);
    }

    #[test]
    fn bounded_buffer_drops_oldest_and_accounts() {
        let mut buffer = BoundedAudioBuffer::new(3).unwrap();
        buffer.push(&[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(buffer.snapshot(), vec![2.0, 3.0, 4.0]);
        assert_eq!(buffer.dropped_samples(), 1);
    }

    #[test]
    fn stereo_is_downmixed_before_resampling() {
        let audio = AudioData::new(vec![1.0, -1.0, 0.5, 0.5], 16_000, 2).unwrap();
        assert_eq!(audio.to_mono(), vec![0.0, 0.5]);
    }
}
