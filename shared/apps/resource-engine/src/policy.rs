use std::error::Error;
use std::fmt::{Display, Formatter};
use std::time::Duration;

use crate::contract::{
    DirectiveV1, MessageHeader, OverrideV1, PolicyState, ResidencyAction, ResidencyTier,
};
use crate::sensor::{SensorError, SensorSource};
use crate::signal::{
    ratio_at_least, ratio_at_most, ForegroundSignal, PowerSignal, SignalSample, GIB, MIB,
};
use crate::threshold::{DwellState, DwellThreshold, Thresholds};

const ENGINE_SENDER_IDENTITY: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateBudget {
    pub private_commit_bytes: u64,
    pub total_gpu_bytes: u64,
    pub local_gpu_bytes: Option<u64>,
    pub non_local_gpu_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budgets {
    pub normal: StateBudget,
    pub gaming: StateBudget,
    pub pressure: StateBudget,
    pub standby: StateBudget,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            normal: StateBudget {
                private_commit_bytes: GIB,
                total_gpu_bytes: 6 * GIB,
                local_gpu_bytes: None,
                non_local_gpu_bytes: None,
            },
            gaming: StateBudget {
                private_commit_bytes: GIB,
                total_gpu_bytes: 2 * GIB,
                local_gpu_bytes: None,
                non_local_gpu_bytes: None,
            },
            pressure: StateBudget {
                private_commit_bytes: 100 * MIB,
                total_gpu_bytes: 0,
                local_gpu_bytes: None,
                non_local_gpu_bytes: None,
            },
            standby: StateBudget {
                private_commit_bytes: 100 * MIB,
                total_gpu_bytes: 0,
                local_gpu_bytes: None,
                non_local_gpu_bytes: None,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PolicyConfig {
    pub thresholds: Thresholds,
    pub budgets: Budgets,
}

impl PolicyConfig {
    fn validate(&self) -> Result<(), &'static str> {
        self.thresholds.validate()?;
        validate_budget(self.budgets.normal, "normal")?;
        validate_budget(self.budgets.gaming, "gaming")?;
        validate_budget(self.budgets.pressure, "pressure")?;
        validate_budget(self.budgets.standby, "standby")
    }
}

fn validate_budget(budget: StateBudget, name: &'static str) -> Result<(), &'static str> {
    if budget
        .local_gpu_bytes
        .is_some_and(|value| value > budget.total_gpu_bytes)
        || budget
            .non_local_gpu_bytes
            .is_some_and(|value| value > budget.total_gpu_bytes)
    {
        return Err(match name {
            "normal" => "normal GPU split exceeds total budget",
            "gaming" => "gaming GPU split exceeds total budget",
            "pressure" => "pressure GPU split exceeds total budget",
            "standby" => "standby GPU split exceeds total budget",
            _ => "GPU split exceeds total budget",
        });
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionReason {
    Initial,
    GamingEvidence,
    GamingCleared,
    Pressure,
    PressureCleared,
    Override,
    OverrideExpired,
    StandbyProfile,
    NormalFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateTransition {
    pub from: Option<PolicyState>,
    pub to: PolicyState,
    pub at: Duration,
    pub reason: TransitionReason,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadConditions {
    pub cpu_high: bool,
    pub gpu_high: bool,
    pub worker_gpu_warning: bool,
    pub worker_gpu_violation: bool,
    pub gpu_memory_unknown: bool,
    pub critical_pressure: bool,
    pub power_conservative: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyOutput {
    pub state: PolicyState,
    pub directive: DirectiveV1,
    pub transition: Option<StateTransition>,
    pub load: LoadConditions,
    pub applied_override_id: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyError {
    Sensor(SensorError),
    NonMonotonicTime {
        previous: Duration,
        received: Duration,
    },
    InvalidSample(&'static str),
    InvalidConfig(&'static str),
}

impl Display for PolicyError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sensor(error) => write!(formatter, "sensor error: {error}"),
            Self::NonMonotonicTime { previous, received } => write!(
                formatter,
                "sample time moved backwards from {previous:?} to {received:?}"
            ),
            Self::InvalidSample(message) => write!(formatter, "invalid sample: {message}"),
            Self::InvalidConfig(message) => write!(formatter, "invalid configuration: {message}"),
        }
    }
}

impl Error for PolicyError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Sensor(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SensorError> for PolicyError {
    fn from(error: SensorError) -> Self {
        Self::Sensor(error)
    }
}

pub struct PolicyEngine {
    config: PolicyConfig,
    last_sample_at: Option<Duration>,
    state: Option<PolicyState>,
    pressure_warning: DwellState,
    pressure_critical: DwellState,
    gaming: DwellState,
    cpu_high: DwellState,
    gpu_high: DwellState,
    worker_gpu: DwellState,
    power_conservative: DwellState,
    active_override: Option<OverrideV1>,
    last_directive_id: u64,
    reload_not_before: Option<Duration>,
    directed_tier: ResidencyTier,
    specialists_allowed: bool,
    last_residency_action: ResidencyAction,
}

impl PolicyEngine {
    pub fn new(config: PolicyConfig) -> Result<Self, PolicyError> {
        config.validate().map_err(PolicyError::InvalidConfig)?;
        Ok(Self {
            config,
            last_sample_at: None,
            state: None,
            pressure_warning: DwellState::default(),
            pressure_critical: DwellState::default(),
            gaming: DwellState::default(),
            cpu_high: DwellState::default(),
            gpu_high: DwellState::default(),
            worker_gpu: DwellState::default(),
            power_conservative: DwellState::default(),
            active_override: None,
            last_directive_id: 0,
            reload_not_before: None,
            directed_tier: ResidencyTier::CoreAndSpecialists,
            specialists_allowed: true,
            last_residency_action: ResidencyAction::Maintain,
        })
    }

    pub const fn state(&self) -> Option<PolicyState> {
        self.state
    }

    pub fn step<S: SensorSource>(
        &mut self,
        source: &mut S,
        override_request: Option<OverrideV1>,
    ) -> Result<Option<PolicyOutput>, PolicyError> {
        match source.next_sample()? {
            Some(sample) => self.update(sample, override_request).map(Some),
            None => Ok(None),
        }
    }

    pub fn update(
        &mut self,
        sample: SignalSample,
        override_request: Option<OverrideV1>,
    ) -> Result<PolicyOutput, PolicyError> {
        sample.validate().map_err(PolicyError::InvalidSample)?;
        if let Some(previous) = self.last_sample_at {
            if sample.at < previous {
                return Err(PolicyError::NonMonotonicTime {
                    previous,
                    received: sample.at,
                });
            }
        }
        self.last_sample_at = Some(sample.at);
        let now = sample.at;
        let config = self.config;

        let mut override_changed = false;
        let mut override_expired = false;
        if self
            .active_override
            .as_ref()
            .and_then(|request| request.expires_at)
            .is_some_and(|expires_at| now >= expires_at)
        {
            self.active_override = None;
            override_changed = true;
            override_expired = true;
        }
        if let Some(request) = override_request {
            override_changed = true;
            if request.requested_state.is_none() && !request.emergency_stop {
                self.active_override = None;
            } else {
                self.active_override = Some(request);
            }
        }

        let memory = sample.memory;
        let warning_enter = memory.low_memory_event
            || ratio_at_least(
                memory.commit_bytes,
                memory.commit_limit_bytes,
                config.thresholds.pressure.enter_commit_basis_points,
            )
            || memory.available_bytes <= config.thresholds.pressure.enter_available_bytes;
        let warning_exit = !memory.low_memory_event
            && ratio_at_most(
                memory.commit_bytes,
                memory.commit_limit_bytes,
                config.thresholds.pressure.exit_commit_basis_points,
            )
            && memory.available_bytes >= config.thresholds.pressure.exit_available_bytes;
        let warning_threshold = if memory.low_memory_event && !self.pressure_warning.active() {
            DwellThreshold {
                enter_after: Duration::ZERO,
                ..config.thresholds.pressure.warning
            }
        } else {
            config.thresholds.pressure.warning
        };
        self.pressure_warning
            .update(warning_enter, warning_exit, warning_threshold, now);

        let critical_enter = ratio_at_least(
            memory.commit_bytes,
            memory.commit_limit_bytes,
            config
                .thresholds
                .pressure
                .critical_enter_commit_basis_points,
        ) || memory.available_bytes
            <= config.thresholds.pressure.critical_enter_available_bytes;
        let critical_exit = !memory.low_memory_event
            && ratio_at_most(
                memory.commit_bytes,
                memory.commit_limit_bytes,
                config.thresholds.pressure.critical_exit_commit_basis_points,
            )
            && memory.available_bytes >= config.thresholds.pressure.critical_exit_available_bytes;
        self.pressure_critical.update(
            critical_enter,
            critical_exit,
            config.thresholds.pressure.critical,
            now,
        );
        let pressure_active = self.pressure_warning.active() || self.pressure_critical.active();

        let gaming_active = self.gaming.update(
            sample.foreground == ForegroundSignal::GameEvidence,
            sample.foreground != ForegroundSignal::GameEvidence,
            config.thresholds.gaming,
            now,
        );
        let cpu_high = self.cpu_high.update(
            sample.cpu_utilization.is_some_and(|value| {
                value.basis_points() >= config.thresholds.cpu_high.enter_basis_points
            }),
            sample.cpu_utilization.is_some_and(|value| {
                value.basis_points() <= config.thresholds.cpu_high.exit_basis_points
            }),
            config.thresholds.cpu_high.dwell,
            now,
        );
        let gpu_high = self.gpu_high.update(
            sample.gpu_utilization.is_some_and(|value| {
                value.basis_points() >= config.thresholds.gpu_high.enter_basis_points
            }),
            sample.gpu_utilization.is_some_and(|value| {
                value.basis_points() <= config.thresholds.gpu_high.exit_basis_points
            }),
            config.thresholds.gpu_high.dwell,
            now,
        );

        let gpu_memory = sample.gpu_memory;
        let worker_enter = match (gpu_memory.local_usage_bytes, gpu_memory.local_budget_bytes) {
            (Some(usage), Some(budget)) => ratio_at_least(
                usage,
                budget,
                config.thresholds.worker_gpu.enter_basis_points,
            ),
            _ => false,
        };
        let worker_exit = match (gpu_memory.local_usage_bytes, gpu_memory.local_budget_bytes) {
            (Some(usage), Some(budget)) => ratio_at_most(
                usage,
                budget,
                config.thresholds.worker_gpu.exit_basis_points,
            ),
            _ => false,
        };
        let worker_gpu_warning = self.worker_gpu.update(
            worker_enter,
            worker_exit,
            config.thresholds.worker_gpu.dwell,
            now,
        );
        let local_over_budget =
            is_over_budget(gpu_memory.local_usage_bytes, gpu_memory.local_budget_bytes);
        let non_local_over_budget = is_over_budget(
            gpu_memory.non_local_usage_bytes,
            gpu_memory.non_local_budget_bytes,
        );
        let budget_event_over_budget = gpu_memory.budget_changed
            && (is_at_or_over_budget(gpu_memory.local_usage_bytes, gpu_memory.local_budget_bytes)
                || is_at_or_over_budget(
                    gpu_memory.non_local_usage_bytes,
                    gpu_memory.non_local_budget_bytes,
                ));
        let worker_gpu_violation =
            local_over_budget || non_local_over_budget || budget_event_over_budget;
        let gpu_memory_unknown = gpu_memory.local_usage_bytes.is_none()
            || gpu_memory.local_budget_bytes.is_none()
            || gpu_memory.non_local_usage_bytes.is_none()
            || gpu_memory.non_local_budget_bytes.is_none();

        let power_conservative = self.power_conservative.update(
            sample.power != PowerSignal::Ac,
            sample.power == PowerSignal::Ac,
            DwellThreshold {
                enter_after: Duration::ZERO,
                exit_after: config.thresholds.power_restore_after,
            },
            now,
        );
        let load = LoadConditions {
            cpu_high,
            gpu_high,
            worker_gpu_warning,
            worker_gpu_violation,
            gpu_memory_unknown,
            critical_pressure: self.pressure_critical.active(),
            power_conservative,
        };

        let requested_state = self
            .active_override
            .as_ref()
            .and_then(|request| request.requested_state);
        let emergency_stop = self
            .active_override
            .as_ref()
            .is_some_and(|request| request.emergency_stop);
        let next_state = if emergency_stop {
            PolicyState::Standby
        } else if pressure_active {
            if requested_state == Some(PolicyState::Standby) {
                PolicyState::Standby
            } else {
                PolicyState::Pressure
            }
        } else if let Some(requested) = requested_state {
            requested
        } else if gaming_active {
            PolicyState::Gaming
        } else if sample.idle_profile {
            PolicyState::Standby
        } else {
            PolicyState::Normal
        };

        let previous_state = self.state;
        let state_changed = previous_state != Some(next_state);
        let reason = if previous_state.is_none() {
            TransitionReason::Initial
        } else if override_expired {
            TransitionReason::OverrideExpired
        } else if override_changed {
            TransitionReason::Override
        } else if pressure_active
            && next_state == PolicyState::Pressure
            && previous_state != Some(PolicyState::Pressure)
        {
            TransitionReason::Pressure
        } else if !pressure_active
            && previous_state == Some(PolicyState::Pressure)
            && next_state != PolicyState::Pressure
        {
            TransitionReason::PressureCleared
        } else if next_state == PolicyState::Gaming && previous_state != Some(PolicyState::Gaming) {
            TransitionReason::GamingEvidence
        } else if previous_state == Some(PolicyState::Gaming) && next_state != PolicyState::Gaming {
            TransitionReason::GamingCleared
        } else if next_state == PolicyState::Standby && sample.idle_profile {
            TransitionReason::StandbyProfile
        } else {
            TransitionReason::NormalFallback
        };
        let transition = state_changed.then_some(StateTransition {
            from: previous_state,
            to: next_state,
            at: now,
            reason,
        });

        if state_changed
            && is_gaming_or_pressure(previous_state)
            && !is_gaming_or_pressure(Some(next_state))
        {
            self.defer_reload(now, config.thresholds.cooldowns.after_gaming_or_pressure);
        }

        let cooldown_elapsed = self
            .reload_not_before
            .is_none_or(|not_before| now >= not_before);
        let normal_reload = next_state == PolicyState::Normal
            && !pressure_active
            && !gaming_active
            && !load.cpu_high
            && !load.gpu_high
            && !load.worker_gpu_warning
            && !load.worker_gpu_violation
            && !load.gpu_memory_unknown
            && !load.power_conservative
            && cooldown_elapsed;
        let core_reload = cooldown_elapsed
            && !load.worker_gpu_warning
            && !load.worker_gpu_violation
            && !load.gpu_memory_unknown
            && !load.power_conservative;

        let mut target_tier;
        let mut action = ResidencyAction::Maintain;
        match next_state {
            PolicyState::Normal => {
                if load.worker_gpu_violation {
                    if self.specialists_allowed {
                        action = ResidencyAction::UnloadSpecialists;
                        target_tier = ResidencyTier::CoreOnly;
                    } else if self.directed_tier == ResidencyTier::CoreOnly {
                        action = ResidencyAction::UnloadAll;
                        target_tier = ResidencyTier::Deterministic;
                    } else {
                        target_tier = self.directed_tier;
                    }
                } else if normal_reload {
                    if !self.specialists_allowed
                        || self.directed_tier != ResidencyTier::CoreAndSpecialists
                    {
                        action = ResidencyAction::ReloadPermitted;
                    }
                    target_tier = ResidencyTier::CoreAndSpecialists;
                } else {
                    target_tier = self.directed_tier;
                }
            }
            PolicyState::Gaming => {
                if load.worker_gpu_violation {
                    if matches!(
                        self.directed_tier,
                        ResidencyTier::CoreAndSpecialists | ResidencyTier::CoreOnly
                    ) {
                        action = ResidencyAction::UnloadAll;
                        target_tier = ResidencyTier::Deterministic;
                    } else {
                        target_tier = self.directed_tier;
                    }
                } else if self.directed_tier == ResidencyTier::CoreAndSpecialists {
                    action = ResidencyAction::UnloadSpecialists;
                    target_tier = ResidencyTier::CoreOnly;
                } else if matches!(
                    self.directed_tier,
                    ResidencyTier::Deterministic | ResidencyTier::Unloaded
                ) && core_reload
                {
                    action = ResidencyAction::ReloadPermitted;
                    target_tier = ResidencyTier::CoreOnly;
                } else {
                    target_tier = self.directed_tier;
                }
            }
            PolicyState::Pressure => {
                target_tier = ResidencyTier::Deterministic;
                if load.critical_pressure {
                    if self.last_residency_action != ResidencyAction::CancelAndUnloadAll {
                        action = ResidencyAction::CancelAndUnloadAll;
                    }
                } else if matches!(
                    self.directed_tier,
                    ResidencyTier::CoreAndSpecialists | ResidencyTier::CoreOnly
                ) {
                    action = ResidencyAction::UnloadAll;
                } else if self.directed_tier == ResidencyTier::Unloaded {
                    target_tier = ResidencyTier::Unloaded;
                }
            }
            PolicyState::Standby => {
                target_tier = ResidencyTier::Unloaded;
                if emergency_stop {
                    if self.last_residency_action != ResidencyAction::CancelAndUnloadAll {
                        action = ResidencyAction::CancelAndUnloadAll;
                    }
                } else if self.directed_tier != ResidencyTier::Unloaded {
                    action = ResidencyAction::UnloadAll;
                }
            }
        }

        let allow_specialist_load = next_state == PolicyState::Normal
            && normal_reload
            && target_tier == ResidencyTier::CoreAndSpecialists;
        let cancel_in_flight = action == ResidencyAction::CancelAndUnloadAll;
        let grace_deadline_at =
            is_unload(action).then_some(now.saturating_add(config.thresholds.unload_grace));

        if is_unload(action) {
            let cooldown = if is_gaming_or_pressure(Some(next_state))
                || is_gaming_or_pressure(previous_state)
            {
                config.thresholds.cooldowns.after_gaming_or_pressure
            } else {
                config.thresholds.cooldowns.after_normal_unload
            };
            self.defer_reload(now, cooldown);
        }
        match action {
            ResidencyAction::Maintain => {}
            ResidencyAction::ReloadPermitted => {
                self.directed_tier = target_tier;
                self.specialists_allowed = target_tier == ResidencyTier::CoreAndSpecialists;
            }
            ResidencyAction::UnloadSpecialists => {
                self.directed_tier = ResidencyTier::CoreOnly;
                self.specialists_allowed = false;
            }
            ResidencyAction::UnloadAll | ResidencyAction::CancelAndUnloadAll => {
                self.directed_tier = if next_state == PolicyState::Standby {
                    ResidencyTier::Unloaded
                } else {
                    ResidencyTier::Deterministic
                };
                self.specialists_allowed = false;
            }
        }
        self.last_residency_action = action;
        self.state = Some(next_state);

        self.last_directive_id += 1;
        let directive_id = self.last_directive_id;
        let budget = match next_state {
            PolicyState::Normal => config.budgets.normal,
            PolicyState::Gaming => config.budgets.gaming,
            PolicyState::Pressure => config.budgets.pressure,
            PolicyState::Standby => config.budgets.standby,
        };
        let scan_percent = if load.power_conservative
            || matches!(
                next_state,
                PolicyState::Gaming | PolicyState::Pressure | PolicyState::Standby
            ) {
            0
        } else if load.cpu_high || load.gpu_high {
            25
        } else {
            100
        };
        let directive = DirectiveV1 {
            header: MessageHeader::new(directive_id, ENGINE_SENDER_IDENTITY, now),
            directive_id,
            state: next_state,
            issued_at: now,
            expires_at: now.saturating_add(config.thresholds.directive_ttl),
            max_background_scan_percent: scan_percent,
            max_private_commit_bytes: budget.private_commit_bytes,
            max_total_gpu_bytes: budget.total_gpu_bytes,
            max_local_gpu_bytes: budget.local_gpu_bytes,
            max_non_local_gpu_bytes: budget.non_local_gpu_bytes,
            residency_tier: target_tier,
            residency_action: action,
            allow_specialist_load,
            cancel_in_flight,
            grace_deadline_at,
        };
        let applied_override_id = self
            .active_override
            .as_ref()
            .map(|request| request.header.message_id);
        Ok(PolicyOutput {
            state: next_state,
            directive,
            transition,
            load,
            applied_override_id,
        })
    }

    fn defer_reload(&mut self, now: Duration, cooldown: Duration) {
        let not_before = now.saturating_add(cooldown);
        self.reload_not_before = Some(
            self.reload_not_before
                .map_or(not_before, |current| current.max(not_before)),
        );
    }
}

fn is_gaming_or_pressure(state: Option<PolicyState>) -> bool {
    matches!(state, Some(PolicyState::Gaming | PolicyState::Pressure))
}

fn is_unload(action: ResidencyAction) -> bool {
    matches!(
        action,
        ResidencyAction::UnloadSpecialists
            | ResidencyAction::UnloadAll
            | ResidencyAction::CancelAndUnloadAll
    )
}

fn is_over_budget(usage: Option<u64>, budget: Option<u64>) -> bool {
    matches!((usage, budget), (Some(usage), Some(budget)) if usage > budget)
}

fn is_at_or_over_budget(usage: Option<u64>, budget: Option<u64>) -> bool {
    matches!((usage, budget), (Some(usage), Some(budget)) if usage >= budget)
}
