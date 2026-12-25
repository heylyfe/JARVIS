use std::{
    error::Error,
    fmt::{Display, Formatter},
    time::{Duration, Instant},
};

use jarvis_core::{
    CancelToken, CoreError, ModelManager, ModelProvider, ModelRequest, ModelRole, ModelSpec,
    ResourceBudget, ResourcePolicy, ResourceState,
};
use resource_engine::{
    AckStatus, DirectiveV1, PolicyState, ResidencyAction, ResidencyTier, CONTRACT_VERSION,
};

pub struct JarvisResourceAdapter {
    manager: ModelManager,
    policy: ResourcePolicy,
    clock_origin: Instant,
    state: ResourceState,
    budget: ResourceBudget,
    tier: ResidencyTier,
    specialist_load_allowed: bool,
    directive: Option<DirectiveV1>,
    last_directive_id: u64,
    loads_paused: bool,
}

#[derive(Clone, Debug)]
pub struct ApplyReport {
    pub status: AckStatus,
    pub directive_id: u64,
    pub state: ResourceState,
    pub budget: ResourceBudget,
    pub residency_tier: ResidencyTier,
    pub unloaded_models: Vec<String>,
    pub loads_paused: bool,
    pub cancellation_requested: bool,
}

#[derive(Debug)]
pub enum AdapterError {
    InvalidDirective(&'static str),
    StaleDirective {
        last: u64,
        received: u64,
    },
    InvalidTime,
    LoadRefused {
        model_id: String,
        reason: &'static str,
    },
    Core(CoreError),
}

impl Display for AdapterError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidDirective(message) => write!(formatter, "invalid directive: {message}"),
            Self::StaleDirective { last, received } => write!(
                formatter,
                "stale directive {received}; last accepted directive was {last}"
            ),
            Self::InvalidTime => {
                write!(formatter, "directive timestamp is outside the clock range")
            }
            Self::LoadRefused { model_id, reason } => {
                write!(formatter, "model '{model_id}' load refused: {reason}")
            }
            Self::Core(error) => Display::fmt(error, formatter),
        }
    }
}

impl Error for AdapterError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Core(error) => Some(error),
            _ => None,
        }
    }
}

impl From<CoreError> for AdapterError {
    fn from(error: CoreError) -> Self {
        Self::Core(error)
    }
}

impl JarvisResourceAdapter {
    pub fn new(manager: ModelManager, policy: ResourcePolicy) -> Self {
        Self::with_clock_origin(manager, policy, Instant::now())
    }

    pub fn with_clock_origin(
        manager: ModelManager,
        policy: ResourcePolicy,
        clock_origin: Instant,
    ) -> Self {
        let budget = policy.budget(ResourceState::Normal);
        Self {
            manager,
            policy,
            clock_origin,
            state: ResourceState::Normal,
            budget,
            tier: ResidencyTier::Deterministic,
            specialist_load_allowed: false,
            directive: None,
            last_directive_id: 0,
            loads_paused: true,
        }
    }

    pub fn register_model(
        &mut self,
        spec: ModelSpec,
        provider: Box<dyn ModelProvider>,
    ) -> jarvis_core::Result<()> {
        self.manager.register(spec, provider)
    }

    pub fn apply(
        &mut self,
        directive: &DirectiveV1,
        now: Duration,
        cancel: &CancelToken,
    ) -> Result<ApplyReport, AdapterError> {
        validate_directive(directive, now)?;
        if directive.directive_id <= self.last_directive_id {
            return Err(AdapterError::StaleDirective {
                last: self.last_directive_id,
                received: directive.directive_id,
            });
        }
        if directive.is_expired(now) {
            self.last_directive_id = directive.directive_id;
            self.loads_paused = true;
            return Ok(self.report(
                AckStatus::Expired,
                directive.directive_id,
                Vec::new(),
                false,
            ));
        }

        let state = resource_state(directive.state);
        let budget = resource_budget(&self.policy, directive);
        let tier = directive.residency_tier;
        let specialist_load_allowed = directive.allow_specialist_load
            && tier == ResidencyTier::CoreAndSpecialists
            && state == ResourceState::Normal;
        let synchronization_state = synchronization_state(state, tier, directive.residency_action);
        let cancellation_requested = directive.cancel_in_flight;

        self.last_directive_id = directive.directive_id;
        self.directive = Some(directive.clone());
        self.state = state;
        self.budget = budget;
        self.tier = tier;
        self.specialist_load_allowed = specialist_load_allowed;
        self.loads_paused = true;

        if cancellation_requested {
            cancel.cancel();
        }
        let residency_cancel = if cancel.is_cancelled() {
            CancelToken::new()
        } else {
            cancel.clone()
        };
        let unloaded_models =
            self.manager
                .synchronize(synchronization_state, budget, &residency_cancel)?;
        self.loads_paused = false;
        Ok(self.report(
            AckStatus::Applied,
            directive.directive_id,
            unloaded_models,
            cancellation_requested,
        ))
    }

