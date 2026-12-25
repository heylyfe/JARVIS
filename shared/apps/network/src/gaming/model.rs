use std::error::Error;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use crate::{ProbeOutcome, SeriesError};

pub const GAMING_PAYLOAD_LENGTH: usize = 32;
pub const MIN_GAMING_PROBE_INTERVAL: Duration = Duration::from_secs(2);
pub const MAX_GAMING_PROBE_INTERVAL: Duration = Duration::from_secs(60);
pub const MAX_GAMING_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
pub const MIN_HEALTH_SAMPLES: usize = 10;
pub const MONITOR_LINE_MAX_CHARS: usize = 320;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProbeTarget {
    Ip(IpAddr),
    Hostname(String),
    Gateway { adapter_id: String },
    PublicDns(PublicDnsProvider),
}

impl ProbeTarget {
    pub fn hostname(value: impl Into<String>) -> Self {
        Self::Hostname(value.into())
    }

    pub fn gateway(adapter_id: impl Into<String>) -> Self {
        Self::Gateway {
            adapter_id: adapter_id.into(),
        }
    }

    pub const fn public_dns(provider: PublicDnsProvider) -> Self {
        Self::PublicDns(provider)
    }

    pub fn validate(&self) -> Result<(), TargetError> {
        match self {
            Self::Ip(IpAddr::V6(_)) => Err(TargetError::Ipv6Unsupported),
            Self::Ip(IpAddr::V4(_)) | Self::PublicDns(_) => Ok(()),
            Self::Hostname(hostname) => {
                if hostname.trim().is_empty()
                    || hostname.contains('\0')
                    || hostname.chars().count() > 253
                {
                    Err(TargetError::InvalidHostname)
                } else {
                    Ok(())
                }
            }
            Self::Gateway { adapter_id } => {
                if adapter_id.trim().is_empty() || adapter_id.contains('\0') {
                    Err(TargetError::InvalidAdapterId)
                } else {
                    Ok(())
                }
            }
        }
    }
}

impl fmt::Display for ProbeTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ip(address) => write!(formatter, "{address}"),
            Self::Hostname(hostname) => formatter.write_str(hostname),
            Self::Gateway { adapter_id } => write!(formatter, "gateway on adapter {adapter_id}"),
            Self::PublicDns(provider) => write!(formatter, "{} public DNS", provider.as_str()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicDnsProvider {
    Cloudflare,
    Google,
    Quad9,
}

impl PublicDnsProvider {
    pub const fn ipv4(self) -> Ipv4Addr {
        match self {
            Self::Cloudflare => Ipv4Addr::new(1, 1, 1, 1),
            Self::Google => Ipv4Addr::new(8, 8, 8, 8),
            Self::Quad9 => Ipv4Addr::new(9, 9, 9, 9),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cloudflare => "Cloudflare",
            Self::Google => "Google",
            Self::Quad9 => "Quad9",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetError {
    InvalidHostname,
    InvalidAdapterId,
    Ipv6Unsupported,
}

impl fmt::Display for TargetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHostname => formatter.write_str(
                "hostname must be non-empty, at most 253 characters, and contain no null",
            ),
            Self::InvalidAdapterId => {
                formatter.write_str("adapter ID must be non-empty and contain no null")
            }
            Self::Ipv6Unsupported => {
                formatter.write_str("IPv6 gaming probes are not supported in this version")
            }
        }
    }
}

impl Error for TargetError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GamingPingConfig {
    pub interval: Duration,
    pub timeout: Duration,
    pub window: Duration,
    pub capacity: usize,
    pub stale_after: Duration,
}

impl Default for GamingPingConfig {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(2),
            timeout: Duration::from_secs(1),
            window: Duration::from_secs(300),
            capacity: 150,
            stale_after: Duration::from_secs(10),
        }
    }
}

