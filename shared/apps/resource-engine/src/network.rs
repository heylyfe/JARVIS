use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use network_diagnostics::{GamingHealthSnapshot, GamingHealthSource, GamingHealthState};

pub const NETWORK_ADAPTER_CONTRACT_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkHealthState {
    Good,
    Unstable,
    Bad,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NetworkHealthSignalV1 {
    pub contract_version: u16,
    pub sequence: u64,
    pub observed_at: Duration,
    pub target: String,
    pub resolved_target: Option<IpAddr>,
    pub state: Option<NetworkHealthState>,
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
    pub last_error: Option<String>,
}

impl NetworkHealthSignalV1 {
    pub fn monitor_line(&self) -> String {
        let state = self.state.map(|state| match state {
            NetworkHealthState::Good => GamingHealthState::Good,
            NetworkHealthState::Unstable => GamingHealthState::Unstable,
            NetworkHealthState::Bad => GamingHealthState::Bad,
        });
        network_diagnostics::monitor_line_for(state, &self.reason)
    }
}

pub trait NetworkSignalSource: Send + Sync {
    fn read_network_signal(&self) -> NetworkHealthSignalV1;
}

#[derive(Clone)]
pub struct NetworkHealthAdapter {
    source: Arc<dyn GamingHealthSource>,
}

impl NetworkHealthAdapter {
    pub fn new(source: Arc<dyn GamingHealthSource>) -> Self {
        Self { source }
    }

    pub fn read(&self) -> NetworkHealthSignalV1 {
        map_snapshot(self.source.read_gaming_health())
    }
}

impl NetworkSignalSource for NetworkHealthAdapter {
    fn read_network_signal(&self) -> NetworkHealthSignalV1 {
        self.read()
    }
}

fn map_snapshot(snapshot: GamingHealthSnapshot) -> NetworkHealthSignalV1 {
    NetworkHealthSignalV1 {
        contract_version: NETWORK_ADAPTER_CONTRACT_VERSION,
        sequence: snapshot.sequence,
        observed_at: snapshot.observed_at,
        target: snapshot.target.to_string(),
        resolved_target: snapshot.resolved_target,
        state: snapshot.state.map(|state| match state {
            GamingHealthState::Good => NetworkHealthState::Good,
            GamingHealthState::Unstable => NetworkHealthState::Unstable,
            GamingHealthState::Bad => NetworkHealthState::Bad,
        }),
        reason: snapshot.reason,
        fresh: snapshot.fresh,
        samples: snapshot.samples,
        replies: snapshot.replies,
        timeouts: snapshot.timeouts,
        errors: snapshot.errors,
        mean_rtt: snapshot.mean_rtt,
        p95_rtt: snapshot.p95_rtt,
        jitter: snapshot.jitter,
        timeout_ratio: snapshot.timeout_ratio,
        error_ratio: snapshot.error_ratio,
        last_error: snapshot.last_error,
    }
}
