use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::{ProbeError, ProbeOutcome, ProbeReport, ProbeTarget};

use super::{MonitorClock, PingProbe};

#[derive(Clone, Debug, PartialEq)]
pub struct FakeProbeRequest {
    pub target: ProbeTarget,
    pub timeout: Duration,
    pub payload: Vec<u8>,
}

#[derive(Debug, Default)]
struct FakeProbeState {
    outcomes: VecDeque<Result<ProbeReport, ProbeError>>,
    requests: Vec<FakeProbeRequest>,
}

#[derive(Clone, Debug, Default)]
pub struct FakePingProbe {
    state: Arc<Mutex<FakeProbeState>>,
}

impl FakePingProbe {
    pub fn new(outcomes: impl IntoIterator<Item = ProbeOutcome>) -> Self {
        let probe = Self::default();
        for outcome in outcomes {
            probe.push_report(ProbeReport::new(outcome, None));
        }
        probe
    }

    pub fn push_report(&self, report: ProbeReport) {
        lock_unpoisoned(&self.state).outcomes.push_back(Ok(report));
    }

    pub fn push_error(&self, error: ProbeError) {
        lock_unpoisoned(&self.state).outcomes.push_back(Err(error));
    }

    pub fn requests(&self) -> Vec<FakeProbeRequest> {
        lock_unpoisoned(&self.state).requests.clone()
    }

    pub fn call_count(&self) -> usize {
        lock_unpoisoned(&self.state).requests.len()
    }
}

impl PingProbe for FakePingProbe {
    fn probe(
        &mut self,
        target: &ProbeTarget,
        timeout: Duration,
        payload: &[u8],
    ) -> Result<ProbeReport, ProbeError> {
        let mut state = lock_unpoisoned(&self.state);
        state.requests.push(FakeProbeRequest {
            target: target.clone(),
            timeout,
            payload: payload.to_vec(),
        });
        state.outcomes.pop_front().unwrap_or_else(|| {
            Err(ProbeError::new(
                "FakePingProbe",
                None,
                "no fake outcome was supplied",
            ))
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct FakeClock {
    now: Arc<Mutex<Duration>>,
}

impl FakeClock {
    pub fn new(now: Duration) -> Self {
        Self {
            now: Arc::new(Mutex::new(now)),
        }
    }

    pub fn advance(&self, amount: Duration) {
        *lock_unpoisoned(&self.now) += amount;
    }

    pub fn set(&self, now: Duration) {
        *lock_unpoisoned(&self.now) = now;
    }
}

impl MonitorClock for FakeClock {
    fn now(&self) -> Duration {
        *lock_unpoisoned(&self.now)
    }
}

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
