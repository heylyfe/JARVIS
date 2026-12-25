use std::time::Duration;

pub const GIB: u64 = 1024 * 1024 * 1024;
pub const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Utilization(pub u16);

impl Utilization {
    pub const fn from_basis_points(value: u16) -> Self {
        Self(value)
    }

    pub const fn basis_points(self) -> u16 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySignal {
    pub commit_bytes: u64,
    pub commit_limit_bytes: u64,
    pub available_bytes: u64,
    pub low_memory_event: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuMemorySignal {
    pub local_usage_bytes: Option<u64>,
    pub local_budget_bytes: Option<u64>,
    pub non_local_usage_bytes: Option<u64>,
    pub non_local_budget_bytes: Option<u64>,
    pub budget_changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForegroundSignal {
    Unknown,
    GameEvidence,
    NoGameEvidence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerSignal {
    Ac,
    Dc,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalSample {
    pub at: Duration,
    pub memory: MemorySignal,
    pub cpu_utilization: Option<Utilization>,
    pub gpu_utilization: Option<Utilization>,
    pub gpu_memory: GpuMemorySignal,
    pub foreground: ForegroundSignal,
    pub power: PowerSignal,
    pub idle_profile: bool,
}

impl SignalSample {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.memory.commit_limit_bytes == 0 {
            return Err("commit limit must be non-zero");
        }
        if self.memory.commit_bytes > self.memory.commit_limit_bytes {
            return Err("commit usage exceeds commit limit");
        }
        validate_gpu_pair(
            self.gpu_memory.local_usage_bytes,
            self.gpu_memory.local_budget_bytes,
            "local GPU usage and budget must be supplied together",
        )?;
        validate_gpu_pair(
            self.gpu_memory.non_local_usage_bytes,
            self.gpu_memory.non_local_budget_bytes,
            "non-local GPU usage and budget must be supplied together",
        )?;
        Ok(())
    }
}

fn validate_gpu_pair(
    usage: Option<u64>,
    budget: Option<u64>,
    message: &'static str,
) -> Result<(), &'static str> {
    if usage.is_some() != budget.is_some() {
        return Err(message);
    }
    if budget == Some(0) {
        return Err("GPU budget must be non-zero when supplied");
    }
    Ok(())
}

pub const fn ratio_at_least(part: u64, whole: u64, threshold_basis_points: u16) -> bool {
    if whole == 0 {
        return false;
    }
    (part as u128) * 10_000 >= (whole as u128) * (threshold_basis_points as u128)
}

pub const fn ratio_at_most(part: u64, whole: u64, threshold_basis_points: u16) -> bool {
    if whole == 0 {
        return false;
    }
    (part as u128) * 10_000 <= (whole as u128) * (threshold_basis_points as u128)
}
