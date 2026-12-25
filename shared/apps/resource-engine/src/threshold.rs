use std::time::Duration;

use crate::signal::GIB;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DwellThreshold {
    pub enter_after: Duration,
    pub exit_after: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressureThresholds {
    pub enter_commit_basis_points: u16,
    pub exit_commit_basis_points: u16,
    pub enter_available_bytes: u64,
    pub exit_available_bytes: u64,
    pub warning: DwellThreshold,
    pub critical_enter_commit_basis_points: u16,
    pub critical_exit_commit_basis_points: u16,
    pub critical_enter_available_bytes: u64,
    pub critical_exit_available_bytes: u64,
    pub critical: DwellThreshold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtilizationThreshold {
    pub enter_basis_points: u16,
    pub exit_basis_points: u16,
    pub dwell: DwellThreshold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerGpuThreshold {
    pub enter_basis_points: u16,
    pub exit_basis_points: u16,
    pub dwell: DwellThreshold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cooldowns {
    pub after_normal_unload: Duration,
    pub after_gaming_or_pressure: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    pub pressure: PressureThresholds,
    pub gaming: DwellThreshold,
    pub cpu_high: UtilizationThreshold,
    pub gpu_high: UtilizationThreshold,
    pub worker_gpu: WorkerGpuThreshold,
    pub power_restore_after: Duration,
    pub cooldowns: Cooldowns,
    pub directive_ttl: Duration,
    pub unload_grace: Duration,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            pressure: PressureThresholds {
                enter_commit_basis_points: 9_000,
                exit_commit_basis_points: 8_000,
                enter_available_bytes: 2 * GIB,
                exit_available_bytes: 3 * GIB,
                warning: DwellThreshold {
                    enter_after: Duration::from_secs(4),
                    exit_after: Duration::from_secs(20),
                },
                critical_enter_commit_basis_points: 9_500,
                critical_exit_commit_basis_points: 8_500,
                critical_enter_available_bytes: GIB,
                critical_exit_available_bytes: 2 * GIB,
                critical: DwellThreshold {
                    enter_after: Duration::from_secs(4),
                    exit_after: Duration::from_secs(30),
                },
            },
            gaming: DwellThreshold {
                enter_after: Duration::from_secs(5),
                exit_after: Duration::from_secs(15),
            },
            cpu_high: UtilizationThreshold {
                enter_basis_points: 8_500,
                exit_basis_points: 6_500,
                dwell: DwellThreshold {
                    enter_after: Duration::from_secs(10),
                    exit_after: Duration::from_secs(20),
                },
            },
            gpu_high: UtilizationThreshold {
                enter_basis_points: 9_000,
                exit_basis_points: 7_000,
                dwell: DwellThreshold {
                    enter_after: Duration::from_secs(10),
                    exit_after: Duration::from_secs(20),
                },
            },
            worker_gpu: WorkerGpuThreshold {
                enter_basis_points: 9_000,
                exit_basis_points: 7_000,
                dwell: DwellThreshold {
                    enter_after: Duration::from_secs(10),
                    exit_after: Duration::from_secs(30),
                },
            },
            power_restore_after: Duration::from_secs(30),
            cooldowns: Cooldowns {
                after_normal_unload: Duration::from_secs(60),
                after_gaming_or_pressure: Duration::from_secs(120),
            },
            directive_ttl: Duration::from_secs(30),
            unload_grace: Duration::from_secs(5),
        }
    }
}

impl Thresholds {
    pub fn validate(&self) -> Result<(), &'static str> {
        validate_pair(
            self.pressure.enter_commit_basis_points,
            self.pressure.exit_commit_basis_points,
            "pressure commit thresholds",
        )?;
        validate_pair(
            self.pressure.critical_enter_commit_basis_points,
            self.pressure.critical_exit_commit_basis_points,
            "critical commit thresholds",
        )?;
        validate_pair(
            self.cpu_high.enter_basis_points,
            self.cpu_high.exit_basis_points,
            "CPU thresholds",
        )?;
        validate_pair(
            self.gpu_high.enter_basis_points,
            self.gpu_high.exit_basis_points,
            "GPU thresholds",
        )?;
        validate_pair(
            self.worker_gpu.enter_basis_points,
            self.worker_gpu.exit_basis_points,
            "worker GPU thresholds",
        )?;
        if self.pressure.critical_enter_commit_basis_points
            < self.pressure.enter_commit_basis_points
            || self.pressure.critical_enter_available_bytes > self.pressure.enter_available_bytes
            || self.pressure.critical_exit_commit_basis_points
                < self.pressure.exit_commit_basis_points
            || self.pressure.critical_exit_available_bytes > self.pressure.exit_available_bytes
        {
            return Err("critical pressure thresholds must be nested inside warning thresholds");
        }
        if self.pressure.enter_available_bytes > self.pressure.exit_available_bytes {
            return Err("pressure available-memory thresholds are reversed");
        }
        if self.pressure.critical_enter_available_bytes
            > self.pressure.critical_exit_available_bytes
        {
            return Err("critical available-memory thresholds are reversed");
        }
        if self.directive_ttl.is_zero() {
            return Err("directive TTL must be non-zero");
        }
        if self.unload_grace.is_zero() {
            return Err("unload grace must be non-zero");
        }
        Ok(())
    }
}

fn validate_pair(enter: u16, exit: u16, name: &'static str) -> Result<(), &'static str> {
    if enter > 10_000 || exit > 10_000 {
        return Err("threshold basis points exceed 100%");
    }
    if enter < exit {
        return Err("threshold enter value is below exit value");
    }
    let _ = name;
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DwellState {
    active: bool,
    since: Option<Duration>,
}

impl DwellState {
    pub const fn active(&self) -> bool {
        self.active
    }

    pub fn update(
        &mut self,
        enter_condition: bool,
        exit_condition: bool,
        threshold: DwellThreshold,
        now: Duration,
    ) -> bool {
        if self.active {
            if exit_condition {
                let since = *self.since.get_or_insert(now);
                if now.saturating_sub(since) >= threshold.exit_after {
                    self.active = false;
                    self.since = None;
                }
            } else {
                self.since = None;
            }
        } else if enter_condition {
            let since = *self.since.get_or_insert(now);
            if now.saturating_sub(since) >= threshold.enter_after {
                self.active = true;
                self.since = None;
            }
        } else {
            self.since = None;
        }
        self.active
    }
}
