use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap, HashMap},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;

use crate::{
    action_log::UndoRecord,
    cancellation::CancelToken,
    error::{CoreError, Result},
    resource::ResourceSample,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PermissionLevel {
    Read,
    Launch,
    Write,
    Destructive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmationRequirement {
    Never,
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionClass {
    ReadOnly,
    FileChange,
    SettingsChange,
    NetworkChange,
    Launch,
    Echo,
    MemoryWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionRisk {
    Routine,
    WindowsDefender,
    WindowsUpdates,
    SecureBoot,
    Tpm,
    Drivers,
    Store,
    Xbox,
    AntiCheat,
    DeleteOutsideUser,
    Privileged,
    Firewall,
}

impl ActionRisk {
    pub fn requires_separate_confirmation(self) -> bool {
        self != Self::Routine
    }

    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Routine => None,
            Self::WindowsDefender => Some("Windows Defender"),
            Self::WindowsUpdates => Some("Windows Updates"),
            Self::SecureBoot => Some("Secure Boot"),
            Self::Tpm => Some("TPM"),
            Self::Drivers => Some("drivers"),
            Self::Store => Some("the Microsoft Store"),
            Self::Xbox => Some("Xbox"),
            Self::AntiCheat => Some("anti-cheat"),
            Self::DeleteOutsideUser => Some("deleting outside the user's own folders"),
            Self::Privileged => Some("admin or privileged actions"),
            Self::Firewall => Some("network firewall changes"),
        }
    }

    pub fn for_setting(key: &str) -> Self {
        let key = key.to_ascii_lowercase();
        let normalized = key.replace('-', "_");
        if normalized.starts_with("windows.defender") {
            Self::WindowsDefender
        } else if normalized.starts_with("windows.update") {
            Self::WindowsUpdates
        } else if normalized.starts_with("windows.secure_boot")
            || normalized.starts_with("secureboot")
        {
            Self::SecureBoot
        } else if normalized.starts_with("windows.tpm")
            || normalized == "tpm"
            || normalized.starts_with("tpm.")
        {
            Self::Tpm
        } else if key.contains("anti-cheat") || key.contains("anticheat") {
            Self::AntiCheat
        } else if key
            .split(['.', '-', '_'])
            .any(|segment| matches!(segment, "driver" | "drivers"))
        {
            Self::Drivers
        } else if key
            .split(['.', '-', '_'])
            .any(|segment| segment == "store")
        {
            Self::Store
        } else if key
            .split(['.', '-', '_'])
            .any(|segment| segment == "xbox")
        {
            Self::Xbox
        } else if key
            .split(['.', '-', '_'])
            .any(|segment| segment == "firewall")
        {
            Self::Firewall
        } else if key
            .split(['.', '-', '_'])
            .any(|segment| matches!(segment, "admin" | "administrator" | "privileged" | "elevated"))
        {
            Self::Privileged
        } else {
            Self::Routine
        }
    }
}

pub fn deletion_risk(path: &Path, user_roots: &[PathBuf]) -> ActionRisk {
    let inside = path.canonicalize().ok().is_some_and(|path| {
        user_roots
            .iter()
            .filter_map(|root| root.canonicalize().ok())
            .any(|root| path.starts_with(root))
    });
    if inside {
        ActionRisk::Routine
    } else {
        ActionRisk::DeleteOutsideUser
    }
}

#[derive(Clone, Debug)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub permission: PermissionLevel,
    pub confirmation: ConfirmationRequirement,
    pub action: ActionClass,
    pub parameters: Value,
}

#[derive(Clone, Debug)]
pub struct ToolAvailability {
    pub definition: ToolDefinition,
    pub available: bool,
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub tool: String,
    pub arguments: Value,
}

#[derive(Clone, Debug)]
pub struct ToolContext<'a> {
    pub request_id: &'a str,
    pub cancel: &'a CancelToken,
    pub allowed_roots: &'a [PathBuf],
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub summary: String,
    pub data: Value,
    pub synthetic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerificationStatus {
    Verified,
    Unverified,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verification {
    pub status: VerificationStatus,
    pub detail: String,
}

impl Verification {
    pub fn verified(detail: impl Into<String>) -> Self {
        Self {
            status: VerificationStatus::Verified,
            detail: detail.into(),
        }
    }

    pub fn unverified(detail: impl Into<String>) -> Self {
        Self {
            status: VerificationStatus::Unverified,
            detail: detail.into(),
        }
    }

    pub fn failed(detail: impl Into<String>) -> Self {
        Self {
            status: VerificationStatus::Failed,
            detail: detail.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExecutionRecord {
    pub tool: String,
    pub result: ToolResult,
    pub log_summary: String,
    pub verification: Verification,
    pub duration: Duration,
    pub undo: Option<UndoRecord>,
}

pub trait Tool: Send + Sync {
    fn definition(&self) -> ToolDefinition;
    fn validate_arguments(&self, arguments: &Value) -> Result<()>;
    fn validate_context(
        &self,
        _arguments: &Value,
        _context: &ToolContext<'_>,
    ) -> Result<()> {
        Ok(())
    }
    fn risk(&self) -> ActionRisk {
        ActionRisk::Routine
    }
    fn action_risk(
        &self,
        _arguments: &Value,
        _context: &ToolContext<'_>,
    ) -> Result<ActionRisk> {
        Ok(self.risk())
    }
    fn undo_action(
        &self,
        _arguments: &Value,
        _result: &ToolResult,
        _verification: &Verification,
        _context: &ToolContext<'_>,
    ) -> Result<Option<UndoRecord>> {
        Ok(None)
    }
    fn describe_call(&self, arguments: &Value) -> Result<String>;
    fn log_summary(&self, _arguments: &Value, result: &ToolResult) -> Result<String> {
        Ok(result.summary.clone())
    }
    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult>;
    fn verify(
        &self,
        arguments: &Value,
        result: &ToolResult,
        context: &ToolContext<'_>,
    ) -> Result<Verification>;
}

#[derive(Clone, Debug)]
pub struct PermissionPolicy {
    allowed_tools: BTreeSet<String>,
    allowed_roots: Vec<PathBuf>,
    allow_launch: bool,
    allow_write: bool,
    confirm_reads: bool,
}

impl Default for PermissionPolicy {
    fn default() -> Self {
        let allowed_tools = [
            "search",
            "monitor",
            "file_metadata",
            "vault_search",
            "vault_remember",
            "vault_forget",
            "vault_topic",
            "morning_brief",
            "screen_task",
            "start_echo",
            "play_macro",
            "record_macro",
            "open_setup",
        ]
            .into_iter()
            .map(str::to_string)
            .collect();
        Self {
            allowed_tools,
            allowed_roots: Vec::new(),
            allow_launch: false,
            allow_write: false,
            confirm_reads: false,
        }
    }
}

impl PermissionPolicy {
    pub fn allow_tool(&mut self, name: impl Into<String>) {
        self.allowed_tools.insert(name.into());
    }

    pub fn deny_tool(&mut self, name: &str) {
        self.allowed_tools.remove(name);
    }

    pub fn allow_root(&mut self, root: PathBuf) {
        if !self.allowed_roots.contains(&root) {
            self.allowed_roots.push(root);
        }
    }

    pub fn set_launch_enabled(&mut self, enabled: bool) {
        self.allow_launch = enabled;
        if enabled {
            self.allow_tool("open_path");
        } else {
            self.deny_tool("open_path");
        }
    }

    pub fn set_write_enabled(&mut self, enabled: bool) {
        self.allow_write = enabled;
        if enabled {
            self.allow_tool("create_folder");
        } else {
            self.deny_tool("create_folder");
        }
    }

    pub fn set_confirm_reads(&mut self, enabled: bool) {
        self.confirm_reads = enabled;
    }

    pub fn allowed_roots(&self) -> &[PathBuf] {
        &self.allowed_roots
    }

    pub fn is_tool_allowed(&self, name: &str) -> bool {
        self.allowed_tools.contains(name)
    }

    fn authorize(
        &self,
        definition: &ToolDefinition,
        risk: ActionRisk,
        full_access: bool,
    ) -> Result<bool> {
        if !self.is_tool_allowed(&definition.name) {
            return Err(CoreError::PermissionDenied(format!(
                "Tool '{}' is disabled by policy",
                definition.name
            )));
        }
        match definition.permission {
            PermissionLevel::Read => {}
            PermissionLevel::Launch
                if self.allow_launch || definition.action == ActionClass::Echo => {}
            PermissionLevel::Write
                if self.allow_write || definition.action == ActionClass::MemoryWrite => {}
            PermissionLevel::Launch => {
                return Err(CoreError::PermissionDenied(
                    "Application and path launching is disabled by policy".to_string(),
                ))
            }
            PermissionLevel::Write => {
                return Err(CoreError::PermissionDenied(
                    "Write tools are disabled by policy".to_string(),
                ))
            }
            PermissionLevel::Destructive => {
                return Err(CoreError::PermissionDenied(
                    "Destructive tools are not available in this prototype".to_string(),
                ))
            }
        }
        Ok(risk.requires_separate_confirmation()
            || self.confirm_reads
            || matches!(
                definition.action,
                ActionClass::Echo | ActionClass::MemoryWrite
            )
            || (!full_access
                && (definition.confirmation == ConfirmationRequirement::Always
                    || definition.action != ActionClass::ReadOnly
                    || matches!(
                        definition.permission,
                        PermissionLevel::Launch | PermissionLevel::Write | PermissionLevel::Destructive
                    ))))
    }
}

#[derive(Clone, Debug)]
pub enum ActionRequest {
    Tool(ToolCall),
    Remember(String),
    Forget(u64),
    Resource(ResourceSample),
    Standby,
}

impl ActionRequest {
    pub fn audit_tool(&self) -> Option<String> {
        match self {
            Self::Tool(call) => Some(call.tool.clone()),
            Self::Remember(_) | Self::Forget(_) => Some("persistent_memory".to_string()),
            Self::Resource(_) | Self::Standby => Some("resource".to_string()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PendingAction {
    id: String,
    request_id: String,
    action: ActionRequest,
    risk: ActionRisk,
    summary: String,
    expires_at: SystemTime,
}

impl PendingAction {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn action(&self) -> &ActionRequest {
        &self.action
    }

    pub fn call(&self) -> Option<&ToolCall> {
        match &self.action {
            ActionRequest::Tool(call) => Some(call),
            _ => None,
        }
    }

    pub fn risk(&self) -> ActionRisk {
        self.risk
    }

    pub fn summary(&self) -> &str {
        &self.summary
    }

    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }
}

fn validated_definition(tool: &dyn Tool) -> Result<ToolDefinition> {
    let definition = tool.definition();
    if definition.name.is_empty()
        || !definition
            .name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
    {
        return Err(CoreError::Internal(
            "Tool names must be lowercase snake case".to_string(),
        ));
    }
    if !definition.parameters.is_object() {
        return Err(CoreError::Internal(format!(
            "Tool '{}' has a non-object parameter schema",
            definition.name
        )));
    }
    Ok(definition)
}

#[derive(Clone, Debug)]
pub enum Dispatch {
    Executed(ExecutionRecord),
    ConfirmationRequired(PendingAction),
}

pub struct ToolRegistry {
    tools: HashMap<String, Box<dyn Tool>>,
    policy: PermissionPolicy,
    confirmation_timeout: Duration,
    execution_timeout: Duration,
    full_access: bool,
    next_pending: AtomicU64,
}

impl ToolRegistry {
    pub fn new(policy: PermissionPolicy) -> Self {
        Self {
            tools: HashMap::new(),
            policy,
            confirmation_timeout: Duration::from_secs(60),
            execution_timeout: Duration::from_secs(30),
            full_access: false,
            next_pending: AtomicU64::new(1),
        }
    }

    pub fn with_confirmation_timeout(mut self, timeout: Duration) -> Self {
        self.confirmation_timeout = timeout;
        self
    }

    pub fn with_execution_timeout(mut self, timeout: Duration) -> Self {
        self.execution_timeout = timeout.clamp(Duration::from_millis(1), Duration::from_secs(300));
        self
    }

    pub fn register(&mut self, tool: Box<dyn Tool>) -> Result<()> {
        let definition = validated_definition(tool.as_ref())?;
        if self.tools.contains_key(&definition.name) {
            return Err(CoreError::Internal(format!(
                "Tool '{}' is already registered",
                definition.name
            )));
        }
        self.tools.insert(definition.name.clone(), tool);
        Ok(())
    }

    /// Installs a tool under its own name, replacing a built-in tool with the
    /// same name. Hosts use this to connect a built-in name to their own port.
    pub fn replace(&mut self, tool: Box<dyn Tool>) -> Result<()> {
        let definition = validated_definition(tool.as_ref())?;
        self.tools.insert(definition.name.clone(), tool);
        Ok(())
    }

    pub fn availability(&self) -> Vec<ToolAvailability> {
        let mut availability = self
            .tools
            .values()
            .map(|tool| {
                let mut definition = tool.definition();
                let authorization =
                    self.policy
                        .authorize(&definition, tool.risk(), self.full_access);
                let available = authorization.is_ok();
                if let Some(required) = authorization.as_ref().ok().copied() {
                    definition.confirmation = if required {
                        ConfirmationRequirement::Always
                    } else {
                        ConfirmationRequirement::Never
                    };
                }
                ToolAvailability {
                    definition,
                    available,
                    unavailable_reason: authorization.err().map(|error| error.to_string()),
                }
            })
            .collect::<Vec<_>>();
        availability.sort_by(|left, right| left.definition.name.cmp(&right.definition.name));
        availability
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.availability()
            .into_iter()
            .filter(|tool| tool.available)
            .map(|tool| tool.definition)
            .collect()
    }

    pub fn policy(&self) -> &PermissionPolicy {
        &self.policy
    }

    pub fn policy_mut(&mut self) -> &mut PermissionPolicy {
        &mut self.policy
    }

    pub(crate) fn set_full_access(&mut self, enabled: bool) {
        self.full_access = enabled;
    }

    pub(crate) fn validate_call_arguments(&self, call: &ToolCall) -> Result<()> {
        let tool = self.tool(&call.tool)?;
        validate_object(&call.arguments)?;
        tool.validate_arguments(&call.arguments)
    }

    pub(crate) fn prepare_confirmation(
        &self,
        request_id: &str,
        action: ActionRequest,
        summary: String,
    ) -> PendingAction {
        self.prepare_confirmation_with_risk(request_id, action, summary, ActionRisk::Routine)
    }

    fn prepare_confirmation_with_risk(
        &self,
        request_id: &str,
        action: ActionRequest,
        summary: String,
        risk: ActionRisk,
    ) -> PendingAction {
        let sequence = self.next_pending.fetch_add(1, Ordering::Relaxed);
        PendingAction {
            id: format!("confirm-{}-{sequence}", std::process::id()),
            request_id: request_id.to_string(),
            action,
            risk,
            summary,
            expires_at: SystemTime::now() + self.confirmation_timeout,
        }
    }

    pub(crate) fn dispatch(
        &self,
        call: ToolCall,
        request_id: &str,
        cancel: &CancelToken,
    ) -> Result<Dispatch> {
        cancel.check()?;
        self.validate_call_arguments(&call)?;
        let tool = self.tool(&call.tool)?;
        let definition = tool.definition();
        let context = ToolContext {
            request_id,
            cancel,
            allowed_roots: self.policy.allowed_roots(),
        };
        let risk = tool.action_risk(&call.arguments, &context)?;
        let confirmation_required =
            self.policy
                .authorize(&definition, risk, self.full_access)?;
        if confirmation_required {
            tool.validate_context(&call.arguments, &context)?;
            let summary = tool.describe_call(&call.arguments)?;
            let summary = match risk.reason() {
                Some(reason) => format!(
                    "{summary} Separate explicit confirmation is always required for {reason}."
                ),
                None => summary,
            };
            return Ok(Dispatch::ConfirmationRequired(
                self.prepare_confirmation_with_risk(
                    request_id,
                    ActionRequest::Tool(call),
                    summary,
                    risk,
                ),
            ));
        }
        self.execute_validated(tool, &call, request_id, cancel)
            .map(Dispatch::Executed)
    }

    pub(crate) fn execute_approved(
        &self,
        pending: &PendingAction,
        cancel: &CancelToken,
    ) -> Result<ExecutionRecord> {
        if SystemTime::now() > pending.expires_at {
            return Err(CoreError::ConfirmationExpired);
        }
        cancel.check()?;
        let call = pending.call().ok_or_else(|| {
            CoreError::Internal("Non-tool confirmation reached the tool executor".to_string())
        })?;
        let tool = self.tool(&call.tool)?;
        let definition = tool.definition();
        validate_object(&call.arguments)?;
        tool.validate_arguments(&call.arguments)?;
        let context = ToolContext {
            request_id: &pending.request_id,
            cancel,
            allowed_roots: self.policy.allowed_roots(),
        };
        let risk = tool.action_risk(&call.arguments, &context)?;
        if risk != pending.risk {
            return Err(CoreError::PermissionDenied(
                "Action risk changed; a new explicit confirmation is required".to_string(),
            ));
        }
        self.policy
            .authorize(&definition, risk, self.full_access)?;
        self.execute_validated(tool, call, &pending.request_id, cancel)
    }

    fn execute_validated(
        &self,
        tool: &dyn Tool,
        call: &ToolCall,
        request_id: &str,
        cancel: &CancelToken,
    ) -> Result<ExecutionRecord> {
        cancel.check()?;
        let tool_cancel = CancelToken::new();
        let watchdog = spawn_watchdog(cancel.clone(), tool_cancel.clone(), self.execution_timeout);
        let started = Instant::now();
        let context = ToolContext {
            request_id,
            cancel: &tool_cancel,
            allowed_roots: self.policy.allowed_roots(),
        };
        let outcome = (|| -> Result<(ToolResult, String, Verification, Option<UndoRecord>)> {
            tool.validate_context(&call.arguments, &context)?;
            let result = tool.execute(&call.arguments, &context)?;
            let verification = tool.verify(&call.arguments, &result, &context)?;
            if verification.status == VerificationStatus::Failed {
                return Err(CoreError::VerificationFailed(verification.detail));
            }
            let undo = tool.undo_action(&call.arguments, &result, &verification, &context)?;
            let log_summary = tool.log_summary(&call.arguments, &result)?;
            Ok((result, log_summary, verification, undo))
        })();
        watchdog.cancel();
        if cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        if tool_cancel.is_cancelled() {
            return Err(CoreError::Timeout(format!(
                "Tool '{}' exceeded {} ms; its result is uncertain and side effects may have committed",
                call.tool,
                self.execution_timeout.as_millis()
            )));
        }
        let (result, log_summary, verification, undo) = outcome?;
        Ok(ExecutionRecord {
            tool: call.tool.clone(),
            result,
            log_summary,
            verification,
            duration: started.elapsed(),
            undo,
        })
    }

    fn tool(&self, name: &str) -> Result<&dyn Tool> {
        self.tools
            .get(name)
            .map(Box::as_ref)
            .ok_or_else(|| CoreError::ToolNotFound(format!("Unknown tool '{name}'")))
    }
}

struct WatchTask {
    id: u64,
    deadline: Instant,
    parent: CancelToken,
    local: CancelToken,
}

impl PartialEq for WatchTask {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.deadline == other.deadline
    }
}

impl Eq for WatchTask {}

impl PartialOrd for WatchTask {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for WatchTask {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.deadline
            .cmp(&other.deadline)
            .then_with(|| self.id.cmp(&other.id))
    }
}

#[derive(Default)]
struct WatchState {
    tasks: BinaryHeap<Reverse<WatchTask>>,
}

#[derive(Default)]
struct WatchdogScheduler {
    state: Mutex<WatchState>,
    wake: Condvar,
}

struct WatchdogRegistration {
    scheduler: Arc<WatchdogScheduler>,
    id: u64,
}

impl WatchdogScheduler {
    fn global() -> Arc<Self> {
        static GLOBAL: OnceLock<Arc<WatchdogScheduler>> = OnceLock::new();
        Arc::clone(GLOBAL.get_or_init(|| {
            let scheduler = Arc::new(Self::default());
            let worker = Arc::clone(&scheduler);
            thread::Builder::new()
                .name("jarvis-tool-watchdog".to_string())
                .stack_size(256 * 1024)
                .spawn(move || worker.run())
                .expect("spawn JARVIS tool watchdog");
            scheduler
        }))
    }

    fn lock_state(&self) -> MutexGuard<'_, WatchState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn run(self: Arc<Self>) {
        let mut state = self.lock_state();
        loop {
            let now = Instant::now();
            state.tasks.retain(|task| {
                let trigger = task.0.parent.is_cancelled() || task.0.deadline <= now;
                if trigger {
                    task.0.local.cancel();
                }
                !trigger
            });
            if state.tasks.is_empty() {
                state = self
                    .wake
                    .wait(state)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                continue;
            }
            let wait = state
                .tasks
                .peek()
                .map(|task| task.0.deadline.saturating_duration_since(now))
                .unwrap_or_else(|| Duration::from_millis(2))
                .min(Duration::from_millis(2));
            state = match self.wake.wait_timeout(state, wait) {
                Ok((state, _)) => state,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
    }
}

impl WatchdogRegistration {
    fn cancel(self) {
        let mut state = self.scheduler.lock_state();
        state.tasks.retain(|task| task.0.id != self.id);
        drop(state);
        self.scheduler.wake.notify_one();
    }
}

fn spawn_watchdog(
    parent: CancelToken,
    local: CancelToken,
    timeout: Duration,
) -> WatchdogRegistration {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let scheduler = WatchdogScheduler::global();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    {
        let mut state = scheduler.lock_state();
        state.tasks.push(Reverse(WatchTask {
            id,
            deadline: Instant::now() + timeout,
            parent,
            local,
        }));
    }
    scheduler.wake.notify_one();
    WatchdogRegistration { scheduler, id }
}

fn validate_object(arguments: &Value) -> Result<()> {
    if arguments.is_object() {
        Ok(())
    } else {
        Err(CoreError::InvalidArguments(
            "Tool arguments must be a JSON object".to_string(),
        ))
    }
}
