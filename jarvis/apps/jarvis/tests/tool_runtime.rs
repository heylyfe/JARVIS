mod common;

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use common::model_spec;
use jarvis_core::{
    model::mock::ScriptedProvider,
    tool::{ActionClass, ConfirmationRequirement, PermissionLevel, ToolContext},
    CancelSource, CancelToken, CoreError, JarvisCore, ModelRole, Tool, ToolDefinition, ToolResult,
    Verification,
};
use serde_json::{json, Value};

struct SlowTool {
    name: String,
    ignore_cancellation: bool,
    observed_cancellation: Arc<AtomicBool>,
    verified: Arc<AtomicBool>,
}

impl Tool for SlowTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name.clone(),
            description: "Timeout test tool".to_string(),
            permission: PermissionLevel::Read,
            confirmation: ConfirmationRequirement::Never,
            action: ActionClass::ReadOnly,
            parameters: json!({"type": "object", "additionalProperties": false}),
        }
    }

    fn validate_arguments(&self, arguments: &Value) -> jarvis_core::Result<()> {
        if arguments
            .as_object()
            .is_some_and(|object| object.is_empty())
        {
            Ok(())
        } else {
            Err(CoreError::InvalidArguments(
                "Expected no arguments".to_string(),
            ))
        }
    }

    fn describe_call(&self, _arguments: &Value) -> jarvis_core::Result<String> {
        Ok("run timeout fixture".to_string())
    }

    fn execute(
        &self,
        _arguments: &Value,
        context: &ToolContext<'_>,
    ) -> jarvis_core::Result<ToolResult> {
        if self.ignore_cancellation {
            thread::sleep(Duration::from_millis(40));
        } else {
            let deadline = Instant::now() + Duration::from_millis(200);
            while Instant::now() < deadline {
                if context.cancel.is_cancelled() {
                    self.observed_cancellation.store(true, Ordering::SeqCst);
                    return Err(CoreError::Cancelled);
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
        Ok(ToolResult {
            summary: "late result".to_string(),
            data: Value::Null,
            synthetic: true,
        })
    }

    fn verify(
        &self,
        _arguments: &Value,
        _result: &ToolResult,
        _context: &ToolContext<'_>,
    ) -> jarvis_core::Result<Verification> {
        self.verified.store(true, Ordering::SeqCst);
        Ok(Verification::verified("fixture verified"))
    }
}

fn core_with_tool(tool: SlowTool, timeout: Duration) -> JarvisCore {
    let name = tool.name.clone();
    let response = format!("{{\"type\":\"tool_call\",\"tool\":\"{name}\",\"arguments\":{{}}}}");
    let (provider, _) = ScriptedProvider::repeating(response);
    let mut builder = JarvisCore::builder().with_tool_timeout(timeout);
    builder
        .register_model(
            model_spec("scripted", ModelRole::Core, 1024),
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    let mut core = builder.build().unwrap();
    core.tools_mut().register(Box::new(tool)).unwrap();
    core.tools_mut().policy_mut().allow_tool(name);
    core
}

fn slow_tool(
    name: &str,
    ignore_cancellation: bool,
) -> (SlowTool, Arc<AtomicBool>, Arc<AtomicBool>) {
    let observed = Arc::new(AtomicBool::new(false));
    let verified = Arc::new(AtomicBool::new(false));
    (
        SlowTool {
            name: name.to_string(),
            ignore_cancellation,
            observed_cancellation: Arc::clone(&observed),
            verified: Arc::clone(&verified),
        },
        observed,
        verified,
    )
}

#[test]
fn model_definitions_exclude_disabled_tools_but_availability_explains_them() {
    let (provider, handle) =
        ScriptedProvider::repeating("{\"type\":\"noop\",\"text\":\"No action\"}".to_string());
    let mut builder = JarvisCore::builder();
    builder
        .register_model(
            model_spec("scripted", ModelRole::Core, 1024),
            Box::new(provider),
        )
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    let mut core = builder.build().unwrap();
    let availability = core.tool_availability();
    let write = availability
        .iter()
        .find(|tool| tool.definition.name == "create_folder")
        .unwrap();
    assert!(!write.available);
    assert!(write.unavailable_reason.is_some());
    let launch = availability
        .iter()
        .find(|tool| tool.definition.name == "open_path")
        .unwrap();
    assert!(!launch.available);

    core.handle_text("please advise", &CancelToken::new())
        .unwrap();
    let request = handle.last_request().unwrap();
    assert!(!request
        .tools
        .iter()
        .any(|tool| tool.name == "create_folder"));
    assert!(!request.tools.iter().any(|tool| tool.name == "open_path"));
    assert!(request.tools.iter().any(|tool| tool.name == "search"));

    core.tools_mut().policy_mut().set_write_enabled(true);
    core.tools_mut().policy_mut().set_launch_enabled(true);
    assert!(core
        .tool_availability()
        .iter()
        .filter(|tool| matches!(tool.definition.name.as_str(), "create_folder" | "open_path"))
        .all(|tool| tool.available));
}

#[test]
fn cooperative_tool_stops_at_timeout() {
    let (tool, observed, verified) = slow_tool("slow_cooperative", false);
    let mut core = core_with_tool(tool, Duration::from_millis(10));
    let started = Instant::now();
    let error = core
        .handle_text("please advise", &CancelToken::new())
        .unwrap_err();
    assert!(matches!(error, CoreError::Timeout(_)));
    assert!(started.elapsed() < Duration::from_millis(150));
    assert!(observed.load(Ordering::SeqCst));
    assert!(!verified.load(Ordering::SeqCst));
}

#[test]
fn ignored_cancellation_returns_uncertain_timeout_after_verification() {
    let (tool, _, verified) = slow_tool("slow_ignore", true);
    let mut core = core_with_tool(tool, Duration::from_millis(5));
    let error = core
        .handle_text("please advise", &CancelToken::new())
        .unwrap_err();
    assert!(matches!(error, CoreError::Timeout(_)));
    assert!(error.to_string().contains("may have committed"));
    assert!(verified.load(Ordering::SeqCst));
}

#[test]
fn parent_cancellation_remains_distinct_from_timeout() {
    let (tool, observed, _) = slow_tool("slow_parent", false);
    let mut core = core_with_tool(tool, Duration::from_secs(1));
    let cancel = CancelSource::new();
    let token = cancel.token();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(10));
        cancel.cancel();
    });
    let error = core.handle_text("please advise", &token).unwrap_err();
    canceller.join().unwrap();
    assert_eq!(error, CoreError::Cancelled);
    assert!(observed.load(Ordering::SeqCst));
}
