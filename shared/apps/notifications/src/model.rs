use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_TITLE_CHARS: usize = 128;
pub const MAX_BODY_CHARS: usize = 1024;
pub const MAX_ACTIONS: usize = 3;
pub const MAX_LABEL_CHARS: usize = 32;
pub const MAX_ROUTE_CHARS: usize = 128;

/// Words that would turn a notification into an approval prompt. Approval
/// always happens inside the owning app's UI, never from a toast.
const APPROVAL_WORDS: [&str; 7] = [
    "approve",
    "allow",
    "accept",
    "confirm",
    "grant",
    "authorize",
    "authorise",
];

/// The app that raised a notification, e.g. `automation`. Lowercase ASCII,
/// digits, `-` and `_`, 1 to 32 bytes, so it can be a settings key segment.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Source(String);

impl Source {
    pub const AUTOMATION: &'static str = "automation";
    pub const NETWORK: &'static str = "network";
    pub const UPDATER: &'static str = "updater";
    pub const RECOVERY: &'static str = "recovery";
    pub const RESOURCE_ENGINE: &'static str = "resource_engine";
    pub const SANDBOX: &'static str = "sandbox";
    pub const AUDIO: &'static str = "audio";
    pub const SCREENSHOT: &'static str = "screenshot";

    pub fn new(name: impl Into<String>) -> Result<Self, NotificationError> {
        let name = name.into();
        let mut chars = name.chars();
        let valid = name.len() <= 32
            && chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if valid {
            Ok(Self(name))
        } else {
            Err(NotificationError::InvalidSource(name))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Source {
    type Error = NotificationError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Source> for String {
    fn from(source: Source) -> Self {
        source.0
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "info" => Some(Self::Info),
            "warning" => Some(Self::Warning),
            "critical" => Some(Self::Critical),
            _ => None,
        }
    }
}

/// A button on the notification. There is deliberately no "approve" kind:
/// `Open` only brings the owning app to a screen where the user decides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Open the owning app at `route` (e.g. `runs/42`).
    Open { label: String, route: String },
    /// Close the notification without doing anything.
    Dismiss,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub source: Source,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    #[serde(default)]
    pub actions: Vec<Action>,
    /// Unix seconds after which the notification is stale and is not shown.
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// Same source + key within the de-duplication window counts as a repeat.
    /// Defaults to the title.
    #[serde(default)]
    pub dedup_key: Option<String>,
}

impl Notification {
    pub fn new(source: Source, severity: Severity, title: impl Into<String>) -> Self {
        Self {
            source,
            severity,
            title: title.into(),
            body: String::new(),
            actions: Vec::new(),
            expires_at: None,
            dedup_key: None,
        }
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = body.into();
        self
    }

    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    pub fn expires_at(mut self, unix_secs: u64) -> Self {
        self.expires_at = Some(unix_secs);
        self
    }

    pub fn dedup_key(mut self, key: impl Into<String>) -> Self {
        self.dedup_key = Some(key.into());
        self
    }

    pub fn effective_dedup_key(&self) -> &str {
        self.dedup_key.as_deref().unwrap_or(&self.title)
    }

    pub fn validate(&self) -> Result<(), NotificationError> {
        if self.title.trim().is_empty() {
            return Err(NotificationError::EmptyTitle);
        }
        if self.title.chars().count() > MAX_TITLE_CHARS {
            return Err(NotificationError::TooLong("title"));
        }
        if self.body.chars().count() > MAX_BODY_CHARS {
            return Err(NotificationError::TooLong("body"));
        }
        if self.actions.len() > MAX_ACTIONS {
            return Err(NotificationError::TooManyActions);
        }
        for action in &self.actions {
            if let Action::Open { label, route } = action {
                validate_action(label, route)?;
            }
        }
        Ok(())
    }
}

fn validate_action(label: &str, route: &str) -> Result<(), NotificationError> {
    if label.trim().is_empty() || label.chars().count() > MAX_LABEL_CHARS {
        return Err(NotificationError::InvalidAction(label.to_owned()));
    }
    if !valid_route(route) {
        return Err(NotificationError::InvalidAction(route.to_owned()));
    }
    if mentions_approval(&label.to_lowercase()) || mentions_approval(route) {
        return Err(NotificationError::ApprovalAction(label.to_owned()));
    }
    Ok(())
}

fn mentions_approval(text: &str) -> bool {
    APPROVAL_WORDS.iter().any(|word| text.contains(word))
}

/// Routes are short lowercase paths such as `runs/42`; never URLs or queries.
pub(crate) fn valid_route(route: &str) -> bool {
    !route.is_empty()
        && route.len() <= MAX_ROUTE_CHARS
        && route
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "/-_.".contains(c))
        && !route.contains("..")
        && !mentions_approval(route)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationError {
    InvalidSource(String),
    EmptyTitle,
    TooLong(&'static str),
    TooManyActions,
    InvalidAction(String),
    /// Notifications must never carry an approval; send the user to the app.
    ApprovalAction(String),
}

impl fmt::Display for NotificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSource(s) => write!(f, "invalid notification source: {s}"),
            Self::EmptyTitle => f.write_str("notification title is empty"),
            Self::TooLong(field) => write!(f, "notification {field} is too long"),
            Self::TooManyActions => write!(f, "at most {MAX_ACTIONS} actions are allowed"),
            Self::InvalidAction(a) => write!(f, "invalid notification action: {a}"),
            Self::ApprovalAction(a) => write!(
                f,
                "notifications cannot approve anything ({a}); open the app instead"
            ),
        }
    }
}

impl std::error::Error for NotificationError {}

/// What a click on a notification may do. Parsed from the activation
/// arguments; anything else is ignored. There is no approval variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activation {
    Open {
        id: u64,
        source: Source,
        route: String,
    },
}
