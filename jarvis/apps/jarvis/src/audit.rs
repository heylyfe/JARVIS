use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditEventKind {
    Turn,
    ToolExecution,
    PermissionDenied,
    ConfirmationRequested,
    ConfirmationApproved,
    ConfirmationDenied,
    ModelFailure,
    ModelEscalation,
    MemoryChange,
    ResourceChange,
    FullAccessChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditOutcome {
    Success,
    Failure,
    Pending,
    Denied,
    Unverified,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEvent {
    pub sequence: u64,
    pub timestamp_unix_ms: u64,
    pub request_id: String,
    pub kind: AuditEventKind,
    pub tool: Option<String>,
    pub app: String,
    pub outcome: AuditOutcome,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct AuditLog {
    events: VecDeque<AuditEvent>,
    capacity: usize,
    next_sequence: u64,
}

impl Default for AuditLog {
    fn default() -> Self {
        Self {
            events: VecDeque::new(),
            capacity: 256,
            next_sequence: 1,
        }
    }
}

impl AuditLog {
    pub fn record(
        &mut self,
        request_id: impl Into<String>,
        kind: AuditEventKind,
        tool: Option<String>,
        outcome: AuditOutcome,
        detail: impl Into<String>,
    ) {
        let app = app_for_event(kind, tool.as_deref());
        self.record_for_app(app, request_id, kind, tool, outcome, detail);
    }

    pub(crate) fn record_for_app(
        &mut self,
        app: impl Into<String>,
        request_id: impl Into<String>,
        kind: AuditEventKind,
        tool: Option<String>,
        outcome: AuditOutcome,
        detail: impl Into<String>,
    ) {
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.saturating_add(1);
        let timestamp_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(u64::MAX as u128) as u64;
        let app = app.into();
        self.events.push_back(AuditEvent {
            sequence,
            timestamp_unix_ms,
            request_id: request_id.into(),
            kind,
            tool,
            app: if app.trim().is_empty() {
                "JARVIS".to_string()
            } else {
                app
            },
            outcome,
            detail: detail.into(),
        });
        while self.events.len() > self.capacity {
            self.events.pop_front();
        }
    }

    pub fn events(&self) -> &VecDeque<AuditEvent> {
        &self.events
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn recent_actions(&self, limit: usize) -> Vec<String> {
        self.events
            .iter()
            .rev()
            .filter(|event| event.outcome != AuditOutcome::Pending)
            .filter_map(|event| {
                let outcome = action_outcome(event.outcome);
                let app = event.app.as_str();
                match event.kind {
                    AuditEventKind::ToolExecution => {
                        let tool = event
                            .tool
                            .as_deref()
                            .unwrap_or("unknown tool")
                            .replace('_', " ");
                        match (event.tool.as_deref(), event.outcome) {
                            (Some("screen_task"), AuditOutcome::Success) => {
                                Some(format!("[{app}] handed to Echo."))
                            }
                            (Some("screen_task"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] handed to Echo; screen outcome unverified."
                            )),
                            (Some("play_macro"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] handed a macro to Automation; what it did is unverified."
                            )),
                            (Some("record_macro"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] was asked to record you; its window shows what it saved."
                            )),
                            (Some("open_setup"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] was asked to open a setup; its window shows what worked."
                            )),
                            (Some("vault_remember"), AuditOutcome::Success) => {
                                Some(format!("[{app}] remembered in vault Inbox."))
                            }
                            (Some("vault_remember"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] remembered in vault Inbox without verification."
                            )),
                            (Some("vault_forget"), AuditOutcome::Success) => {
                                Some(format!("[{app}] moved note to .trash."))
                            }
                            (Some("vault_forget"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] moved note to .trash without verification."
                            )),
                            (Some("vault_topic"), AuditOutcome::Success) => {
                                Some(format!("[{app}] answered from vault notes."))
                            }
                            (Some("vault_topic"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] answered from vault notes without verification."
                            )),
                            (Some("morning_brief"), AuditOutcome::Success) => {
                                Some(format!("[{app}] morning brief completed."))
                            }
                            (Some("morning_brief"), AuditOutcome::Unverified) => Some(format!(
                                "[{app}] morning brief completed without verification."
                            )),
                            _ => Some(format!("[{app}] {tool} {outcome}.")),
                        }
                    }
                    AuditEventKind::PermissionDenied => {
                        Some(format!("[{app}] An action was denied by safety policy."))
                    }
                    AuditEventKind::ConfirmationDenied => Some(format!(
                        "[{app}] You declined the requested action; nothing was changed."
                    )),
                    AuditEventKind::MemoryChange => {
                        Some(format!("[{app}] Persistent memory update {outcome}."))
                    }
                    AuditEventKind::ResourceChange => Some(format!(
                        "[{app}] Resource and model residency update {outcome}."
                    )),
                    AuditEventKind::ModelEscalation => {
                        Some(format!("[{app}] Specialist model handoff {outcome}."))
                    }
                    AuditEventKind::FullAccessChange => {
                        Some(format!("[{app}] Full Access {}: {outcome}.", event.detail))
                    }
                    AuditEventKind::Turn
                    | AuditEventKind::ConfirmationRequested
                    | AuditEventKind::ConfirmationApproved
                    | AuditEventKind::ModelFailure => None,
                }
            })
            .take(limit)
            .collect()
    }
}

pub(crate) fn app_for_tool(tool: &str) -> &'static str {
    match tool {
        "search" => "Search",
        "monitor" => "Monitor",
        "file_metadata" | "create_folder" | "open_path" | "file_change" => "Explorer",
        "vault_search" | "vault_remember" | "vault_forget" | "vault_topic" => "Notepad",
        "morning_brief" => "Daily",
        "desktop_agent" => "Echo",
        "settings_change" => "Settings",
        "network_change" => "Network",
        "screen_task" | "start_echo" => "Echo",
        "play_macro" | "record_macro" => "Automation",
        "open_setup" => "Workspaces",
        _ => "Unspecified",
    }
}

fn app_for_event(kind: AuditEventKind, tool: Option<&str>) -> &'static str {
    match kind {
        AuditEventKind::ToolExecution
        | AuditEventKind::PermissionDenied
        | AuditEventKind::ConfirmationRequested
        | AuditEventKind::ConfirmationApproved
        | AuditEventKind::ConfirmationDenied => tool.map(app_for_tool).unwrap_or("JARVIS"),
        _ => "JARVIS",
    }
}

fn action_outcome(outcome: AuditOutcome) -> &'static str {
    match outcome {
        AuditOutcome::Success => "completed",
        AuditOutcome::Unverified => "completed without verification",
        AuditOutcome::Failure => "failed",
        AuditOutcome::Denied => "was denied",
        AuditOutcome::Pending => "is still pending",
    }
}
