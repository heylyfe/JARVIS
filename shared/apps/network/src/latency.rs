use std::error::Error;
use std::fmt;
use std::time::Duration;

use crate::Advice;

const HIGH_TIMEOUT_RATIO: f64 = 0.05;
const HIGH_P95_RTT: Duration = Duration::from_millis(150);
const MAX_RENDER_WIDTH: usize = 256;
const SPARKLINE: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeSample {
    pub elapsed: Duration,
    pub outcome: ProbeOutcome,
}

impl ProbeSample {
    pub const fn new(elapsed: Duration, outcome: ProbeOutcome) -> Self {
        Self { elapsed, outcome }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProbeOutcome {
    Reply(Duration),
    Timeout,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LatencySeries {
    samples: Vec<ProbeSample>,
}

impl LatencySeries {
    pub fn new(samples: Vec<ProbeSample>) -> Result<Self, SeriesError> {
        if samples
            .windows(2)
            .any(|pair| pair[1].elapsed < pair[0].elapsed)
        {
            return Err(SeriesError::NonMonotonicTimestamp);
        }
        Ok(Self::from_ordered_samples(samples))
    }

    pub(crate) fn from_ordered_samples(samples: Vec<ProbeSample>) -> Self {
        debug_assert!(samples
            .windows(2)
            .all(|pair| pair[1].elapsed >= pair[0].elapsed));
        Self { samples }
    }

    pub fn samples(&self) -> &[ProbeSample] {
        &self.samples
    }

    pub fn stats(&self) -> LatencyStats {
        let mut replies = self
            .samples
            .iter()
            .filter_map(|sample| match sample.outcome {
                ProbeOutcome::Reply(round_trip) => Some(round_trip),
                _ => None,
            })
            .collect::<Vec<_>>();
        let timeouts = self
            .samples
            .iter()
            .filter(|sample| sample.outcome == ProbeOutcome::Timeout)
            .count();
        let errors = self
            .samples
            .iter()
            .filter(|sample| sample.outcome == ProbeOutcome::Error)
            .count();
        let measured = replies.len() + timeouts;
        let timeout_ratio = (measured != 0).then(|| timeouts as f64 / measured as f64);
        let mean_rtt = mean_duration(&replies);
        let jitter = jitter_duration(&replies);
        replies.sort();
        let p95_rtt = replies
            .len()
            .checked_sub(1)
            .map(|_| nearest_rank(&replies, 95));
        LatencyStats {
            replies: replies.len(),
            timeouts,
            errors,
            timeout_ratio,
            mean_rtt,
            jitter,
            p95_rtt,
        }
    }

    pub fn render(&self, width: usize) -> String {
        let width = width.min(MAX_RENDER_WIDTH);
        if width == 0 {
            return String::new();
        }
        if self.samples.is_empty() {
            return "latency: no data\nloss: no data\n".to_string();
        }

        let mut buckets = vec![GraphBucket::default(); width];
        let start = self.samples[0].elapsed;
        let span = self.samples[self.samples.len() - 1].elapsed - start;
        for (index, sample) in self.samples.iter().enumerate() {
            let position = bucket_position(
                index,
                self.samples.len(),
                width,
                sample.elapsed - start,
                span,
            );
            let bucket = &mut buckets[position];
            bucket.samples = true;
            match sample.outcome {
                ProbeOutcome::Reply(round_trip) => {
                    bucket.reply = true;
                    bucket.peak = Some(
                        bucket
                            .peak
                            .map_or(round_trip, |current| current.max(round_trip)),
                    );
                }
                ProbeOutcome::Timeout => bucket.timeout = true,
                ProbeOutcome::Error => bucket.error = true,
            }
        }

        let maximum = buckets.iter().filter_map(|bucket| bucket.peak).max();
        let latency = buckets
            .iter()
            .map(|bucket| match (bucket.samples, bucket.peak, maximum) {
                (false, _, _) => ' ',
                (true, None, _) => '?',
                (true, Some(peak), Some(maximum)) => {
                    let level = if maximum.is_zero() {
                        0
                    } else {
                        (peak.as_secs_f64() / maximum.as_secs_f64() * 7.0).round() as usize
                    };
                    SPARKLINE[level.min(7)]
                }
                (true, Some(_), None) => '?',
            })
            .collect::<String>();
        let loss = buckets
            .iter()
            .map(
                |bucket| match (bucket.samples, bucket.error, bucket.timeout, bucket.reply) {
                    (false, _, _, _) => ' ',
                    (true, true, timeout, reply) if timeout || reply => '!',
                    (true, true, _, _) => 'E',
                    (true, false, true, true) => '!',
                    (true, false, true, _) => 'X',
                    (true, false, false, true) => '.',
                    (true, false, false, false) => '?',
                },
            )
            .collect::<String>();
        format!("latency (peak RTT): {latency}\nloss (X=timeout E=error !=mixed): {loss}\n")
    }

    pub fn advice(&self) -> Advice {
        let stats = self.stats();
        let measured = stats.replies + stats.timeouts;
        let evidence = format!(
            "replies={}, timeouts={}, errors excluded={}, mean RTT={}, jitter={}, p95 RTT={}",
            stats.replies,
            stats.timeouts,
            stats.errors,
            format_optional_duration(stats.mean_rtt),
            format_optional_duration(stats.jitter),
            format_optional_duration(stats.p95_rtt)
        );
        if measured == 0 {
            return Advice::new(
                "No latency verdict is available; collect successful probes or timeouts before drawing a conclusion.",
                evidence,
            );
        }
        if stats
            .timeout_ratio
            .is_some_and(|ratio| ratio >= HIGH_TIMEOUT_RATIO)
        {
            return Advice::new(
                "Possible packet loss or blocked probes; compare Wi-Fi, the router, and target/firewall behavior before changing settings.",
                format!(
                    "{}/{} probes timed out ({:.1}%), with {} probe errors excluded; {}",
                    stats.timeouts,
                    measured,
                    stats.timeout_ratio.unwrap_or_default() * 100.0,
                    stats.errors,
                    evidence
                ),
            );
        }
        if stats.p95_rtt.is_some_and(|rtt| rtt >= HIGH_P95_RTT) {
            return Advice::new(
                "Latency is high in these samples; compare a wired connection and the router/ISP path before changing settings.",
                evidence,
            );
        }
        Advice::new(
            "No targeted latency/timeout issue was detected in these samples; other paths may still be unhealthy.",
            evidence,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatencyStats {
    pub replies: usize,
    pub timeouts: usize,
    pub errors: usize,
    pub timeout_ratio: Option<f64>,
    pub mean_rtt: Option<Duration>,
    pub jitter: Option<Duration>,
    pub p95_rtt: Option<Duration>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeriesError {
    NonMonotonicTimestamp,
}

impl fmt::Display for SeriesError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonMonotonicTimestamp => {
                write!(formatter, "probe timestamps must be nondecreasing")
            }
        }
    }
}

impl Error for SeriesError {}

#[derive(Clone, Copy, Default)]
struct GraphBucket {
    samples: bool,
    reply: bool,
    timeout: bool,
    error: bool,
    peak: Option<Duration>,
}

fn bucket_position(
    index: usize,
    sample_count: usize,
    width: usize,
    offset: Duration,
    span: Duration,
) -> usize {
    if span.is_zero() {
        if sample_count <= 1 || width <= 1 {
            return 0;
        }
        return ((index as u128 * (width - 1) as u128) / (sample_count - 1) as u128) as usize;
    }
    let position =
        (offset.as_secs_f64() / span.as_secs_f64() * (width - 1) as f64).round() as usize;
    position.min(width - 1)
}

fn mean_duration(values: &[Duration]) -> Option<Duration> {
    if values.is_empty() {
        return None;
    }
    let total = values.iter().map(Duration::as_nanos).sum::<u128>();
    Some(duration_from_nanos(total / values.len() as u128))
}

fn jitter_duration(values: &[Duration]) -> Option<Duration> {
    if values.len() < 2 {
        return None;
    }
    let deltas = values
        .windows(2)
        .map(|pair| pair[1].abs_diff(pair[0]))
        .collect::<Vec<_>>();
    mean_duration(&deltas)
}

fn nearest_rank(sorted_values: &[Duration], percentile: usize) -> Duration {
    let rank = sorted_values
        .len()
        .saturating_mul(percentile)
        .div_ceil(100)
        .max(1);
    sorted_values[rank - 1]
}

fn duration_from_nanos(nanos: u128) -> Duration {
    let seconds = nanos / 1_000_000_000;
    if seconds > u64::MAX as u128 {
        return Duration::MAX;
    }
    Duration::new(seconds as u64, (nanos % 1_000_000_000) as u32)
}

fn format_optional_duration(value: Option<Duration>) -> String {
    value.map_or_else(
        || "unavailable".to_string(),
        |duration| format!("{:.1} ms", duration.as_secs_f64() * 1000.0),
    )
}
