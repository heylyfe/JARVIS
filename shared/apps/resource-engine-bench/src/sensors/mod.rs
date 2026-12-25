#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
pub use windows::{physical_memory, WindowsSensorSource};

#[cfg(not(windows))]
pub use unsupported::UnsupportedSensorSource as WindowsSensorSource;

#[derive(Clone, Debug)]
pub struct SensorOptions {
    pub game_allowlist: Vec<String>,
    pub idle_timeout_seconds: u64,
    pub adapter_index: Option<u32>,
    pub node_index: u32,
}

impl Default for SensorOptions {
    fn default() -> Self {
        Self {
            game_allowlist: Vec::new(),
            idle_timeout_seconds: 900,
            adapter_index: None,
            node_index: 0,
        }
    }
}

#[cfg(not(windows))]
mod unsupported {
    use resource_engine::{SensorError, SensorSource, SignalSample};

    use super::SensorOptions;
    use crate::model::{AdapterRecord, BenchRecord};

    pub struct UnsupportedSensorSource;

    impl UnsupportedSensorSource {
        pub fn new(_options: SensorOptions) -> Result<Self, String> {
            Err(
                "live recording requires Windows; use replay with a recorded JSONL file"
                    .to_string(),
            )
        }

        pub fn last_record(&self) -> Option<&BenchRecord> {
            None
        }

        pub fn adapter(&self) -> Option<AdapterRecord> {
            None
        }

        pub fn last_error(&self) -> Option<&str> {
            Some("live recording requires Windows")
        }

        pub fn allowlist_entries(&self) -> usize {
            0
        }
    }

    impl SensorSource for UnsupportedSensorSource {
        fn next_sample(&mut self) -> Result<Option<SignalSample>, SensorError> {
            Err(SensorError::Unavailable)
        }
    }
}
