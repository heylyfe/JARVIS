use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct PipelineMetrics {
    inner: Arc<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    segments_started: AtomicU64,
    segments_completed: AtomicU64,
    dropped_segments: AtomicU64,
    partial_transcripts: AtomicU64,
    errors: AtomicU64,
    cancelled: AtomicU64,
    audio_samples: AtomicU64,
    transcription_us: AtomicU64,
    synthesis_us: AtomicU64,
    playback_us: AtomicU64,
    barge_in_stops: AtomicU64,
    barge_in_stop_total_us: AtomicU64,
    barge_in_stop_max_us: AtomicU64,
    barge_in_timeouts: AtomicU64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MetricsSnapshot {
    pub segments_started: u64,
    pub segments_completed: u64,
    pub dropped_segments: u64,
    pub partial_transcripts: u64,
    pub errors: u64,
    pub cancelled: u64,
    pub audio_samples: u64,
    pub transcription_total_us: u64,
    pub synthesis_total_us: u64,
    pub playback_total_us: u64,
    pub barge_in_stops: u64,
    pub barge_in_stop_total_us: u64,
    pub barge_in_stop_max_us: u64,
    pub barge_in_timeouts: u64,
}

impl PipelineMetrics {
    pub fn snapshot(&self) -> MetricsSnapshot {
        let inner = &self.inner;
        MetricsSnapshot {
            segments_started: inner.segments_started.load(Ordering::Relaxed),
            segments_completed: inner.segments_completed.load(Ordering::Relaxed),
            dropped_segments: inner.dropped_segments.load(Ordering::Relaxed),
            partial_transcripts: inner.partial_transcripts.load(Ordering::Relaxed),
            errors: inner.errors.load(Ordering::Relaxed),
            cancelled: inner.cancelled.load(Ordering::Relaxed),
            audio_samples: inner.audio_samples.load(Ordering::Relaxed),
            transcription_total_us: inner.transcription_us.load(Ordering::Relaxed),
            synthesis_total_us: inner.synthesis_us.load(Ordering::Relaxed),
            playback_total_us: inner.playback_us.load(Ordering::Relaxed),
            barge_in_stops: inner.barge_in_stops.load(Ordering::Relaxed),
            barge_in_stop_total_us: inner.barge_in_stop_total_us.load(Ordering::Relaxed),
            barge_in_stop_max_us: inner.barge_in_stop_max_us.load(Ordering::Relaxed),
            barge_in_timeouts: inner.barge_in_timeouts.load(Ordering::Relaxed),
        }
    }

    pub fn segment_started(&self) {
        self.inner.segments_started.fetch_add(1, Ordering::Relaxed);
    }

    pub fn segment_completed(&self) {
        self.inner.segments_completed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn segment_dropped(&self) {
        self.inner.dropped_segments.fetch_add(1, Ordering::Relaxed);
    }

    pub fn partial(&self) {
        self.inner.partial_transcripts.fetch_add(1, Ordering::Relaxed);
    }

    pub fn error(&self) {
        self.inner.errors.fetch_add(1, Ordering::Relaxed);
    }

    pub fn cancelled(&self) {
        self.inner.cancelled.fetch_add(1, Ordering::Relaxed);
    }

    pub fn audio(&self, samples: usize) {
        self.inner
            .audio_samples
            .fetch_add(samples as u64, Ordering::Relaxed);
    }

    pub fn transcription(&self, duration: Duration) {
        self.inner
            .transcription_us
            .fetch_add(duration.as_micros() as u64, Ordering::Relaxed);
    }

    pub fn synthesis(&self, duration: Duration) {
        self.inner
            .synthesis_us
            .fetch_add(duration.as_micros() as u64, Ordering::Relaxed);
    }

    pub fn playback(&self, duration: Duration) {
        self.inner
            .playback_us
            .fetch_add(duration.as_micros() as u64, Ordering::Relaxed);
    }

    pub fn barge_in_stop(&self, duration: Duration) {
        let micros = duration.as_micros() as u64;
        self.inner.barge_in_stops.fetch_add(1, Ordering::Relaxed);
        self.inner
            .barge_in_stop_total_us
            .fetch_add(micros, Ordering::Relaxed);
        self.inner
            .barge_in_stop_max_us
            .fetch_max(micros, Ordering::Relaxed);
    }

    pub fn barge_in_timeout(&self) {
        self.inner.barge_in_timeouts.fetch_add(1, Ordering::Relaxed);
    }
}
