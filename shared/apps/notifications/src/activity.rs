use resource_engine::{PolicyConfig, PolicyEngine, PolicyState, SensorSource};

pub trait ActivityPoll {
    fn poll(&mut self) -> Result<PolicyState, String>;

    /// Why the last `poll` did not say Normal, in a few plain words.
    fn why(&self) -> Option<String> {
        None
    }
}

pub struct ResourceEngineActivity<S> {
    engine: PolicyEngine,
    sensors: S,
    state: PolicyState,
    degraded: bool,
    recovery_samples: u8,
}

impl<S: SensorSource> ResourceEngineActivity<S> {
    pub fn new(config: PolicyConfig, sensors: S) -> Result<Self, String> {
        let engine = PolicyEngine::new(config).map_err(|error| error.to_string())?;
        Ok(Self {
            engine,
            sensors,
            state: PolicyState::Gaming,
            degraded: false,
            recovery_samples: 0,
        })
    }

    pub fn state(&self) -> PolicyState {
        self.state
    }
}

impl<S: SensorSource> ActivityPoll for ResourceEngineActivity<S> {
    fn poll(&mut self) -> Result<PolicyState, String> {
        match self.engine.step(&mut self.sensors, None) {
            Ok(_) => {
                if let Some(state) = self.engine.state() {
                    if self.degraded {
                        self.recovery_samples = self.recovery_samples.saturating_add(1);
                        if self.recovery_samples >= 2 {
                            self.state = state;
                            self.degraded = false;
                            self.recovery_samples = 0;
                        }
                    } else {
                        self.state = state;
                    }
                }
                Ok(self.state)
            }
            Err(error) => {
                self.state = PolicyState::Gaming;
                self.degraded = true;
                self.recovery_samples = 0;
                Err(error.to_string())
            }
        }
    }
}

impl crate::FixedActivity {
    pub fn new(state: PolicyState) -> Self {
        Self(state)
    }
}

impl ActivityPoll for crate::FixedActivity {
    fn poll(&mut self) -> Result<PolicyState, String> {
        Ok(self.0)
    }
}
