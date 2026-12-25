use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::{LatencySeries, LatencyStats, ProbeOutcome, ProbeSample, SeriesError};

use super::model::{
    ConfigError, GamingHealthSnapshot, GamingHealthSource, GamingHealthState, GamingPingConfig,
    MonitorError, ProbeError, ProbeReport, ProbeTarget, GAMING_PAYLOAD_LENGTH, MIN_HEALTH_SAMPLES,
};

const BAD_TIMEOUT_RATIO: f64 = 0.05;
const UNSTABLE_TIMEOUT_RATIO: f64 = 0.01;
const BAD_P95_RTT: Duration = Duration::from_millis(150);
const UNSTABLE_P95_RTT: Duration = Duration::from_millis(80);
const BAD_JITTER: Duration = Duration::from_millis(50);
const UNSTABLE_JITTER: Duration = Duration::from_millis(20);
const UNSTABLE_ERROR_RATIO: f64 = 0.05;
const MAX_ERROR_LENGTH: usize = 512;

pub trait PingProbe: Send + Sync {
    fn probe(
        &mut self,
        target: &ProbeTarget,
        timeout: Duration,
        payload: &[u8],
    ) -> Result<ProbeReport, ProbeError>;
}

pub trait MonitorClock: Send + Sync {
    fn now(&self) -> Duration;
}

#[derive(Debug)]
pub struct MonotonicClock {
    started: Instant,
}

impl Default for MonotonicClock {
    fn default() -> Self {
        Self {
            started: Instant::now(),
        }
    }
}

impl MonitorClock for MonotonicClock {
    fn now(&self) -> Duration {
        self.started.elapsed()
    }
}

#[derive(Clone, Debug)]
pub struct RollingLatencyWindow {
    samples: VecDeque<ProbeSample>,
    capacity: usize,
    max_age: Duration,
}

impl RollingLatencyWindow {
    pub fn new(capacity: usize, max_age: Duration) -> Result<Self, ConfigError> {
        if !(1..=1000).contains(&capacity) {
            return Err(ConfigError::new(
                "rolling window capacity must be between 1 and 1000",
            ));
        }
        if max_age.is_zero() {
            return Err(ConfigError::new("rolling window age must be positive"));
        }
        Ok(Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
            max_age,
        })
    }

    pub fn push(&mut self, sample: ProbeSample) -> Result<(), SeriesError> {
        self.prune(sample.elapsed)?;
        self.samples.push_back(sample);
        while self.samples.len() > self.capacity {
            self.samples.pop_front();
        }
        Ok(())
    }

    pub fn prune(&mut self, now: Duration) -> Result<usize, SeriesError> {
        self.validate_now(now)?;
        let before = self.samples.len();
        while self
            .samples
            .front()
            .is_some_and(|sample| now.saturating_sub(sample.elapsed) > self.max_age)
        {
            self.samples.pop_front();
        }
        Ok(before - self.samples.len())
    }

    pub fn series(&self) -> LatencySeries {
        LatencySeries::from_ordered_samples(self.samples.iter().copied().collect())
    }

    pub fn series_at(&self, now: Duration) -> Result<LatencySeries, SeriesError> {
        self.validate_now(now)?;
        Ok(LatencySeries::from_ordered_samples(
            self.samples
                .iter()
                .filter(|sample| now.saturating_sub(sample.elapsed) <= self.max_age)
                .copied()
                .collect(),
        ))
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    fn validate_now(&self, now: Duration) -> Result<(), SeriesError> {
        if self
            .samples
            .back()
            .is_some_and(|sample| now < sample.elapsed)
        {
            Err(SeriesError::NonMonotonicTimestamp)
        } else {
            Ok(())
        }
    }
}

pub struct GamingPingMonitor {
    config: GamingPingConfig,
    target: ProbeTarget,
    backend: Box<dyn PingProbe>,
    clock: Box<dyn MonitorClock>,
    window: RollingLatencyWindow,
    last_completed_at: Option<Duration>,
    sequence: u64,
    last_error: Option<String>,
    resolved_target: Option<std::net::IpAddr>,
    last_outcome: Option<ProbeOutcome>,
}

