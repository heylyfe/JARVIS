use crate::audio::BoundedAudioBuffer;
use crate::error::{VoiceError, VoiceResult};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct VadConfig {
    pub sample_rate: u32,
    pub frame_ms: u32,
    pub speech_threshold_dbfs: f32,
    pub min_speech_ms: u32,
    pub end_silence_ms: u32,
    pub pre_roll_ms: u32,
    pub end_padding_ms: u32,
    pub max_segment_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            frame_ms: 30,
            speech_threshold_dbfs: -38.0,
            min_speech_ms: 220,
            end_silence_ms: 550,
            pre_roll_ms: 180,
            end_padding_ms: 120,
            max_segment_ms: 15_000,
        }
    }
}

impl VadConfig {
    pub fn validate(&self) -> VoiceResult<()> {
        if self.sample_rate == 0 || self.frame_ms == 0 || self.max_segment_ms == 0 {
            return Err(VoiceError::InvalidConfig(
                "VAD sample rate, frame duration and maximum segment must be positive".to_string(),
            ));
        }
        if !self.speech_threshold_dbfs.is_finite()
            || !(-120.0..=0.0).contains(&self.speech_threshold_dbfs)
        {
            return Err(VoiceError::InvalidConfig(
                "VAD threshold must be finite and between -120 and 0 dBFS".to_string(),
            ));
        }
        if self.min_speech_ms > self.max_segment_ms
            || self.end_silence_ms > self.max_segment_ms
            || self.pre_roll_ms > self.max_segment_ms
            || self.end_padding_ms > self.end_silence_ms
        {
            return Err(VoiceError::InvalidConfig(
                "VAD durations are inconsistent with the maximum segment".to_string(),
            ));
        }
        Ok(())
    }

