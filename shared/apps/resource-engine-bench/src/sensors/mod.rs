use std::collections::BTreeMap;

#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
pub use windows::{physical_memory, probe_adapter, WindowsSensorSource};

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

/// `GetPerformanceInfo` reports page counts, not bytes.
pub fn pages_to_bytes(pages: usize, page_size: usize) -> u64 {
    (pages as u64).saturating_mul(page_size as u64)
}

/// Names the engine inside a `GPU Engine` instance name. Windows includes
/// the owning process before the adapter and engine part:
/// `pid_1234_luid_0x..._phys_0_eng_0_engtype_3D`.
fn gpu_engine_key(name: &str) -> &str {
    let Some(rest) = name.strip_prefix("pid_") else {
        return name;
    };
    match rest.split_once('_') {
        Some((pid, engine))
            if !pid.is_empty()
                && pid.bytes().all(|byte| byte.is_ascii_digit())
                && !engine.is_empty() =>
        {
            engine
        }
        _ => name,
    }
}

/// Sums the per-process GPU engine instances that share one engine, clamps
/// each engine to 100%, and returns basis points. Task Manager shows the same
/// busiest-engine value; taking the maximum of single processes underreports.
pub(crate) fn group_gpu_engines(
    values: impl IntoIterator<Item = (String, f64)>,
) -> BTreeMap<String, u16> {
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    for (name, value) in values {
        if !value.is_finite() || value < 0.0 {
            continue;
        }
        let key = gpu_engine_key(&name).to_string();
        *totals.entry(key).or_insert(0.0) += value;
    }
    totals
        .into_iter()
        .map(|(name, total)| {
            let clamped = total.clamp(0.0, 100.0);
            (name, (clamped * 100.0).round() as u16)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn performance_info_pages_become_bytes() {
        assert_eq!(pages_to_bytes(1_000, 4_096), 4_096_000);
        assert_eq!(pages_to_bytes(0, 4_096), 0);
        assert_eq!(pages_to_bytes(16_777_216, 4_096), 68_719_476_736);
    }

    #[test]
    fn per_process_gpu_instances_are_summed_per_engine_and_clamped() {
        let engine = "luid_0x00000000_0x00012345_phys_0_eng_0_engtype_3D";
        let copy = "luid_0x00000000_0x00012345_phys_0_eng_1_engtype_Copy";
        let grouped = group_gpu_engines(vec![
            (format!("pid_100_{engine}"), 30.0),
            (format!("pid_200_{engine}"), 20.0),
            (format!("pid_300_{copy}"), 150.0),
            (format!("pid_400_{copy}"), 10.0),
            ("custom".to_string(), 5.0),
            ("pid_not-a-pid_fallback".to_string(), 7.0),
            (format!("pid_500_{engine}"), f64::NAN),
            (format!("pid_600_{engine}"), -1.0),
        ]);
        assert_eq!(grouped.get(engine), Some(&5_000));
        assert_eq!(grouped.get(copy), Some(&10_000));
        assert_eq!(grouped.get("custom"), Some(&500));
        assert_eq!(grouped.get("pid_not-a-pid_fallback"), Some(&700));
        assert_eq!(grouped.len(), 4);
    }
}