impl GamingPingMonitor {
    pub fn new<B, C>(
        config: GamingPingConfig,
        target: ProbeTarget,
        backend: B,
        clock: C,
    ) -> Result<Self, MonitorError>
    where
        B: PingProbe + 'static,
        C: MonitorClock + 'static,
    {
        config.validate()?;
        target.validate()?;
        let window = RollingLatencyWindow::new(config.capacity, config.window)?;
        Ok(Self {
            config,
            target,
            backend: Box::new(backend),
            clock: Box::new(clock),
            window,
            last_completed_at: None,
            sequence: 0,
            last_error: None,
            resolved_target: None,
            last_outcome: None,
        })
    }

    pub fn poll(&mut self) -> Result<Option<GamingHealthSnapshot>, MonitorError> {
        let started = self.clock.now();
        if self
            .last_completed_at
            .is_some_and(|last| started.saturating_sub(last) < self.config.interval)
        {
            return Ok(None);
        }
        let next_sequence = self
            .sequence
            .checked_add(1)
            .ok_or(MonitorError::SequenceOverflow)?;
        let payload = [0_u8; GAMING_PAYLOAD_LENGTH];
        let result = self
            .backend
            .probe(&self.target, self.config.timeout, &payload);
        let finished = self
            .clock
            .now()
            .max(started)
            .max(self.last_completed_at.unwrap_or(Duration::ZERO));
        let (outcome, resolved_target, last_error) = match result {
            Ok(report) => (report.outcome, report.resolved_target, None),
            Err(error) => (
                ProbeOutcome::Error,
                None,
                Some(error.to_string().chars().take(MAX_ERROR_LENGTH).collect()),
            ),
        };
        self.window.push(ProbeSample::new(finished, outcome))?;
        self.sequence = next_sequence;
        self.last_completed_at = Some(finished);
        self.last_outcome = Some(outcome);
        self.resolved_target = resolved_target;
        self.last_error = last_error;
        Ok(Some(self.snapshot_at(finished)))
    }

    pub fn snapshot(&self) -> GamingHealthSnapshot {
        self.snapshot_at(self.clock.now())
    }

    pub fn snapshot_at(&self, now: Duration) -> GamingHealthSnapshot {
        let series = match self.window.series_at(now) {
            Ok(series) => series,
            Err(error) => {
                return self.unavailable_snapshot(
                    now,
                    format!(
                        "Health data is unavailable because the monotonic clock moved backwards: {error}"
                    ),
                );
            }
        };
        let stats = series.stats();
        let samples = series.samples().len();
        let fresh = series.samples().last().is_some_and(|sample| {
            now >= sample.elapsed && now.saturating_sub(sample.elapsed) <= self.config.stale_after
        });
        let error_ratio = (samples != 0).then(|| stats.errors as f64 / samples as f64);
        let (state, reason) = classify_health(stats, samples, error_ratio, fresh);
        GamingHealthSnapshot {
            sequence: self.sequence,
            observed_at: now,
            target: self.target.clone(),
            resolved_target: self.resolved_target,
            state,
            reason,
            fresh,
            samples,
            replies: stats.replies,
            timeouts: stats.timeouts,
            errors: stats.errors,
            mean_rtt: stats.mean_rtt,
            p95_rtt: stats.p95_rtt,
            jitter: stats.jitter,
            timeout_ratio: stats.timeout_ratio,
            error_ratio,
            last_outcome: self.last_outcome,
            last_error: self.last_error.clone(),
        }
    }

    pub fn config(&self) -> &GamingPingConfig {
        &self.config
    }

    pub fn target(&self) -> &ProbeTarget {
        &self.target
    }

    pub fn window(&self) -> &RollingLatencyWindow {
        &self.window
    }

    fn unavailable_snapshot(&self, now: Duration, reason: String) -> GamingHealthSnapshot {
        GamingHealthSnapshot {
            sequence: self.sequence,
            observed_at: now,
            target: self.target.clone(),
            resolved_target: self.resolved_target,
            state: None,
            reason,
            fresh: false,
            samples: 0,
            replies: 0,
            timeouts: 0,
            errors: 0,
            mean_rtt: None,
            p95_rtt: None,
            jitter: None,
            timeout_ratio: None,
            error_ratio: None,
            last_outcome: self.last_outcome,
            last_error: self.last_error.clone(),
        }
    }
}

