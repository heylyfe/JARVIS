use desktop_agent::control::ControlClient;
use jarvis_core::tool::{
    ActionClass, ConfirmationRequirement, PermissionLevel, Tool, ToolContext, ToolDefinition,
};
use jarvis_core::{CancelToken, CoreError, Result, ToolResult, Verification};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopJobCard {
    pub actions: Vec<String>,
    /// "available" or "cannot".
    pub undo: String,
    pub undo_note: String,
}

impl DesktopJobCard {
    pub fn from_value(value: &Value) -> Option<Self> {
        let actions = value
            .get("actions")?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let undo = value.get("undo")?.as_str()?.to_string();
        let undo_note = value
            .get("undo_note")
            .and_then(Value::as_str)
            .unwrap_or("cannot undo this one.")
            .to_string();
        Some(Self {
            actions,
            undo,
            undo_note,
        })
    }

    fn to_value(&self) -> Value {
        json!({
            "actions": self.actions,
            "undo": self.undo,
            "undo_note": self.undo_note,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopTask {
    pub id: u64,
    pub title: String,
    pub state: String,
    pub outcome: Option<String>,
    pub notes: Vec<String>,
    /// Short card for a long job, when there is one.
    pub job_card: Option<DesktopJobCard>,
}

impl DesktopTask {
    pub fn from_value(value: &Value) -> Result<Self> {
        let id = value
            .get("task_id")
            .and_then(Value::as_u64)
            .ok_or_else(|| CoreError::ToolFailed("Desktop Agent returned no task id".into()))?;
        let state = value
            .get("state")
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::ToolFailed("Desktop Agent returned no task state".into()))?;
        if !matches!(state, "running" | "paused" | "done" | "stopped") {
            return Err(CoreError::ToolFailed(format!(
                "Desktop Agent returned unknown task state {state:?}"
            )));
        }
        let outcome = value
            .get("outcome")
            .and_then(Value::as_str)
            .map(str::to_string);
        let notes = value
            .get("notes")
            .and_then(Value::as_array)
            .map(|notes| {
                notes
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            id,
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Desktop Agent task")
                .to_string(),
            state: state.to_string(),
            outcome,
            notes,
            job_card: value.get("job_card").and_then(DesktopJobCard::from_value),
        })
    }

    pub fn is_running(&self) -> bool {
        self.state == "running"
    }

    /// Running, or waiting for the person to press Continue.
    pub fn is_open(&self) -> bool {
        self.is_running() || self.state == "paused"
    }

    /// Echo has a step to do or a message to read on the screen.
    pub fn waits_for_person(&self) -> bool {
        self.state == "paused"
            && self.notes.last().map(String::as_str) == Some(desktop_agent::session::WAITS_FOR_YOU)
    }

    /// It ended because the person said no to a step.
    pub fn was_refused(&self) -> bool {
        let last = self.notes.last().map(String::as_str).unwrap_or_default();
        last.starts_with("Not approved") || last == "The person said no."
    }

    pub fn summary(&self) -> String {
        match (self.state.as_str(), self.outcome.as_deref()) {
            ("running", _) => format!("Desktop Agent task {} is acting", self.id),
            ("stopped", _) => format!("Desktop Agent task {} stopped", self.id),
            ("done", Some("completed")) => {
                format!("Desktop Agent task {} completed", self.id)
            }
            ("done", Some("needs_input")) => {
                format!("Desktop Agent task {} needs your input", self.id)
            }
            ("done", Some(outcome)) => {
                format!(
                    "Desktop Agent task {} finished with outcome {outcome}",
                    self.id
                )
            }
            ("done", None) => format!("Desktop Agent task {} finished", self.id),
            _ => format!("Desktop Agent task {} is {}", self.id, self.state),
        }
    }

    fn data(&self) -> Value {
        json!({
            "task_id": self.id,
            "title": self.title,
            "state": self.state,
            "outcome": self.outcome,
            "notes": self.notes,
            "job_card": self.job_card.as_ref().map(DesktopJobCard::to_value),
        })
    }
}

pub trait DesktopAgentPort: Send + Sync {
    fn run_task(&self, task: &str, cancel: &CancelToken) -> Result<DesktopTask>;
    fn task_status(&self, id: u64, cancel: &CancelToken) -> Result<DesktopTask>;
    fn stop(&self, cancel: &CancelToken) -> Result<()>;

    /// Waits with the task while the person talks. False when it cannot.
    fn hold(&self) -> Result<bool> {
        Ok(false)
    }

    /// Plans a task that is probably about to come. True once its first step
    /// runs, which only ever opens something.
    fn prepare(&self, _task: &str) -> Result<bool> {
        Ok(false)
    }

    /// Changes the task that waits or just ended, or goes on when `said` is
    /// empty. None when there is nothing to change.
    fn change(&self, _said: &str) -> Result<Option<DesktopTask>> {
        Ok(None)
    }

    /// Stops every mouse and keyboard action Echo is doing. True when Echo
    /// was there to freeze.
    fn freeze(&self) -> Result<bool> {
        Ok(false)
    }

    /// Lets Echo go on after a freeze.
    fn resume(&self) -> Result<bool> {
        Ok(false)
    }

    /// True when Echo has a task that is running or waiting for the person.
    fn active_task(&self) -> Result<bool> {
        Ok(false)
    }

    fn is_synthetic(&self) -> bool {
        false
    }
}

impl DesktopAgentPort for ControlClient {
    fn run_task(&self, task: &str, cancel: &CancelToken) -> Result<DesktopTask> {
        cancel.check()?;
        let value = self.run_task(task).map_err(agent_error)?;
        DesktopTask::from_value(&value)
    }

    fn task_status(&self, id: u64, cancel: &CancelToken) -> Result<DesktopTask> {
        cancel.check()?;
        let value = self.task_status(id).map_err(agent_error)?;
        cancel.check()?;
        DesktopTask::from_value(&value)
    }

    fn stop(&self, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        self.stop().map_err(agent_error)?;
        cancel.check()?;
        Ok(())
    }

    fn hold(&self) -> Result<bool> {
        self.hold().map(|held| !held.is_null()).map_err(agent_error)
    }

    fn prepare(&self, task: &str) -> Result<bool> {
        self.prepare(task)
            .map(|answer| answer["started"] == true)
            .map_err(agent_error)
    }

    fn change(&self, said: &str) -> Result<Option<DesktopTask>> {
        let value = self.change(said).map_err(agent_error)?;
        (!value.is_null())
            .then(|| DesktopTask::from_value(&value))
            .transpose()
    }

    fn freeze(&self) -> Result<bool> {
        self.freeze().map(|_| true).map_err(agent_error)
    }

    fn resume(&self) -> Result<bool> {
        self.resume().map(|_| true).map_err(agent_error)
    }

    fn active_task(&self) -> Result<bool> {
        self.active_task().map_err(agent_error)
    }
}

fn agent_error(error: String) -> CoreError {
    CoreError::ToolFailed(error)
}

#[derive(Default)]
pub(crate) struct DesktopState {
    pub current: Option<DesktopTask>,
}

pub(crate) type SharedDesktopState = Arc<Mutex<DesktopState>>;

#[derive(Clone)]
pub(crate) struct DesktopContext {
    pub port: Arc<dyn DesktopAgentPort>,
    pub state: SharedDesktopState,
    /// Echo uses the mouse and keyboard itself, and only risky steps ask.
    pub hands_on: bool,
}

pub(crate) struct DesktopAgentTool {
    name: &'static str,
    context: DesktopContext,
}

impl DesktopAgentTool {
    pub(crate) fn new(name: &'static str, context: DesktopContext) -> Self {
        Self { name, context }
    }

    /// The built-in screen task name, served by the attached desktop agent.
    pub(crate) fn screen_task(context: DesktopContext) -> Self {
        Self::new("screen_task", context)
    }

    fn mode(&self) -> &'static str {
        if self.context.hands_on {
            "Drive"
        } else {
            "Guide"
        }
    }
}

impl Tool for DesktopAgentTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name.into(),
            description: format!(
                "Run one typed Desktop Agent task in {} mode after explicit confirmation.",
                self.mode()
            ),
            permission: PermissionLevel::Launch,
            confirmation: ConfirmationRequirement::Always,
            // Echo class: Core asks every time, even with Full Access on
            // (Launch + Always is skipped under Full Access).
            action: ActionClass::Echo,
            parameters: json!({
                "type": "object",
                "properties": {
                    "task": {"type": "string", "minLength": 1, "maxLength": 500}
                },
                "required": ["task"],
                "additionalProperties": false
            }),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> Result<()> {
        task_argument(arguments).map(|_| ())
    }

    fn validate_context(&self, _arguments: &Value, context: &ToolContext<'_>) -> Result<()> {
        context.cancel.check()?;
        let state = self
            .context
            .state
            .lock()
            .map_err(|_| CoreError::Internal("Desktop Agent state lock failed".into()))?;
        if state.current.as_ref().is_some_and(DesktopTask::is_running) {
            return Err(CoreError::Busy(
                "Desktop Agent is already acting; cancel that task first".into(),
            ));
        }
        Ok(())
    }

    fn describe_call(&self, arguments: &Value) -> Result<String> {
        Ok(format!(
            "{} {:?}",
            if self.context.hands_on {
                "Echo will do this on your screen:"
            } else {
                "Echo will show you how to do this:"
            },
            task_argument(arguments)?
        ))
    }

    fn execute(&self, arguments: &Value, context: &ToolContext<'_>) -> Result<ToolResult> {
        let task = task_argument(arguments)?.trim().to_string();
        context.cancel.check()?;
        let accepted = self.context.port.run_task(&task, context.cancel)?;
        if context.cancel.is_cancelled() {
            if let Err(error) = self.context.port.stop(&CancelToken::new()) {
                return Err(CoreError::ToolFailed(format!(
                    "Desktop Agent task {} was accepted but cancellation failed: {error}",
                    accepted.id
                )));
            }
            return Err(CoreError::Cancelled);
        }
        let mut state = self
            .context
            .state
            .lock()
            .map_err(|_| CoreError::Internal("Desktop Agent state lock failed".into()))?;
        if state.current.as_ref().is_some_and(DesktopTask::is_running) {
            if let Err(error) = self.context.port.stop(&CancelToken::new()) {
                return Err(CoreError::ToolFailed(format!(
                    "Desktop Agent started duplicate task {} and stop failed: {error}",
                    accepted.id
                )));
            }
            return Err(CoreError::Busy(
                "Desktop Agent started a duplicate task; stop was requested".into(),
            ));
        }
        state.current = Some(accepted.clone());
        Ok(ToolResult {
            summary: format!(
                "Desktop Agent task {} accepted in {} mode; final outcome is asynchronous",
                accepted.id,
                self.mode()
            ),
            data: accepted.data(),
            synthetic: self.context.port.is_synthetic(),
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        _result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> Result<Verification> {
        Ok(Verification::unverified(
            "Desktop Agent accepted the task; the host tracks its final outcome separately",
        ))
    }
}

fn task_argument(arguments: &Value) -> Result<&str> {
    let object = arguments.as_object().ok_or_else(|| {
        CoreError::InvalidArguments("Desktop Agent arguments must be an object".into())
    })?;
    if object.len() != 1 {
        return Err(CoreError::InvalidArguments(
            "Desktop Agent accepts only a task argument".into(),
        ));
    }
    let task = object
        .get("task")
        .and_then(Value::as_str)
        .ok_or_else(|| CoreError::InvalidArguments("Desktop Agent task must be text".into()))?;
    if task.trim().is_empty() || task.len() > 64 * 1024 || task.contains('\0') {
        return Err(CoreError::InvalidArguments(
            "Desktop Agent task must be non-empty, at most 64 KiB, and contain no NUL".into(),
        ));
    }
    Ok(task)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoPort;

    impl DesktopAgentPort for NoPort {
        fn run_task(&self, _task: &str, _cancel: &CancelToken) -> Result<DesktopTask> {
            unreachable!("definition only")
        }

        fn task_status(&self, _id: u64, _cancel: &CancelToken) -> Result<DesktopTask> {
            unreachable!("definition only")
        }

        fn stop(&self, _cancel: &CancelToken) -> Result<()> {
            unreachable!("definition only")
        }
    }

    #[test]
    fn a_task_that_waits_for_continue_is_still_open() {
        let task = json!({"task_id": 1, "state": "paused"});
        let task = DesktopTask::from_value(&task).unwrap();
        assert!(task.is_open() && !task.waits_for_person());
        let step = json!({"task_id": 1, "state": "paused", "notes": ["waiting for you"]});
        assert!(DesktopTask::from_value(&step).unwrap().waits_for_person());
    }

    #[test]
    fn desktop_agent_tool_uses_the_always_confirm_echo_class() {
        let tool = DesktopAgentTool::new("desktop_agent", DesktopContext {
            port: Arc::new(NoPort),
            state: SharedDesktopState::default(),
            hands_on: false,
        });
        let definition = tool.definition();
        assert_eq!(definition.action, ActionClass::Echo);
        assert_eq!(definition.confirmation, ConfirmationRequirement::Always);
    }
}
