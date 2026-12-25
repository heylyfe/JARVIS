use std::collections::BTreeMap;
use std::time::Duration;

use resource_engine::{
    ForegroundSignal, GpuMemorySignal, MemorySignal, PowerSignal, SignalSample, Utilization,
};
use serde::{Deserialize, Serialize};

use crate::error::{BenchError, Result};

pub const JSONL_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub commit_bytes: u64,
    pub commit_limit_bytes: u64,
    pub available_bytes: u64,
    pub low_memory_event: bool,
    pub global_available_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterRecord {
    pub index: u32,
    pub name: String,
    pub luid: String,
    pub dedicated_video_memory_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentRecord {
    pub usage_bytes: Option<u64>,
    pub budget_bytes: Option<u64>,
    pub available_for_reservation_bytes: Option<u64>,
    pub current_reservation_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuMemoryRecord {
    pub adapter: AdapterRecord,
    pub process_id: u32,
    pub process_name: String,
    pub node_index: u32,
    pub local: SegmentRecord,
    pub non_local: SegmentRecord,
    pub budget_changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RectRecord {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectRecord {
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForegroundRecord {
    pub valid: bool,
    pub process_id: Option<u32>,
    pub executable_path: Option<String>,
    pub allowlist_match: bool,
    pub quns: Option<u32>,
    pub window_rect: Option<RectRecord>,
    pub monitor_rect: Option<RectRecord>,
    pub fullscreen_width_basis_points: Option<u16>,
    pub fullscreen_height_basis_points: Option<u16>,
    pub game_evidence: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerRecord {
    Ac,
    Dc,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchRecord {
    pub schema_version: u32,
    pub sequence: u64,
    pub recorded_at_unix_ms: i64,
    pub monotonic_ms: u64,
    pub memory: MemoryRecord,
    pub cpu_utilization_basis_points: Option<u16>,
    pub gpu_utilization_basis_points: Option<u16>,
    #[serde(default)]
    pub gpu_engine_utilization_basis_points: BTreeMap<String, u16>,
    pub gpu_memory: GpuMemoryRecord,
    pub foreground: ForegroundRecord,
    pub power: PowerRecord,
    pub idle_seconds: u64,
    pub idle_timeout_seconds: u64,
    pub idle_profile: bool,
    #[serde(default)]
    pub sensor_warnings: Vec<String>,
}

impl BenchRecord {
    pub fn to_signal_sample(&self) -> Result<SignalSample> {
        if self.schema_version != JSONL_SCHEMA_VERSION {
            return Err(BenchError::InvalidRecord(format!(
                "unsupported schema {} at sequence {}",
                self.schema_version, self.sequence
            )));
        }
        let fullscreen = self
            .foreground
            .fullscreen_width_basis_points
            .is_some_and(|value| value >= 9_900)
            && self
                .foreground
                .fullscreen_height_basis_points
                .is_some_and(|value| value >= 9_900);
        let exclusive_d3d = self.foreground.quns == Some(3);
        if !self.gpu_engine_utilization_basis_points.is_empty() {
            let maximum = self
                .gpu_engine_utilization_basis_points
                .values()
                .copied()
                .max()
                .expect("non-empty GPU engine map");
            if self.gpu_utilization_basis_points != Some(maximum) {
                return Err(BenchError::InvalidRecord(format!(
                    "GPU maximum does not match engine values at sequence {}",
                    self.sequence
                )));
            }
        }
        if self.foreground.game_evidence
            && (!self.foreground.valid
                || !self.foreground.allowlist_match
                || (!fullscreen && !exclusive_d3d))
        {
            return Err(BenchError::InvalidRecord(format!(
                "inconsistent game evidence at sequence {}",
                self.sequence
            )));
        }
        let foreground = if self.foreground.game_evidence {
            ForegroundSignal::GameEvidence
        } else if self.foreground.valid {
            ForegroundSignal::NoGameEvidence
        } else {
            ForegroundSignal::Unknown
        };
        let power = match self.power {
            PowerRecord::Ac => PowerSignal::Ac,
            PowerRecord::Dc => PowerSignal::Dc,
            PowerRecord::Unknown => PowerSignal::Unknown,
        };
        let sample = SignalSample {
            at: Duration::from_millis(self.monotonic_ms),
            memory: MemorySignal {
                commit_bytes: self.memory.commit_bytes,
                commit_limit_bytes: self.memory.commit_limit_bytes,
                available_bytes: self.memory.available_bytes,
                low_memory_event: self.memory.low_memory_event,
            },
            cpu_utilization: self
                .cpu_utilization_basis_points
                .map(Utilization::from_basis_points),
            gpu_utilization: self
                .gpu_utilization_basis_points
                .map(Utilization::from_basis_points),
            gpu_memory: GpuMemorySignal {
                local_usage_bytes: self.gpu_memory.local.usage_bytes,
                local_budget_bytes: self.gpu_memory.local.budget_bytes,
                non_local_usage_bytes: self.gpu_memory.non_local.usage_bytes,
                non_local_budget_bytes: self.gpu_memory.non_local.budget_bytes,
                budget_changed: self.gpu_memory.budget_changed,
            },
            foreground,
            power,
            idle_profile: self.idle_profile,
        };
        sample.validate().map_err(|message| {
            BenchError::InvalidRecord(format!("sequence {}: {message}", self.sequence))
        })?;
        Ok(sample)
    }
}