impl GamingHealthSource for GamingPingMonitor {
    fn read_gaming_health(&self) -> GamingHealthSnapshot {
        self.snapshot()
    }
}

impl GamingHealthSource for Mutex<GamingPingMonitor> {
    fn read_gaming_health(&self) -> GamingHealthSnapshot {
        self.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot()
    }
}

fn classify_health(
    stats: LatencyStats,
    samples: usize,
    error_ratio: Option<f64>,
    fresh: bool,
) -> (Option<GamingHealthState>, String) {
    if samples == 0 {
        return (
            None,
            "No probes have been collected; gaming health is unknown.".to_string(),
        );
    }
    if !fresh {
        return (
            None,
            "Monitoring data is stale; resume explicit polling before using a health verdict."
                .to_string(),
        );
    }
    let measured = stats.replies + stats.timeouts;
    if measured < MIN_HEALTH_SAMPLES {
        return (
            None,
            format!(
                "Collecting a baseline: {measured}/{MIN_HEALTH_SAMPLES} measured probes are available."
            ),
        );
    }

    let timeout_ratio = stats.timeout_ratio.unwrap_or_default();
    let mut bad_reasons = Vec::new();
    if timeout_ratio >= BAD_TIMEOUT_RATIO {
        bad_reasons.push(format!(
            "{}/{} probes timed out ({:.1}%); this can indicate loss or blocked ICMP, not a proven cause",
            stats.timeouts,
            measured,
            timeout_ratio * 100.0
        ));
    }
    if stats.p95_rtt.is_some_and(|rtt| rtt >= BAD_P95_RTT) {
        bad_reasons.push(format!(
            "p95 RTT {} is at or above {}",
            format_millis(stats.p95_rtt),
            format_millis(Some(BAD_P95_RTT))
        ));
    }
    if stats.jitter.is_some_and(|jitter| jitter >= BAD_JITTER) {
        bad_reasons.push(format!(
            "jitter {} is at or above {}",
            format_millis(stats.jitter),
            format_millis(Some(BAD_JITTER))
        ));
    }
    if !bad_reasons.is_empty() {
        return (Some(GamingHealthState::Bad), bad_reasons.join("; "));
    }

    let mut unstable_reasons = Vec::new();
    if timeout_ratio >= UNSTABLE_TIMEOUT_RATIO {
        unstable_reasons.push(format!(
            "timeout ratio {:.1}% is at or above 1.0%",
            timeout_ratio * 100.0
        ));
    }
    if stats.p95_rtt.is_some_and(|rtt| rtt >= UNSTABLE_P95_RTT) {
        unstable_reasons.push(format!(
            "p95 RTT {} is at or above {}",
            format_millis(stats.p95_rtt),
            format_millis(Some(UNSTABLE_P95_RTT))
        ));
    }
    if stats.jitter.is_some_and(|jitter| jitter >= UNSTABLE_JITTER) {
        unstable_reasons.push(format!(
            "jitter {} is at or above {}",
            format_millis(stats.jitter),
            format_millis(Some(UNSTABLE_JITTER))
        ));
    }
    if error_ratio.is_some_and(|ratio| ratio >= UNSTABLE_ERROR_RATIO) {
        unstable_reasons.push(format!(
            "probe error ratio {:.1}% is at or above 5.0%; errors are not counted as loss",
            error_ratio.unwrap_or_default() * 100.0
        ));
    }
    if !unstable_reasons.is_empty() {
        return (
            Some(GamingHealthState::Unstable),
            unstable_reasons.join("; "),
        );
    }
    if stats.replies < 2 || stats.jitter.is_none() {
        return (
            None,
            "Collecting at least two successful replies is required to calculate jitter."
                .to_string(),
        );
    }
    (
        Some(GamingHealthState::Good),
        format!(
            "p95 RTT {}, jitter {}, and timeout ratio {:.1}% are below warning thresholds; ICMP may not match game traffic",
            format_millis(stats.p95_rtt),
            format_millis(stats.jitter),
            timeout_ratio * 100.0
        ),
    )
}

fn format_millis(duration: Option<Duration>) -> String {
    duration.map_or_else(
        || "unavailable".to_string(),
        |duration| format!("{:.1} ms", duration.as_secs_f64() * 1000.0),
    )
}
