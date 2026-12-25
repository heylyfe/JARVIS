use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use serde_json::{Map, Value};

use crate::{
    cancellation::CancelToken,
    context::ContextMessage,
    error::{CoreError, Result},
    input::Language,
    resource::{ResourceBudget, ResourceState},
    tool::{ToolCall, ToolDefinition},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelRole {
    Core,
    Specialist,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscalationReason {
    ComplexReasoning,
    InsufficientContext,
    LowConfidence,
    RepeatedFailure,
}

impl EscalationReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ComplexReasoning => "complex_reasoning",
            Self::InsufficientContext => "insufficient_context",
            Self::LowConfidence => "low_confidence",
            Self::RepeatedFailure => "repeated_failure",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "complex_reasoning" => Some(Self::ComplexReasoning),
            "insufficient_context" => Some(Self::InsufficientContext),
            "low_confidence" => Some(Self::LowConfidence),
            "repeated_failure" => Some(Self::RepeatedFailure),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EscalationRequest {
    pub task: String,
    pub reason: EscalationReason,
}

#[derive(Clone, Debug)]
pub struct ModelSpec {
    pub id: String,
    pub role: ModelRole,
    pub estimated_resident_bytes: u64,
    pub estimated_dedicated_vram_bytes: u64,
    pub estimated_shared_vram_bytes: u64,
    pub context_tokens: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceUsage {
    pub private_resident_bytes: Option<u64>,
    pub shared_resident_bytes: Option<u64>,
    pub resident_bytes: Option<u64>,
    pub private_commit_bytes: Option<u64>,
    pub virtual_bytes: Option<u64>,
    pub dedicated_vram_bytes: Option<u64>,
    pub shared_vram_bytes: Option<u64>,
}

impl Default for ResourceUsage {
    fn default() -> Self {
        Self {
            private_resident_bytes: Some(0),
            shared_resident_bytes: Some(0),
            resident_bytes: Some(0),
            private_commit_bytes: Some(0),
            virtual_bytes: Some(0),
            dedicated_vram_bytes: Some(0),
            shared_vram_bytes: Some(0),
        }
    }
}

impl ResourceUsage {
    pub fn unavailable() -> Self {
        Self {
            private_resident_bytes: None,
            shared_resident_bytes: None,
            resident_bytes: None,
            private_commit_bytes: None,
            virtual_bytes: None,
            dedicated_vram_bytes: None,
            shared_vram_bytes: None,
        }
    }

    fn add_assign(&mut self, other: Self) {
        add_measurement(
            &mut self.private_resident_bytes,
            other.private_resident_bytes,
        );
        add_measurement(
            &mut self.shared_resident_bytes,
            other.shared_resident_bytes,
        );
        add_measurement(&mut self.resident_bytes, other.resident_bytes);
        add_measurement(&mut self.private_commit_bytes, other.private_commit_bytes);
        add_measurement(&mut self.virtual_bytes, other.virtual_bytes);
        add_measurement(&mut self.dedicated_vram_bytes, other.dedicated_vram_bytes);
        add_measurement(&mut self.shared_vram_bytes, other.shared_vram_bytes);
    }

    fn total_vram_bytes(self) -> Option<u64> {
        match (self.dedicated_vram_bytes, self.shared_vram_bytes) {
            (Some(dedicated), Some(shared)) => Some(dedicated.saturating_add(shared)),
            _ => None,
        }
    }

    pub fn reporting_complete(&self, budget: ResourceBudget) -> bool {
        self.missing_for(budget).is_none()
    }

    pub fn missing_for(self, budget: ResourceBudget) -> Option<&'static str> {
        if self.resident_bytes.is_none() {
            return Some("total resident memory");
        }
        if self.dedicated_vram_bytes.is_none() {
            return Some("dedicated VRAM");
        }
        if self.shared_vram_bytes.is_none() {
            return Some("shared VRAM");
        }
        missing_measurement(self.private_resident_bytes, budget.private_resident_bytes)
            .then_some("private resident memory")
            .or_else(|| {
                missing_measurement(self.shared_resident_bytes, budget.shared_resident_bytes)
                    .then_some("shared resident memory")
            })
            .or_else(|| {
                missing_measurement(self.private_commit_bytes, budget.private_commit_bytes)
                    .then_some("private commit memory")
            })
            .or_else(|| {
                missing_measurement(self.virtual_bytes, budget.virtual_bytes)
                    .then_some("virtual memory")
            })
            .or_else(|| {
                missing_measurement(self.total_vram_bytes(), budget.total_vram_bytes)
                    .then_some("total VRAM")
            })
    }

    pub fn exceeds(self, budget: ResourceBudget) -> bool {
        self.missing_for(budget).is_some()
            || measurement_exceeds(self.private_resident_bytes, budget.private_resident_bytes)
            || measurement_exceeds(self.shared_resident_bytes, budget.shared_resident_bytes)
            || measurement_exceeds(self.resident_bytes, budget.resident_bytes)
            || measurement_exceeds(self.private_commit_bytes, budget.private_commit_bytes)
            || measurement_exceeds(self.virtual_bytes, budget.virtual_bytes)
            || measurement_exceeds(self.dedicated_vram_bytes, budget.dedicated_vram_bytes)
            || measurement_exceeds(self.shared_vram_bytes, budget.shared_vram_bytes)
            || measurement_exceeds(self.total_vram_bytes(), budget.total_vram_bytes)
    }
}

fn add_measurement(target: &mut Option<u64>, other: Option<u64>) {
    *target = match (*target, other) {
        (Some(current), Some(other)) => Some(current.saturating_add(other)),
        _ => None,
    };
}

fn missing_measurement(value: Option<u64>, budget: u64) -> bool {
    budget != u64::MAX && value.is_none()
}

fn measurement_exceeds(value: Option<u64>, budget: u64) -> bool {
    budget != u64::MAX && value.is_none_or(|value| value > budget)
}

fn projected_exceeds(
    current: ResourceUsage,
    spec: &ModelSpec,
    budget: ResourceBudget,
) -> bool {
    if current.exceeds(budget) {
        return true;
    }
    let (Some(resident), Some(dedicated), Some(shared)) = (
        current.resident_bytes,
        current.dedicated_vram_bytes,
        current.shared_vram_bytes,
    ) else {
        return true;
    };
    resident.saturating_add(spec.estimated_resident_bytes) > budget.resident_bytes
        || dedicated.saturating_add(spec.estimated_dedicated_vram_bytes)
            > budget.dedicated_vram_bytes
        || shared.saturating_add(spec.estimated_shared_vram_bytes) > budget.shared_vram_bytes
        || dedicated
            .saturating_add(spec.estimated_dedicated_vram_bytes)
            .saturating_add(shared)
            .saturating_add(spec.estimated_shared_vram_bytes)
            > budget.total_vram_bytes
}

#[derive(Clone, Debug)]
pub struct ModelRequest {
    pub system_prompt: String,
    pub input: String,
    pub language: Language,
    pub context: Vec<ContextMessage>,
    pub tools: Vec<ToolDefinition>,
    pub max_output_bytes: usize,
    pub allow_escalation: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ModelTurnMetrics {
    pub last_turn_duration: Duration,
    pub last_time_to_first_token: Option<Duration>,
    pub last_prompt_duration: Option<Duration>,
    pub last_predicted_duration: Option<Duration>,
    pub last_predicted_tokens_per_second: Option<f64>,
    pub total_loads: u64,
    pub total_requests: u64,
    pub total_repairs: u64,
    pub total_prompt_tokens: u64,
    pub total_cached_prompt_tokens: u64,
    pub total_predicted_tokens: u64,
}

pub trait ModelProvider: Send {
    fn load(&mut self, spec: &ModelSpec, cancel: &CancelToken) -> Result<()>;
    fn unload(&mut self, cancel: &CancelToken) -> Result<()>;
    fn complete(&mut self, request: &ModelRequest, cancel: &CancelToken) -> Result<String>;

    /// Like `complete`, and gives the words of a reply as they are written.
    fn complete_streaming(
        &mut self,
        request: &ModelRequest,
        cancel: &CancelToken,
        _on_words: &mut dyn FnMut(&str),
    ) -> Result<String> {
        self.complete(request, cancel)
    }

    fn usage(&self) -> ResourceUsage;
    fn is_loaded(&self) -> bool;

    fn needs_cleanup(&self) -> bool {
        false
    }

    fn turn_metrics(&self) -> Option<ModelTurnMetrics> {
        None
    }
}

/// A model outside Core that the person asked for by name. It only talks: Core
/// gives it no tools and treats what it writes as words, never as an action.
pub trait Guest: Send + Sync {
    fn answer(
        &self,
        said: &str,
        language: Language,
        history: &[ContextMessage],
        cancel: &CancelToken,
        on_words: &mut dyn FnMut(&str),
    ) -> Result<String>;
}

pub struct ModelManager {
    providers: HashMap<String, Box<dyn ModelProvider>>,
    specs: HashMap<String, ModelSpec>,
    loaded: HashSet<String>,
    last_load: HashMap<String, Instant>,
    load_counts: HashMap<String, u64>,
    load_durations: HashMap<String, Duration>,
    reload_cooldown: Duration,
}

impl Default for ModelManager {
    fn default() -> Self {
        Self {
            providers: HashMap::new(),
            specs: HashMap::new(),
            loaded: HashSet::new(),
            last_load: HashMap::new(),
            load_counts: HashMap::new(),
            load_durations: HashMap::new(),
            reload_cooldown: Duration::from_secs(30),
        }
    }
}

impl ModelManager {
    pub fn with_reload_cooldown(mut self, cooldown: Duration) -> Self {
        self.reload_cooldown = cooldown;
        self
    }

    pub fn register(&mut self, spec: ModelSpec, provider: Box<dyn ModelProvider>) -> Result<()> {
        if spec.id.is_empty() || spec.context_tokens == 0 {
            return Err(CoreError::InvalidInput(
                "Model IDs must be non-empty and context tokens must be positive".to_string(),
            ));
        }
        if self.providers.contains_key(&spec.id) {
            return Err(CoreError::InvalidInput(format!(
                "Model '{}' is already registered",
                spec.id
            )));
        }
        if provider.is_loaded() || provider.needs_cleanup() {
            return Err(CoreError::InvalidInput(format!(
                "Model '{}' must be registered before it is loaded",
                spec.id
            )));
        }
        self.providers.insert(spec.id.clone(), provider);
        self.specs.insert(spec.id.clone(), spec);
        Ok(())
    }

    pub fn contains(&self, id: &str) -> bool {
        self.providers.contains_key(id)
    }

    pub fn role(&self, id: &str) -> Option<ModelRole> {
        self.specs.get(id).map(|spec| spec.role)
    }

    pub fn cleanup_pending_models(&self) -> Vec<String> {
        let mut pending = self
            .loaded
            .iter()
            .filter(|id| {
                self.providers.get(*id).is_some_and(|provider| {
                    !provider.is_loaded() && provider.needs_cleanup()
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        pending.sort();
        pending
    }

    pub fn loaded_models(&self) -> Vec<String> {
        let mut loaded = self
            .loaded
            .iter()
            .filter(|id| {
                self.providers
                    .get(*id)
                    .is_some_and(|provider| provider.is_loaded())
            })
            .cloned()
            .collect::<Vec<_>>();
        loaded.sort();
        loaded
    }

    pub fn turn_metrics(&self, model_id: &str) -> Option<ModelTurnMetrics> {
        self.providers.get(model_id)?.turn_metrics()
    }

    pub fn load_count(&self, model_id: &str) -> u64 {
        self.load_counts.get(model_id).copied().unwrap_or(0)
    }

    pub fn load_duration(&self, model_id: &str) -> Option<Duration> {
        self.load_durations.get(model_id).copied()
    }

    pub fn usage(&self) -> ResourceUsage {
        let mut total = ResourceUsage::default();
        for id in &self.loaded {
            if let Some(provider) = self.providers.get(id).filter(|provider| {
                provider.is_loaded() || provider.needs_cleanup()
            }) {
                total.add_assign(provider.usage());
            }
        }
        total
    }

    pub fn complete(
        &mut self,
        model_id: &str,
        request: &ModelRequest,
        state: ResourceState,
        budget: ResourceBudget,
        now: Instant,
        cancel: &CancelToken,
    ) -> Result<String> {
        self.complete_streaming(model_id, request, state, budget, now, cancel, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn complete_streaming(
        &mut self,
        model_id: &str,
        request: &ModelRequest,
        state: ResourceState,
        budget: ResourceBudget,
        now: Instant,
        cancel: &CancelToken,
        on_words: Option<&mut dyn FnMut(&str)>,
    ) -> Result<String> {
        self.ensure_loaded(model_id, state, budget, now, cancel)?;
        cancel.check()?;
        let provider = self
            .providers
            .get_mut(model_id)
            .ok_or_else(|| CoreError::ModelUnavailable(format!("Unknown model '{model_id}'")))?;
        let result = match on_words {
            Some(on_words) => provider.complete_streaming(request, cancel, on_words),
            None => provider.complete(request, cancel),
        };
        if self.providers.get(model_id).is_some_and(|provider| {
            !provider.is_loaded() && !provider.needs_cleanup()
        }) {
            self.loaded.remove(model_id);
        }
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                let usage = self.usage();
                if usage.exceeds(budget) {
                    return match self.synchronize(state, budget, cancel) {
                        Ok(_) => Err(error),
                        Err(eviction) => Err(CoreError::Internal(format!(
                            "Model failed: {error}; resource eviction also failed: {eviction}"
                        ))),
                    };
                }
                return Err(error);
            }
        };
        cancel.check()?;
        if response.len() > request.max_output_bytes {
            return Err(CoreError::InvalidModelOutput(format!(
                "Model output exceeds the {} byte limit",
                request.max_output_bytes
            )));
        }
        let usage = self.usage();
        if let Some(missing) = usage.missing_for(budget) {
            self.synchronize(state, budget, cancel)?;
            return Err(CoreError::ResourceExceeded(format!(
                "Model resource telemetry is missing {missing}; unknown usage cannot be treated as zero"
            )));
        }
        if usage.exceeds(budget) {
            self.synchronize(state, budget, cancel)?;
            return Err(CoreError::ResourceExceeded(
                "Model resource usage exceeded the active budget after inference; policy eviction ran".to_string(),
            ));
        }
        Ok(response)
    }

    fn ensure_loaded(
        &mut self,
        model_id: &str,
        state: ResourceState,
        budget: ResourceBudget,
        now: Instant,
        cancel: &CancelToken,
    ) -> Result<()> {
        cancel.check()?;
        if matches!(state, ResourceState::Pressure | ResourceState::Standby) {
            return Err(CoreError::ModelUnavailable(format!(
                "Model inference is disabled in {} state",
                state.as_str()
            )));
        }
        if self.role(model_id) == Some(ModelRole::Specialist)
            && matches!(state, ResourceState::Gaming | ResourceState::HeavyApp)
        {
            self.synchronize(state, budget, cancel)?;
            return Err(CoreError::ModelUnavailable(format!(
                "Specialist inference is disabled in {} state",
                state.as_str()
            )));
        }
        if self.loaded.contains(model_id)
            && self
                .providers
                .get(model_id)
                .is_some_and(|provider| provider.is_loaded())
        {
            let usage = self.usage();
            if let Some(missing) = usage.missing_for(budget) {
                self.synchronize(state, budget, cancel)?;
                return Err(CoreError::ResourceExceeded(format!(
                    "Model '{model_id}' is missing {missing}; policy eviction ran"
                )));
            }
            if usage.exceeds(budget) {
                self.synchronize(state, budget, cancel)?;
                return Err(CoreError::ResourceExceeded(format!(
                    "Model '{}' exceeds the active resource budget; policy eviction ran",
                    model_id
                )));
            }
            return Ok(());
        }
        if self
            .providers
            .get(model_id)
            .is_some_and(|provider| provider.needs_cleanup())
        {
            self.unload(model_id, cancel)?;
        }
        self.loaded.remove(model_id);
        let spec = self
            .specs
            .get(model_id)
            .cloned()
            .ok_or_else(|| CoreError::ModelUnavailable(format!("Unknown model '{model_id}'")))?;
        let current = self.usage();
        if projected_exceeds(current, &spec, budget) {
            return Err(CoreError::ResourceExceeded(format!(
                "Loading model '{}' would exceed the {} resource budget",
                model_id,
                state.as_str()
            )));
        }
        if self.last_load.get(model_id).is_some_and(|last| {
            now.saturating_duration_since(*last) < self.reload_cooldown
        }) {
            return Err(CoreError::ModelUnavailable(format!(
                "Model '{}' is inside its reload cooldown",
                model_id
            )));
        }
        let load_started = Instant::now();
        let load_result = self
            .providers
            .get_mut(model_id)
            .ok_or_else(|| CoreError::ModelUnavailable(format!("Unknown model '{model_id}'")))?
            .load(&spec, cancel);
        if load_result.is_ok() {
            *self.load_counts.entry(model_id.to_string()).or_insert(0) += 1;
            self.load_durations
                .insert(model_id.to_string(), load_started.elapsed());
        }
        self.last_load.insert(model_id.to_string(), now);
        let needs_tracking = self.providers.get(model_id).is_some_and(|provider| {
            provider.is_loaded() || provider.needs_cleanup()
        });
        if needs_tracking {
            self.loaded.insert(model_id.to_string());
        }
        if let Err(error) = load_result {
            if needs_tracking && self.usage().exceeds(budget) {
                return match self.synchronize(state, budget, cancel) {
                    Ok(_) => Err(error),
                    Err(eviction) => Err(CoreError::Internal(format!(
                        "Model load failed: {error}; cleanup or resource eviction also failed: {eviction}"
                    ))),
                };
            }
            return Err(error);
        }
        self.loaded.insert(model_id.to_string());
        let usage = self.usage();
        if let Some(missing) = usage.missing_for(budget) {
            let eviction = self.synchronize(state, budget, cancel);
            return match eviction {
                Ok(_) => Err(CoreError::ResourceExceeded(format!(
                    "Model '{model_id}' is missing {missing}; policy eviction ran"
                ))),
                Err(error) => Err(CoreError::Internal(format!(
                    "Model telemetry was missing {missing} and policy eviction also failed: {error}"
                ))),
            };
        }
        if usage.exceeds(budget) {
            let eviction = self.synchronize(state, budget, cancel);
            return match eviction {
                Ok(_) => Err(CoreError::ResourceExceeded(format!(
                    "Model '{}' reported usage above the active budget; policy eviction ran",
                    model_id
                ))),
                Err(error) => Err(CoreError::Internal(format!(
                    "Model exceeded its budget and policy eviction also failed: {error}"
                ))),
            };
        }
        Ok(())
    }

    pub fn synchronize(
        &mut self,
        state: ResourceState,
        budget: ResourceBudget,
        cancel: &CancelToken,
    ) -> Result<Vec<String>> {
        let mut candidates = self.loaded.iter().cloned().collect::<Vec<_>>();
        candidates.sort_by(|left, right| {
            let left_role = self.specs.get(left).map(|spec| spec.role);
            let right_role = self.specs.get(right).map(|spec| spec.role);
            let left_rank = usize::from(left_role != Some(ModelRole::Specialist));
            let right_rank = usize::from(right_role != Some(ModelRole::Specialist));
            left_rank.cmp(&right_rank).then_with(|| left.cmp(right))
        });
        let mut unloaded = Vec::new();
        let mut first_error = None;
        for id in candidates {
            let role = self.specs.get(&id).map(|spec| spec.role);
            let specialist_eviction = matches!(state, ResourceState::Gaming | ResourceState::HeavyApp)
                && role == Some(ModelRole::Specialist);
            let full_eviction = matches!(state, ResourceState::Pressure | ResourceState::Standby);
            if !specialist_eviction && !full_eviction && !self.usage().exceeds(budget) {
                continue;
            }
            match self.unload(&id, cancel) {
                Ok(true) => unloaded.push(id),
                Ok(false) => {}
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            Err(error)
        } else {
            Ok(unloaded)
        }
    }

    pub fn unload(&mut self, model_id: &str, cancel: &CancelToken) -> Result<bool> {
        let should_unload = self.loaded.contains(model_id)
            || self
                .providers
                .get(model_id)
                .map(|provider| provider.is_loaded() || provider.needs_cleanup())
                .unwrap_or(false);
        if !should_unload {
            return Ok(false);
        }
        let provider = self
            .providers
            .get_mut(model_id)
            .ok_or_else(|| CoreError::ModelUnavailable(format!("Unknown model '{model_id}'")))?;
        let result = provider.unload(cancel);
        let provider_loaded = provider.is_loaded();
        let needs_cleanup = provider.needs_cleanup();
        if result.is_ok() || (!provider_loaded && !needs_cleanup) {
            self.loaded.remove(model_id);
        }
        result?;
        Ok(true)
    }

    pub fn shutdown(&mut self, cancel: &CancelToken) -> Result<Vec<String>> {
        let mut ids = self.loaded.iter().cloned().collect::<Vec<_>>();
        ids.sort();
        let mut unloaded = Vec::new();
        let mut first_error = None;
        for id in ids {
            match self.unload(&id, cancel) {
                Ok(true) => unloaded.push(id),
                Ok(false) => {}
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            Err(error)
        } else {
            Ok(unloaded)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModelIntent {
    ToolCall(ToolCall),
    ScreenTask(String),
    Response(String),
    Noop(String),
    Escalate(EscalationRequest),
}

pub fn parse_model_intent(raw: &str) -> Result<ModelIntent> {
    if raw.len() > 16 * 1024 {
        return Err(CoreError::InvalidModelOutput(
            "Model output exceeds 16 KiB".to_string(),
        ));
    }
    let value: Value = serde_json::from_str(raw)
        .map_err(|error| CoreError::InvalidModelOutput(format!("Invalid model JSON: {error}")))?;
    let object = value.as_object().ok_or_else(|| {
        CoreError::InvalidModelOutput("Model output must be a JSON object".to_string())
    })?;
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::InvalidModelOutput("Model output needs a string type".to_string()))?;
    match kind {
        "tool_call" => {
            expect_keys(object, &["type", "tool", "arguments"], &["rationale"])?;
            let tool = required_string(object, "tool", 128)?;
            let arguments = object
                .get("arguments")
                .cloned()
                .ok_or_else(|| CoreError::InvalidModelOutput("Missing arguments".to_string()))?;
            if !arguments.is_object() {
                return Err(CoreError::InvalidModelOutput(
                    "Tool arguments must be an object".to_string(),
                ));
            }
            if let Some(rationale) = object.get("rationale") {
                if rationale.as_str().is_none_or(|text| text.len() > 500) {
                    return Err(CoreError::InvalidModelOutput(
                        "Model rationale must be a string of at most 500 bytes".to_string(),
                    ));
                }
            }
            Ok(ModelIntent::ToolCall(ToolCall { tool, arguments }))
        }
        "screen_task" => {
            expect_keys(object, &["type", "task"], &[])?;
            let task = required_string(object, "task", 4096)?;
            Ok(ModelIntent::ScreenTask(task))
        }
        "escalate" => {
            expect_keys(object, &["type", "task", "reason"], &[])?;
            let task = required_string(object, "task", 4096)?;
            let reason = required_string(object, "reason", 64)?;
            let reason = EscalationReason::parse(&reason).ok_or_else(|| {
                CoreError::InvalidModelOutput(format!(
                    "Unsupported escalation reason '{reason}'"
                ))
            })?;
            Ok(ModelIntent::Escalate(EscalationRequest { task, reason }))
        }
        "response" | "noop" => {
            expect_keys(object, &["type", "text"], &[])?;
            let text = required_string(object, "text", 4096)?;
            if kind == "response" {
                Ok(ModelIntent::Response(text))
            } else {
                Ok(ModelIntent::Noop(text))
            }
        }
        _ => Err(CoreError::InvalidModelOutput(format!(
            "Unsupported model output type '{kind}'"
        ))),
    }
}

fn expect_keys(object: &Map<String, Value>, required: &[&str], optional: &[&str]) -> Result<()> {
    for key in required {
        if !object.contains_key(*key) {
            return Err(CoreError::InvalidModelOutput(format!(
                "Missing model output field '{key}'"
            )));
        }
    }
    if let Some(key) = object
        .keys()
        .find(|key| !required.contains(&key.as_str()) && !optional.contains(&key.as_str()))
    {
        return Err(CoreError::InvalidModelOutput(format!(
            "Unexpected model output field '{key}'"
        )));
    }
    Ok(())
}

fn required_string(object: &Map<String, Value>, key: &str, max_bytes: usize) -> Result<String> {
    let value = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::InvalidModelOutput(format!("Field '{key}' must be a string")))?;
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > max_bytes {
        return Err(CoreError::InvalidModelOutput(format!(
            "Field '{key}' is empty or exceeds {max_bytes} bytes"
        )));
    }
    Ok(trimmed.to_string())
}

pub mod mock {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };

    use super::*;

    #[derive(Debug)]
    struct ScriptedState {
        responses: VecDeque<Result<String>>,
        repeating: Option<String>,
        loaded: bool,
        load_count: usize,
        unload_count: usize,
        complete_count: usize,
        usage: ResourceUsage,
        last_request: Option<ModelRequest>,
    }

    #[derive(Clone, Debug)]
    pub struct ScriptedProviderHandle {
        state: Arc<Mutex<ScriptedState>>,
    }

    impl ScriptedProviderHandle {
        pub fn load_count(&self) -> usize {
            self.lock().load_count
        }

        pub fn unload_count(&self) -> usize {
            self.lock().unload_count
        }

        pub fn complete_count(&self) -> usize {
            self.lock().complete_count
        }

        pub fn is_loaded(&self) -> bool {
            self.lock().loaded
        }

        pub fn last_request(&self) -> Option<ModelRequest> {
            self.lock().last_request.clone()
        }

        pub fn set_usage(&self, usage: ResourceUsage) {
            self.lock().usage = usage;
        }

        fn lock(&self) -> std::sync::MutexGuard<'_, ScriptedState> {
            self.state.lock().expect("scripted provider lock")
        }
    }

    #[derive(Debug)]
    pub struct ScriptedProvider {
        state: Arc<Mutex<ScriptedState>>,
    }

    impl ScriptedProvider {
        pub fn new(responses: Vec<String>) -> (Self, ScriptedProviderHandle) {
            Self::from_results(responses.into_iter().map(Ok).collect())
        }

        pub fn from_results(responses: Vec<Result<String>>) -> (Self, ScriptedProviderHandle) {
            Self::build(responses, None, ResourceUsage::default())
        }

        pub fn repeating(response: String) -> (Self, ScriptedProviderHandle) {
            Self::build(Vec::new(), Some(response), ResourceUsage::default())
        }

        pub fn with_usage(self, usage: ResourceUsage) -> Self {
            self.state.lock().expect("scripted provider lock").usage = usage;
            self
        }

        pub fn handle(&self) -> ScriptedProviderHandle {
            ScriptedProviderHandle {
                state: Arc::clone(&self.state),
            }
        }

        fn build(
            responses: Vec<Result<String>>,
            repeating: Option<String>,
            usage: ResourceUsage,
        ) -> (Self, ScriptedProviderHandle) {
            let state = Arc::new(Mutex::new(ScriptedState {
                responses: responses.into(),
                repeating,
                loaded: false,
                load_count: 0,
                unload_count: 0,
                complete_count: 0,
                usage,
                last_request: None,
            }));
            let provider = Self {
                state: Arc::clone(&state),
            };
            let handle = ScriptedProviderHandle { state };
            (provider, handle)
        }
    }

    impl ModelProvider for ScriptedProvider {
        fn load(&mut self, _spec: &ModelSpec, cancel: &CancelToken) -> Result<()> {
            cancel.check()?;
            let mut state = self.state.lock().expect("scripted provider lock");
            state.loaded = true;
            state.load_count += 1;
            Ok(())
        }

        fn unload(&mut self, cancel: &CancelToken) -> Result<()> {
            cancel.check()?;
            let mut state = self.state.lock().expect("scripted provider lock");
            state.loaded = false;
            state.unload_count += 1;
            Ok(())
        }

        fn complete(&mut self, request: &ModelRequest, cancel: &CancelToken) -> Result<String> {
            cancel.check()?;
            let mut state = self.state.lock().expect("scripted provider lock");
            if !state.loaded {
                return Err(CoreError::ModelUnavailable(
                    "Scripted provider is not loaded".to_string(),
                ));
            }
            state.complete_count += 1;
            state.last_request = Some(request.clone());
            let response = state
                .responses
                .pop_front()
                .or_else(|| state.repeating.clone().map(Ok))
                .unwrap_or_else(|| {
                    Err(CoreError::ModelUnavailable(
                        "No scripted model response remains".to_string(),
                    ))
                });
            cancel.check()?;
            response
        }

        fn usage(&self) -> ResourceUsage {
            self.state.lock().expect("scripted provider lock").usage
        }

        fn is_loaded(&self) -> bool {
            self.state.lock().expect("scripted provider lock").loaded
        }
    }
}