impl GamingPingConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.interval < MIN_GAMING_PROBE_INTERVAL {
            return Err(ConfigError::new(
                "probe interval must be at least 2 seconds",
            ));
        }
        if self.interval > MAX_GAMING_PROBE_INTERVAL {
            return Err(ConfigError::new(
                "probe interval must not exceed 60 seconds",
            ));
        }
        if self.timeout.is_zero() || self.timeout > MAX_GAMING_PROBE_TIMEOUT {
            return Err(ConfigError::new(
                "probe timeout must be positive and no greater than 5 seconds",
            ));
        }
        if self.timeout > self.interval {
            return Err(ConfigError::new(
                "probe timeout must not exceed the interval",
            ));
        }
        if !(10..=1000).contains(&self.capacity) {
            return Err(ConfigError::new(
                "sample capacity must be between 10 and 1000",
            ));
        }
        let minimum_window = self
            .interval
            .checked_mul(MIN_HEALTH_SAMPLES as u32)
            .ok_or_else(|| ConfigError::new("probe interval is too large"))?;
        if self.window < minimum_window {
            return Err(ConfigError::new(
                "rolling window must hold at least ten probe intervals",
            ));
        }
        let minimum_stale = self
            .interval
            .checked_mul(2)
            .ok_or_else(|| ConfigError::new("probe interval is too large"))?;
        if self.stale_after < minimum_stale {
            return Err(ConfigError::new(
                "stale interval must be at least two probe intervals",
            ));
        }
        if self.stale_after > self.window {
            return Err(ConfigError::new(
                "stale interval must not exceed the rolling window",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfigError {
    message: &'static str,
}

impl ConfigError {
    pub(crate) const fn new(message: &'static str) -> Self {
        Self { message }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)
    }
}

impl Error for ConfigError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GamingHealthState {
    Good,
    Unstable,
    Bad,
}

impl GamingHealthState {
    pub const fn monitor_explanation(self) -> &'static str {
        match self {
            Self::Good => {
                "Good: latency and jitter are below the warning thresholds for this target."
            }
            Self::Unstable => {
                "Unstable: latency, jitter, timeouts, or probe errors may make the connection feel inconsistent."
            }
            Self::Bad => {
                "Bad: high latency, jitter, or timeouts may interfere with gaming."
            }
        }
    }
}

impl fmt::Display for GamingHealthState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Good => formatter.write_str("good"),
            Self::Unstable => formatter.write_str("unstable"),
            Self::Bad => formatter.write_str("bad"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GamingHealthSnapshot {
    pub sequence: u64,
    pub observed_at: Duration,
    pub target: ProbeTarget,
    pub resolved_target: Option<IpAddr>,
    pub state: Option<GamingHealthState>,
    pub reason: String,
    pub fresh: bool,
    pub samples: usize,
    pub replies: usize,
    pub timeouts: usize,
    pub errors: usize,
    pub mean_rtt: Option<Duration>,
    pub p95_rtt: Option<Duration>,
    pub jitter: Option<Duration>,
    pub timeout_ratio: Option<f64>,
    pub error_ratio: Option<f64>,
    pub last_outcome: Option<ProbeOutcome>,
    pub last_error: Option<String>,
}

impl GamingHealthSnapshot {
    pub fn monitor_line(&self) -> String {
        monitor_line_for(self.state, &self.reason)
    }
}

pub fn monitor_line_for(state: Option<GamingHealthState>, reason: &str) -> String {
    let explanation = state.map_or(
        "Unknown: there is not enough fresh evidence to judge this connection.",
        GamingHealthState::monitor_explanation,
    );
    let combined = format!("{explanation} {reason}");
    let mut line = String::new();
    for character in combined.chars().take(4096) {
        if character.is_control() || character.is_whitespace() {
            if !line.is_empty() && !line.ends_with(' ') {
                line.push(' ');
            }
        } else {
            line.push(character);
        }
        if line.chars().count() >= MONITOR_LINE_MAX_CHARS {
            break;
        }
    }
    line.trim_end().to_string()
}

pub trait GamingHealthSource: Send + Sync {
    fn read_gaming_health(&self) -> GamingHealthSnapshot;
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProbeReport {
    pub outcome: ProbeOutcome,
    pub resolved_target: Option<IpAddr>,
}

impl ProbeReport {
    pub const fn new(outcome: ProbeOutcome, resolved_target: Option<IpAddr>) -> Self {
        Self {
            outcome,
            resolved_target,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeError {
    pub operation: String,
    pub status: Option<u32>,
    pub message: String,
}

impl ProbeError {
    pub fn new(
        operation: impl Into<String>,
        status: Option<u32>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            operation: operation.into(),
            status,
            message: message.into(),
        }
    }
}

impl fmt::Display for ProbeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(
                formatter,
                "{} failed with status {status}: {}",
                self.operation, self.message
            ),
            None => write!(formatter, "{} failed: {}", self.operation, self.message),
        }
    }
}

impl Error for ProbeError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MonitorError {
    Config(ConfigError),
    Target(TargetError),
    Series(SeriesError),
    SequenceOverflow,
}

impl fmt::Display for MonitorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => {
                write!(formatter, "invalid gaming monitor configuration: {error}")
            }
            Self::Target(error) => write!(formatter, "invalid gaming probe target: {error}"),
            Self::Series(error) => write!(formatter, "invalid rolling latency window: {error}"),
            Self::SequenceOverflow => formatter.write_str("gaming probe sequence overflowed"),
        }
    }
}

impl Error for MonitorError {}

impl From<ConfigError> for MonitorError {
    fn from(error: ConfigError) -> Self {
        Self::Config(error)
    }
}

impl From<TargetError> for MonitorError {
    fn from(error: TargetError) -> Self {
        Self::Target(error)
    }
}

impl From<SeriesError> for MonitorError {
    fn from(error: SeriesError) -> Self {
        Self::Series(error)
    }
}