    pub fn complete(
        &mut self,
        model_id: &str,
        request: &ModelRequest,
        now: Duration,
        cancel: &CancelToken,
    ) -> Result<String, AdapterError> {
        if self
            .directive
            .as_ref()
            .is_some_and(|directive| directive.is_expired(now))
        {
            self.loads_paused = true;
        }
        if self.loads_paused {
            return Err(self.refusal(model_id, "no fresh applicable resource-engine directive"));
        }
        if matches!(self.state, ResourceState::Pressure | ResourceState::Standby) {
            return Err(self.refusal(model_id, "model inference is disabled in this state"));
        }
        let role = self.manager.role(model_id).ok_or_else(|| {
            AdapterError::Core(CoreError::ModelUnavailable(format!(
                "Unknown model '{model_id}'"
            )))
        })?;
        let allowed = match role {
            ModelRole::Core => matches!(
                self.tier,
                ResidencyTier::CoreAndSpecialists | ResidencyTier::CoreOnly
            ),
            ModelRole::Specialist => {
                self.specialist_load_allowed && self.tier == ResidencyTier::CoreAndSpecialists
            }
        };
        if !allowed {
            return Err(self.refusal(model_id, "the active residency tier forbids this load"));
        }
        let instant = self
            .clock_origin
            .checked_add(now)
            .ok_or(AdapterError::InvalidTime)?;
        self.manager
            .complete(model_id, request, self.state, self.budget, instant, cancel)
            .map_err(AdapterError::Core)
    }

    pub fn pause_loads(&mut self) {
        self.loads_paused = true;
        self.specialist_load_allowed = false;
    }

    pub fn manager(&self) -> &ModelManager {
        &self.manager
    }

    pub fn state(&self) -> ResourceState {
        self.state
    }

    pub fn budget(&self) -> ResourceBudget {
        self.budget
    }

    pub fn residency_tier(&self) -> ResidencyTier {
        self.tier
    }

    pub fn loads_paused(&self) -> bool {
        self.loads_paused
    }

    pub fn directive(&self) -> Option<&DirectiveV1> {
        self.directive.as_ref()
    }

    fn refusal(&self, model_id: &str, reason: &'static str) -> AdapterError {
        AdapterError::LoadRefused {
            model_id: model_id.to_string(),
            reason,
        }
    }

    fn report(
        &self,
        status: AckStatus,
        directive_id: u64,
        unloaded_models: Vec<String>,
        cancellation_requested: bool,
    ) -> ApplyReport {
        ApplyReport {
            status,
            directive_id,
            state: self.state,
            budget: self.budget,
            residency_tier: self.tier,
            unloaded_models,
            loads_paused: self.loads_paused,
            cancellation_requested,
        }
    }
}

pub fn resource_state(state: PolicyState) -> ResourceState {
    match state {
        PolicyState::Normal => ResourceState::Normal,
        PolicyState::Gaming => ResourceState::Gaming,
        PolicyState::Pressure => ResourceState::Pressure,
        PolicyState::Standby => ResourceState::Standby,
    }
}

pub fn resource_budget(policy: &ResourcePolicy, directive: &DirectiveV1) -> ResourceBudget {
    let core = policy.budget(resource_state(directive.state));
    ResourceBudget {
        private_commit_bytes: core
            .private_commit_bytes
            .min(directive.max_private_commit_bytes),
        dedicated_vram_bytes: minimum_cap(core.dedicated_vram_bytes, directive.max_local_gpu_bytes),
        shared_vram_bytes: minimum_cap(core.shared_vram_bytes, directive.max_non_local_gpu_bytes),
        total_vram_bytes: core.total_vram_bytes.min(directive.max_total_gpu_bytes),
        ..core
    }
}

fn minimum_cap(core_cap: u64, directive_cap: Option<u64>) -> u64 {
    directive_cap.map_or(core_cap, |cap| core_cap.min(cap))
}

fn synchronization_state(
    state: ResourceState,
    tier: ResidencyTier,
    action: ResidencyAction,
) -> ResourceState {
    if matches!(state, ResourceState::Pressure | ResourceState::Standby) {
        return state;
    }
    match action {
        ResidencyAction::UnloadAll | ResidencyAction::CancelAndUnloadAll => ResourceState::Pressure,
        ResidencyAction::UnloadSpecialists => ResourceState::Gaming,
        ResidencyAction::Maintain | ResidencyAction::ReloadPermitted => match tier {
            ResidencyTier::CoreAndSpecialists => state,
            ResidencyTier::CoreOnly => ResourceState::Gaming,
            ResidencyTier::Deterministic | ResidencyTier::Unloaded => ResourceState::Pressure,
        },
    }
}

fn validate_directive(directive: &DirectiveV1, now: Duration) -> Result<(), AdapterError> {
    if directive.header.contract_version != CONTRACT_VERSION {
        return Err(AdapterError::InvalidDirective(
            "unsupported app/JARVIS contract version",
        ));
    }
    if directive.directive_id == 0 {
        return Err(AdapterError::InvalidDirective(
            "directive ID must be non-zero",
        ));
    }
    if now < directive.issued_at {
        return Err(AdapterError::InvalidDirective(
            "directive was issued in the future",
        ));
    }
    if directive.expires_at <= directive.issued_at {
        return Err(AdapterError::InvalidDirective(
            "directive expiry must follow its issue time",
        ));
    }
    Ok(())
}
