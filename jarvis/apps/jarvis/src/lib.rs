pub mod action_log;
pub mod adapters;
pub mod answer_text;
pub mod audit;
pub mod cancellation;
pub mod context;
pub mod core;
pub mod daily;
pub mod diagnostics;
pub mod echo;
pub mod error;
pub mod full_access;
pub mod input;
pub mod llama_server;
pub mod memory;
pub mod macros;
pub mod setups;
mod memory_tools;
pub mod model;
pub mod resource;
pub mod router;
pub mod security;
pub mod tool;
pub mod tools;
pub mod vault;
// One copy of the "what may an agent see" rules, so the two cannot drift apart.
#[path = "../../vault-mcp/src/guard.rs"]
mod vault_guard;
pub mod voice;

pub use action_log::{ActionJournal, ActionLogEntry, ActionLogKind, ActionLogOutcome, UndoRecord};
pub use cancellation::{CancelSource, CancelToken};
pub use core::{
    CoreStatus, EscalationPolicy, JarvisBuilder, JarvisCore, ResourceUpdate, RouteSource,
    TurnResult, TurnStatus,
};
pub use daily::LocalDaily;
pub use echo::EchoControl;
pub use error::{CoreError, Result};
pub use full_access::{
    FullAccessAcceptance, FullAccessDisclaimer, FullAccessSettings, FULL_ACCESS_ACCEPTANCE,
    FULL_ACCESS_DISCLAIMER, FULL_ACCESS_SETTING_KEY,
};
pub use input::{InputProcessor, Language, ProcessedInput};
pub use llama_server::{
    InferenceTelemetry, IntentSchemaMode, LlamaDevice, LlamaServerConfig, LlamaServerProvider,
    LLAMA_CPP_PIN,
};
pub use memory::{MemoryEntry, MemoryStore};
pub use model::{
    EscalationReason, EscalationRequest, Guest, ModelIntent, ModelManager, ModelProvider, ModelRequest,
    ModelRole, ModelSpec, ModelTurnMetrics, ResourceUsage,
};
pub use resource::{
    ForegroundClass, ResourceBudget, ResourceGovernor, ResourcePolicy, ResourceSample, ResourceState,
};
pub use resource::DEFAULT_RESIDENT_BUDGET_BYTES;
pub use tool::{
    deletion_risk, ActionClass, ActionRequest, ActionRisk, ExecutionRecord, PendingAction,
    PermissionPolicy, Tool, ToolAvailability, ToolCall, ToolDefinition, ToolResult, Verification,
    VerificationStatus,
};
pub use vault::LocalVault;
