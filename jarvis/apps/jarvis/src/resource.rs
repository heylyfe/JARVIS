use std::time::{Duration, Instant};

pub const DEFAULT_RESIDENT_BUDGET_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForegroundClass {
    Normal,
    HeavyApp,
    Gaming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceState {
    Standby,
    Normal,
    HeavyApp,
    Gaming,
    Pressure,
}

impl ResourceState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standby => "standby",
            Self::Normal => "normal",
            Self::HeavyApp => "heavy_app",
            Self::Gaming => "gaming",
            Self::Pressure => "pressure",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ResourceSample {
    pub available_memory_bytes: u64,
    pub memory_pressure: bool,
    pub foreground: ForegroundClass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceBudget {
    pub private_resident_bytes: u64,
    pub shared_resident_bytes: u64,
    pub resident_bytes: u64,
    pub private_commit_bytes: u64,
    pub virtual_bytes: u64,
    pub dedicated_vram_bytes: u64,
    pub shared_vram_bytes: u64,
    pub total_vram_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ResourcePolicy {
    pub minimum_available_memory_bytes: u64,
    pub normal: ResourceBudget,
    pub heavy_app: ResourceBudget,
    pub gaming: ResourceBudget,
    pub pressure: ResourceBudget,
    pub standby: ResourceBudget,
    pub hysteresis_samples: usize,
    pub recovery_samples: usize,
    pub recovery_cooldown: Duration,
}

impl Default for ResourcePolicy {
    fn default() -> Self {
        let gib = 1024u64.pow(3);
        Self {
            minimum_available_memory_bytes: 2 * gib,
            normal: ResourceBudget {
                private_resident_bytes: u64::MAX,
                shared_resident_bytes: u64::MAX,
                resident_bytes: DEFAULT_RESIDENT_BUDGET_BYTES,
                private_commit_bytes: u64::MAX,
                virtual_bytes: u64::MAX,
                dedicated_vram_bytes: 6 * gib,
                shared_vram_bytes: 6 * gib,
                total_vram_bytes: 6 * gib,
            },
            heavy_app: ResourceBudget {
                private_resident_bytes: u64::MAX,
                shared_resident_bytes: u64::MAX,
                resident_bytes: DEFAULT_RESIDENT_BUDGET_BYTES,
                private_commit_bytes: u64::MAX,
                virtual_bytes: u64::MAX,
                dedicated_vram_bytes: 4 * gib,
                shared_vram_bytes: 4 * gib,
                total_vram_bytes: 4 * gib,
            },
            gaming: ResourceBudget {
                private_resident_bytes: u64::MAX,
                shared_resident_bytes: u64::MAX,
                resident_bytes: DEFAULT_RESIDENT_BUDGET_BYTES,
                private_commit_bytes: u64::MAX,
                virtual_bytes: u64::MAX,
                dedicated_vram_bytes: 2 * gib,
                shared_vram_bytes: 2 * gib,
                total_vram_bytes: 2 * gib,
            },
            pressure: ResourceBudget {
                private_resident_bytes: 0,
                shared_resident_bytes: 0,
                resident_bytes: 0,
                private_commit_bytes: 0,
                virtual_bytes: 0,
                dedicated_vram_bytes: 0,
                shared_vram_bytes: 0,
                total_vram_bytes: 0,
            },
            standby: ResourceBudget {
                private_resident_bytes: 0,
                shared_resident_bytes: 0,
                resident_bytes: 0,
                private_commit_bytes: 0,
                virtual_bytes: 0,
                dedicated_vram_bytes: 0,
                shared_vram_bytes: 0,
                total_vram_bytes: 0,
            },
            hysteresis_samples: 2,
            recovery_samples: 3,
            recovery_cooldown: Duration::from_secs(30),
        }
    }
}

impl ResourcePolicy {
    pub fn with_resident_budget_bytes(mut self, resident_bytes: u64) -> Self {
        self.normal.resident_bytes = resident_bytes;
        self.heavy_app.resident_bytes = resident_bytes;
        self.gaming.resident_bytes = resident_bytes;
        self
    }

    pub fn budget(&self, state: ResourceState) -> ResourceBudget {
        match state {
            ResourceState::Normal => self.normal,
            ResourceState::HeavyApp => self.heavy_app,
            ResourceState::Gaming => self.gaming,
            ResourceState::Pressure => self.pressure,
            ResourceState::Standby => self.standby,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ResourceGovernor {
    state: ResourceState,
    policy: ResourcePolicy,
    candidate: Option<ResourceState>,
    candidate_samples: usize,
    last_transition: Option<Instant>,
}

impl Default for ResourceGovernor {
    fn default() -> Self {
        Self::new(ResourcePolicy::default())
    }
}

impl ResourceGovernor {
    pub fn new(policy: ResourcePolicy) -> Self {
        Self {
            state: ResourceState::Normal,
            policy,
            candidate: None,
            candidate_samples: 0,
            last_transition: None,
        }
    }

    pub fn observe(&mut self, sample: ResourceSample, now: Instant) -> ResourceState {
        let desired = if sample.memory_pressure
            || sample.available_memory_bytes < self.policy.minimum_available_memory_bytes
        {
            ResourceState::Pressure
        } else {
            match sample.foreground {
                ForegroundClass::Normal => ResourceState::Normal,
                ForegroundClass::HeavyApp => ResourceState::HeavyApp,
                ForegroundClass::Gaming => ResourceState::Gaming,
            }
        };
        if desired == self.state {
            self.reset_candidate();
            return self.state;
        }
        if self.candidate != Some(desired) {
            self.candidate = Some(desired);
            self.candidate_samples = 1;
        } else {
            self.candidate_samples = self.candidate_samples.saturating_add(1);
        }
        let required = if desired == ResourceState::Pressure {
            1
        } else if self.state == ResourceState::Pressure && desired == ResourceState::Normal {
            self.policy.recovery_samples.max(1)
        } else {
            self.policy.hysteresis_samples.max(1)
        };
        if self.candidate_samples < required {
            return self.state;
        }
        if self.state == ResourceState::Pressure
            && desired == ResourceState::Normal
            && self.last_transition.is_some_and(|last| {
                now.duration_since(last) < self.policy.recovery_cooldown
            })
        {
            return self.state;
        }
        self.transition(desired, now);
        self.state
    }

    pub fn standby(&mut self, now: Instant) {
        self.transition(ResourceState::Standby, now);
    }

    /// Leaves standby at once, without waiting for calm samples.
    pub fn wake(&mut self, now: Instant) {
        if self.state == ResourceState::Standby {
            self.transition(ResourceState::Normal, now);
        }
    }

    fn transition(&mut self, state: ResourceState, now: Instant) {
        self.state = state;
        self.last_transition = Some(now);
        self.reset_candidate();
    }

    fn reset_candidate(&mut self) {
        self.candidate = None;
        self.candidate_samples = 0;
    }

    pub fn state(&self) -> ResourceState {
        self.state
    }

    pub fn budget(&self) -> ResourceBudget {
        self.policy.budget(self.state)
    }

    pub fn policy(&self) -> &ResourcePolicy {
        &self.policy
    }
}