    fn samples(&self, milliseconds: u32) -> usize {
        (u64::from(self.sample_rate) * u64::from(milliseconds) / 1000) as usize
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SegmentEndReason {
    Silence,
    MaxDuration,
    EndOfStream,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct AudioSegment {
    pub id: u64,
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub start_sample: u64,
    pub end_sample: u64,
    pub reason: SegmentEndReason,
}

impl AudioSegment {
    pub fn start_ms(&self) -> u64 {
        self.start_sample * 1000 / u64::from(self.sample_rate)
    }

    pub fn end_ms(&self) -> u64 {
        self.end_sample * 1000 / u64::from(self.sample_rate)
    }

    pub fn duration_ms(&self) -> u64 {
        self.end_ms().saturating_sub(self.start_ms())
    }
}

#[derive(Clone, Debug)]
pub enum VadEvent {
    SpeechStarted { segment_id: u64, start_sample: u64 },
    SegmentReady(AudioSegment),
    SegmentDiscarded { segment_id: u64, reason: &'static str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VadState {
    Idle,
    Speaking,
}

#[derive(Clone, Debug)]
struct OpenSegment {
    id: u64,
    samples: Vec<f32>,
    start_sample: u64,
    speech_samples: usize,
    silence_samples: usize,
    last_speech_end: usize,
    /// Where the speech ended in the last draft.
    drafted: usize,
    /// How much of the segment the last draft held.
    read: usize,
}

#[derive(Debug)]
pub struct VadSegmenter {
    config: VadConfig,
    frame_samples: usize,
    pending: Vec<f32>,
    history: BoundedAudioBuffer,
    open: Option<OpenSegment>,
    next_segment_id: u64,
    total_samples: u64,
    last_dbfs: f32,
}

impl VadSegmenter {
    pub fn new(config: VadConfig) -> VoiceResult<Self> {
        config.validate()?;
        let frame_samples = config.samples(config.frame_ms).max(1);
        let history_samples = config.samples(config.pre_roll_ms) + frame_samples;
        Ok(Self {
            config,
            frame_samples,
            pending: Vec::with_capacity(frame_samples),
            history: BoundedAudioBuffer::new(history_samples.max(1))?,
            open: None,
            next_segment_id: 1,
            total_samples: 0,
            last_dbfs: -120.0,
        })
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<VadEvent> {
        self.pending.extend_from_slice(samples);
        let mut events = Vec::new();
        while self.pending.len() >= self.frame_samples {
            let remainder = self.pending.split_off(self.frame_samples);
            let frame = std::mem::replace(&mut self.pending, remainder);
            self.process_frame(&frame, &mut events);
        }
        events
    }

    pub fn finish(&mut self) -> Vec<VadEvent> {
        let mut events = Vec::new();
        if !self.pending.is_empty() {
            let frame = std::mem::take(&mut self.pending);
            self.process_frame(&frame, &mut events);
        }
        if let Some(open) = self.open.take() {
            if open.speech_samples >= self.config.samples(self.config.min_speech_ms) {
                events.push(VadEvent::SegmentReady(self.finish_segment(
                    open,
                    SegmentEndReason::EndOfStream,
                )));
            } else {
                events.push(VadEvent::SegmentDiscarded {
                    segment_id: open.id,
                    reason: "too_short",
                });
            }
        }
        events
    }

    /// What was said so far, once for each pause. If nothing more is said, the
    /// finished segment holds exactly these samples.
    pub fn draft(&mut self) -> Option<AudioSegment> {
        let padding = self.config.samples(self.config.end_padding_ms);
        let min_speech = self.config.samples(self.config.min_speech_ms);
        let open = self.open.as_mut()?;
        if open.silence_samples == 0
            || open.silence_samples < padding
            || open.speech_samples < min_speech
            || open.drafted == open.last_speech_end
        {
            return None;
        }
        open.drafted = open.last_speech_end;
        open.read = open.samples.len();
        let open = open.clone();
        Some(self.finish_segment(open, SegmentEndReason::Silence))
    }

    /// What was said so far in the middle of speaking, once every `every_ms`.
    /// Its last word may be cut off.
    pub fn draft_while_talking(&mut self, every_ms: u32) -> Option<AudioSegment> {
        let every = self.config.samples(every_ms);
        let min_speech = self.config.samples(self.config.min_speech_ms);
        let open = self.open.as_mut()?;
        if open.speech_samples < min_speech || open.samples.len() - open.read < every {
            return None;
        }
        open.read = open.samples.len();
        let open = open.clone();
        Some(self.finish_segment(open, SegmentEndReason::Silence))
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.history.drain();
        self.open = None;
        self.last_dbfs = -120.0;
    }

    pub fn is_speaking(&self) -> bool {
        self.open.is_some()
    }

    pub fn state(&self) -> VadState {
        if self.is_speaking() {
            VadState::Speaking
        } else {
            VadState::Idle
        }
    }

    pub fn last_dbfs(&self) -> f32 {
        self.last_dbfs
    }

    pub fn position_ms(&self) -> u64 {
        self.total_samples * 1000 / u64::from(self.config.sample_rate)
    }

    fn process_frame(&mut self, frame: &[f32], events: &mut Vec<VadEvent>) {
        if frame.is_empty() {
            return;
        }
        self.total_samples += frame.len() as u64;
        self.last_dbfs = rms_dbfs(frame);
        let is_speech = self.last_dbfs >= self.config.speech_threshold_dbfs;
        self.history.push(frame);

        if self.open.is_none() {
            if !is_speech {
                return;
            }
            let id = self.next_segment_id;
            self.next_segment_id += 1;
            let mut samples = if self.config.pre_roll_ms == 0 {
                frame.to_vec()
            } else {
                self.history.snapshot()
            };
            if samples.is_empty() {
                samples.extend_from_slice(frame);
            }
            let start_sample = self.total_samples - samples.len() as u64;
            let last_speech_end = samples.len();
            self.open = Some(OpenSegment {
                id,
                samples,
                start_sample,
                speech_samples: frame.len(),
                silence_samples: 0,
                last_speech_end,
                drafted: 0,
                read: 0,
            });
            events.push(VadEvent::SpeechStarted {
                segment_id: id,
                start_sample,
            });
            return;
        }

        let open = self.open.as_mut().expect("open segment checked above");
        open.samples.extend_from_slice(frame);
        if is_speech {
            open.speech_samples += frame.len();
            open.silence_samples = 0;
            open.last_speech_end = open.samples.len();
        } else {
            open.silence_samples += frame.len();
        }

        let max_samples = self.config.samples(self.config.max_segment_ms);
        let silence_samples = self.config.samples(self.config.end_silence_ms);
        let reason = if open.samples.len() >= max_samples {
            Some(SegmentEndReason::MaxDuration)
        } else if open.silence_samples >= silence_samples {
            Some(SegmentEndReason::Silence)
        } else {
            None
        };
        if let Some(reason) = reason {
            let open = self.open.take().expect("open segment checked above");
            if open.speech_samples >= self.config.samples(self.config.min_speech_ms) {
                events.push(VadEvent::SegmentReady(self.finish_segment(open, reason)));
            } else {
                events.push(VadEvent::SegmentDiscarded {
                    segment_id: open.id,
                    reason: "too_short",
                });
            }
        }
    }

    fn finish_segment(&self, mut open: OpenSegment, reason: SegmentEndReason) -> AudioSegment {
        if reason == SegmentEndReason::Silence || reason == SegmentEndReason::EndOfStream {
            let padded_end = open
                .last_speech_end
                .saturating_add(self.config.samples(self.config.end_padding_ms))
                .min(open.samples.len());
            open.samples.truncate(padded_end);
        }
        let end_sample = open.start_sample + open.samples.len() as u64;
        AudioSegment {
            id: open.id,
            samples: open.samples,
            sample_rate: self.config.sample_rate,
            start_sample: open.start_sample,
            end_sample,
            reason,
        }
    }
}

pub fn rms_dbfs(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let energy = samples
        .iter()
        .map(|sample| {
            let finite = if sample.is_finite() { *sample } else { 0.0 };
            f64::from(finite) * f64::from(finite)
        })
        .sum::<f64>()
        / samples.len() as f64;
    if energy <= 1e-16 {
        -120.0
    } else {
        (10.0 * energy.log10()).max(-120.0) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> VadConfig {
        VadConfig {
            sample_rate: 1_000,
            frame_ms: 10,
            speech_threshold_dbfs: -30.0,
            min_speech_ms: 30,
            end_silence_ms: 30,
            pre_roll_ms: 20,
            end_padding_ms: 10,
            max_segment_ms: 200,
        }
    }

    #[test]
    fn silence_never_reaches_asr() {
        let mut vad = VadSegmenter::new(config()).unwrap();
        assert!(vad.push(&vec![0.0; 1_000]).is_empty());
        assert!(vad.finish().is_empty());
    }

    #[test]
    fn speech_is_segmented_with_pre_roll_and_trimmed_silence() {
        let mut vad = VadSegmenter::new(config()).unwrap();
        let mut events = Vec::new();
        events.extend(vad.push(&vec![0.0; 20]));
        events.extend(vad.push(&vec![0.5; 50]));
        events.extend(vad.push(&vec![0.0; 50]));
        let segment = events
            .into_iter()
            .find_map(|event| match event {
                VadEvent::SegmentReady(segment) => Some(segment),
                _ => None,
            })
            .expect("speech segment");
        assert_eq!(segment.start_sample, 0);
        assert_eq!(segment.samples.len(), 80);
        assert_eq!(segment.reason, SegmentEndReason::Silence);
    }

    #[test]
    fn short_noises_are_discarded() {
        let mut vad = VadSegmenter::new(config()).unwrap();
        let mut events = vad.push(&vec![0.5; 20]);
        events.extend(vad.push(&vec![0.0; 40]));
        assert!(events.iter().any(|event| matches!(
            event,
            VadEvent::SegmentDiscarded {
                reason: "too_short",
                ..
            }
        )));
        assert!(!events.iter().any(|event| matches!(event, VadEvent::SegmentReady(_))));
    }

    #[test]
    fn long_speech_is_split_at_the_configured_limit() {
        let mut vad = VadSegmenter::new(config()).unwrap();
        let events = vad.push(&vec![0.5; 450]);
        let ready: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                VadEvent::SegmentReady(segment) => Some(segment),
                _ => None,
            })
            .collect();
        assert!(ready.len() >= 2);
        assert!(ready.iter().any(|segment| segment.reason == SegmentEndReason::MaxDuration));
    }

    #[test]
    fn arbitrary_chunk_boundaries_do_not_change_segmentation() {
        let audio: Vec<f32> = (0..160)
            .map(|index| if (20..80).contains(&index) { 0.4 } else { 0.0 })
            .collect();
        let mut whole = VadSegmenter::new(config()).unwrap();
        let mut expected = whole.push(&audio);
        expected.extend(whole.finish());
        let mut chunked = VadSegmenter::new(config()).unwrap();
        let mut actual = Vec::new();
        for chunk in audio.chunks(7) {
            actual.extend(chunked.push(chunk));
        }
        actual.extend(chunked.finish());
        assert_eq!(format!("{expected:?}"), format!("{actual:?}"));
    }
}
