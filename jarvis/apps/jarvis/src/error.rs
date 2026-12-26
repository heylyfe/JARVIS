use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreError {
    InvalidInput(String),
    Cancelled,
    ConfirmationPending,
    ConfirmationNotFound,
    ConfirmationExpired,
    FullAccessAcceptanceRequired,
    PermissionDenied(String),
    ToolNotFound(String),
    InvalidArguments(String),
    ModelUnavailable(String),
    InvalidModelOutput(String),
    ToolUnavailable(String),
    EchoNotRunning(String),
    ToolFailed(String),
    VerificationFailed(String),
    ResourceExceeded(String),
    /// The prompt no longer fits in the model's context window.
    ContextExceeded(String),
    Timeout(String),
    /// The voice subsystem or another bounded component refused new work
    /// because an equivalent request is already active (canonical `busy`).
    Busy(String),
    LanguageRequired,
    Internal(String),
}

impl CoreError {
    pub fn category(&self) -> &'static str {
        match self {
            Self::InvalidInput(_) => "invalid_input",
            Self::Cancelled => "cancelled",
            Self::ConfirmationPending => "confirmation_pending",
            Self::ConfirmationNotFound => "confirmation_not_found",
            Self::ConfirmationExpired => "confirmation_expired",
            Self::FullAccessAcceptanceRequired => "full_access_acceptance_required",
            Self::PermissionDenied(_) => "permission_denied",
            Self::ToolNotFound(_) => "tool_not_found",
            Self::InvalidArguments(_) => "invalid_arguments",
            Self::ModelUnavailable(_) => "model_unavailable",
            Self::InvalidModelOutput(_) => "invalid_model_output",
            Self::ToolUnavailable(_) => "tool_unavailable",
            Self::EchoNotRunning(_) => "echo_not_running",
            Self::ToolFailed(_) => "tool_failed",
            Self::VerificationFailed(_) => "verification_failed",
            Self::ResourceExceeded(_) => "resource_exceeded",
            Self::ContextExceeded(_) => "context_exceeded",
            Self::Timeout(_) => "timeout",
            Self::Busy(_) => "busy",
            Self::LanguageRequired => "language_required",
            Self::Internal(_) => "internal",
        }
    }
}

impl Display for CoreError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidInput(message)
            | Self::PermissionDenied(message)
            | Self::ToolNotFound(message)
            | Self::InvalidArguments(message)
            | Self::ModelUnavailable(message)
            | Self::InvalidModelOutput(message)
            | Self::ToolUnavailable(message)
            | Self::EchoNotRunning(message)
            | Self::ToolFailed(message)
            | Self::VerificationFailed(message)
            | Self::ResourceExceeded(message)
            | Self::ContextExceeded(message)
            | Self::Timeout(message)
            | Self::Busy(message)
            | Self::Internal(message) => f.write_str(message),
            Self::Cancelled => f.write_str("The operation was cancelled"),
            Self::ConfirmationPending => {
                f.write_str("Confirm or deny the pending action before sending more input")
            }
            Self::ConfirmationNotFound => f.write_str("No matching pending confirmation exists"),
            Self::ConfirmationExpired => f.write_str("The pending confirmation expired"),
            Self::FullAccessAcceptanceRequired => {
                f.write_str("Full Access requires the current disclaimer and an exact typed acceptance")
            }
            Self::LanguageRequired => {
                f.write_str("A supported final transcript language is required")
            }
        }
    }
}

impl std::error::Error for CoreError {}

pub type Result<T> = std::result::Result<T, CoreError>;
