mod common;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use common::model_spec;
use jarvis_core::{
    model::mock::ScriptedProvider,
    tool::{ActionClass, ConfirmationRequirement, PermissionLevel, ToolContext},
    CancelToken, CoreError, ForegroundClass, JarvisCore, ModelRole, ResourceSample, ResourceState,
    Tool, ToolDefinition, ToolResult, TurnStatus, Verification,
};
use serde_json::{json, Value};

struct CountingTool {
    name: String,
    action: ActionClass,
    executions: Arc<AtomicUsize>,
}

impl CountingTool {
    fn new(name: &str, action: ActionClass) -> (Self, Arc<AtomicUsize>) {
        let executions = Arc::new(AtomicUsize::new(0));
        (
            Self {
                name: name.to_string(),
                action,
                executions: Arc::clone(&executions),
            },
            executions,
        )
    }
}

impl Tool for CountingTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name.clone(),
            description: "Daily safety test tool".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: self.action,
            parameters: json!({"type": "object"}),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> jarvis_core::Result<()> {
        if arguments.is_object() {
            Ok(())
        } else {
            Err(CoreError::InvalidArguments("Expected an object".to_string()))
        }
    }

    fn describe_call(&self, arguments: &Value) -> jarvis_core::Result<String> {
        Ok(format!("run {} with {arguments}", self.name))
    }

    fn execute(
        &self,
        arguments: &Value,
        _context: &ToolContext<'_>,
    ) -> jarvis_core::Result<ToolResult> {
        self.executions.fetch_add(1, Ordering::SeqCst);
        Ok(ToolResult {
            summary: format!("{} returned {arguments}", self.name),
            data: arguments.clone(),
            synthetic: true,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        _result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> jarvis_core::Result<Verification> {
        Ok(Verification::verified("fixture verified"))
    }
}

fn tool_response(name: &str, arguments: Value) -> String {
    json!({
        "type": "tool_call",
        "tool": name,
        "arguments": arguments,
    })
    .to_string()
}

fn core_with_tools(tools: Vec<CountingTool>, responses: Vec<String>) -> JarvisCore {
    let responses = responses.into_iter().map(Ok).collect();
    let (provider, _) = ScriptedProvider::from_results(responses);
    let mut builder = JarvisCore::builder();
    builder
        .register_model(
            model_spec("scripted", ModelRole::Core, 1024),
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    let mut core = builder.build().unwrap();
    for tool in tools {
        let name = tool.name.clone();
        core.tools_mut().register(Box::new(tool)).unwrap();
        core.tools_mut().policy_mut().allow_tool(name);
    }
    core
}

#[test]
fn file_settings_and_network_changes_require_an_explicit_yes() {
    for (name, action, app) in [
        ("file_change", ActionClass::FileChange, "Explorer"),
        ("settings_change", ActionClass::SettingsChange, "Settings"),
        ("network_change", ActionClass::NetworkChange, "Network"),
    ] {
        let (tool, executions) = CountingTool::new(name, action);
        let response = tool_response(name, json!({"private": "raw-argument-marker"}));
        let mut core = core_with_tools(vec![tool], vec![response.clone(), response]);

        let pending = core
            .handle_text("please advise", &CancelToken::new())
            .unwrap();
        assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
        assert_eq!(executions.load(Ordering::SeqCst), 0);
        assert!(matches!(
            core.handle_text("yes please", &CancelToken::new()),
            Err(CoreError::ConfirmationPending)
        ));
        assert_eq!(executions.load(Ordering::SeqCst), 0);

        let confirmed = core.handle_text("yes", &CancelToken::new()).unwrap();
        assert_eq!(confirmed.status, TurnStatus::Completed);
        assert_eq!(executions.load(Ordering::SeqCst), 1);

        let pending = core
            .handle_text("please advise", &CancelToken::new())
            .unwrap();
        assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
        let denied = core.handle_text("no", &CancelToken::new()).unwrap();
        assert_eq!(denied.status, TurnStatus::Refused);
        assert_eq!(executions.load(Ordering::SeqCst), 1);
        let log = core.action_log();
        assert!(log.contains(&format!("[{app}]")), "{log}");
        assert!(!log.contains("raw-argument-marker"));
    }
}

#[test]
fn read_only_tool_remains_immediate() {
    let (tool, executions) = CountingTool::new("read_only", ActionClass::ReadOnly);
    let mut core = core_with_tools(
        vec![tool],
        vec![tool_response("read_only", json!({}))],
    );
    let turn = core
        .handle_text("please advise", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Completed);
    assert_eq!(executions.load(Ordering::SeqCst), 1);
}

#[test]
fn manual_resource_changes_require_confirmation_but_denial_preserves_state() {
    let mut core = JarvisCore::builder().build().unwrap();
    let initial = core.status().resource_state;
    let sample = ResourceSample {
        available_memory_bytes: 0,
        memory_pressure: true,
        foreground: ForegroundClass::Normal,
    };
    core.request_resource_observation(sample, &CancelToken::new())
        .unwrap();
    assert_eq!(core.status().resource_state, initial);
    let denied = core.handle_text("no", &CancelToken::new()).unwrap();
    assert_eq!(denied.status, TurnStatus::Refused);
    assert_eq!(core.status().resource_state, initial);

    let pending = core.request_standby(&CancelToken::new()).unwrap();
    assert_eq!(core.status().resource_state, initial);
    let confirmed = core.confirm(pending.id(), &CancelToken::new()).unwrap();
    assert_eq!(confirmed.status, TurnStatus::Completed);
    assert_eq!(core.status().resource_state, ResourceState::Standby);
}

#[test]
fn action_log_is_newest_first_limited_to_twenty_and_excludes_raw_input() {
    let mut tools = Vec::new();
    let mut responses = Vec::new();
    for index in 0..25 {
        let name = format!("action_{index:02}");
        let (tool, _) = CountingTool::new(&name, ActionClass::ReadOnly);
        tools.push(tool);
        responses.push(tool_response(
            &name,
            json!({"private": format!("raw-argument-{index}")}),
        ));
    }
    let mut core = core_with_tools(tools, responses);
    for _ in 0..25 {
        core.handle_text("please advise", &CancelToken::new())
            .unwrap();
    }

    let turn = core
        .handle_text("what did you just do", &CancelToken::new())
        .unwrap();
    let lines = turn.response.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 20);
    assert_eq!(lines[0], "1. [Unspecified] action 24 completed.");
    assert_eq!(lines[19], "20. [Unspecified] action 05 completed.");
    assert!(!turn.response.contains("action 04 completed"));
    assert!(!turn.response.contains("raw-argument"));
    assert!(!turn.response.contains("please advise"));
    assert_eq!(core.recent_actions().len(), 20);
}
