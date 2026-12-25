use std::collections::VecDeque;

use crate::contract::OverrideV1;
use crate::policy::{PolicyConfig, PolicyEngine, PolicyError, PolicyOutput, StateTransition};
use crate::sensor::SensorSource;
use crate::signal::SignalSample;

#[derive(Clone, Debug, Default)]
pub struct FakeSensorSource {
    samples: VecDeque<SignalSample>,
}

impl FakeSensorSource {
    pub fn new(samples: Vec<SignalSample>) -> Self {
        Self {
            samples: samples.into(),
        }
    }

    pub fn push_back(&mut self, sample: SignalSample) {
        self.samples.push_back(sample);
    }

    pub fn remaining(&self) -> usize {
        self.samples.len()
    }
}

impl SensorSource for FakeSensorSource {
    fn next_sample(&mut self) -> Result<Option<SignalSample>, crate::sensor::SensorError> {
        Ok(self.samples.pop_front())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayEvent {
    pub sample: SignalSample,
    pub override_request: Option<OverrideV1>,
}

impl ReplayEvent {
    pub fn new(sample: SignalSample) -> Self {
        Self {
            sample,
            override_request: None,
        }
    }

    pub fn with_override(sample: SignalSample, override_request: OverrideV1) -> Self {
        Self {
            sample,
            override_request: Some(override_request),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplayReport {
    pub outputs: Vec<PolicyOutput>,
    pub transitions: Vec<StateTransition>,
}

pub struct ReplayHarness {
    engine: PolicyEngine,
    sensors: FakeSensorSource,
    overrides: VecDeque<Option<OverrideV1>>,
}

impl ReplayHarness {
    pub fn new(config: PolicyConfig, events: Vec<ReplayEvent>) -> Result<Self, PolicyError> {
        let (samples, overrides): (Vec<_>, Vec<_>) = events
            .into_iter()
            .map(|event| (event.sample, event.override_request))
            .unzip();
        Ok(Self {
            engine: PolicyEngine::new(config)?,
            sensors: FakeSensorSource::new(samples),
            overrides: overrides.into(),
        })
    }

    pub fn run(mut self) -> Result<ReplayReport, PolicyError> {
        let mut report = ReplayReport::default();
        loop {
            let override_request = self.overrides.pop_front().flatten();
            let Some(output) = self.engine.step(&mut self.sensors, override_request)? else {
                break;
            };
            if let Some(transition) = output.transition {
                report.transitions.push(transition);
            }
            report.outputs.push(output);
        }
        if !self.overrides.is_empty() {
            return Err(PolicyError::InvalidSample(
                "replay override count does not match sample count",
            ));
        }
        Ok(report)
    }
}

pub fn run_replay(
    config: PolicyConfig,
    events: Vec<ReplayEvent>,
) -> Result<ReplayReport, PolicyError> {
    ReplayHarness::new(config, events)?.run()
}
