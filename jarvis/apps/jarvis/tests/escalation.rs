mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{budget, model_spec, policy, TestDir};
use jarvis_core::{
    audit::AuditEventKind,
    model::{
        mock::{ScriptedProvider, ScriptedProviderHandle},
        parse_model_intent,
    },
    CancelToken, CoreError, EscalationPolicy, ForegroundClass, JarvisBuilder, JarvisCore,
    MemoryStore, ModelProvider, ModelRequest, ModelRole, ModelSpec, ResourcePolicy, ResourceSample,
    ResourceUsage, Result, RouteSource, TurnStatus,
};

fn escalation() -> String {
    "{\"type\":\"escalate\",\"task\":\"Analyse the difficult request\",\"reason\":\"complex_reasoning\"}".to_string()
}

fn response(text: &str) -> String {
    format!("{{\"type\":\"response\",\"text\":\"{text}\"}}")
}

fn create_folder_call(target: &std::path::Path) -> String {
    serde_json::json!({
        "type": "tool_call",
        "tool": "create_folder",
        "arguments": {"path": target.display().to_string()}
    })
    .to_string()
}

fn model_builder(
    primary: ScriptedProvider,
    specialist: ScriptedProvider,
) -> (
    JarvisBuilder,
    ScriptedProviderHandle,
    ScriptedProviderHandle,
) {
    model_builder_with_sizes(primary, specialist, 1024, 1024)
}

fn model_builder_with_sizes(
    primary: ScriptedProvider,
    specialist: ScriptedProvider,
    primary_bytes: u64,
    specialist_bytes: u64,
) -> (
    JarvisBuilder,
    ScriptedProviderHandle,
    ScriptedProviderHandle,
) {
    let primary_handle = primary.handle();
    let specialist_handle = specialist.handle();
    let mut builder = JarvisCore::builder()
        .with_model_reload_cooldown(Duration::ZERO)
        .with_escalation_policy(EscalationPolicy {
            cooldown: Duration::ZERO,
            ..EscalationPolicy::default()
        });
    builder
        .register_model(
            model_spec("primary", ModelRole::Core, primary_bytes),
            Box::new(primary),
        )
        .unwrap();
    builder
        .register_model(
            model_spec("specialist", ModelRole::Specialist, specialist_bytes),
            Box::new(specialist),
        )
        .unwrap();
    builder.set_core_model("primary").unwrap();
    builder.set_specialist_model("specialist").unwrap();
    (builder, primary_handle, specialist_handle)
}

fn repeating_pair(
    primary: &str,
    specialist: &str,
) -> (
    JarvisBuilder,
    ScriptedProviderHandle,
    ScriptedProviderHandle,
) {
    let (primary, primary_handle) = ScriptedProvider::repeating(primary.to_string());
    let (specialist, specialist_handle) = ScriptedProvider::repeating(specialist.to_string());
    let (builder, _, _) = model_builder(primary, specialist);
    (builder, primary_handle, specialist_handle)
}

#[test]
fn specialist_runs_once_and_primary_handles_the_next_turn() {
    let (primary, primary_handle) =
        ScriptedProvider::from_results(vec![Ok(escalation()), Ok(response("primary again"))]);
    let (specialist, specialist_handle) =
        ScriptedProvider::repeating(response("specialist answer"));
    let (builder, _, _) = model_builder(primary, specialist);
    let mut core = builder.build().unwrap();

    let escalated = core
        .handle_text("please advise on a difficult topic", &CancelToken::new())
        .unwrap();
    assert_eq!(escalated.route, RouteSource::Specialist);
    assert_eq!(escalated.response, "specialist answer");
    assert!(primary_handle.is_loaded());
    assert!(!specialist_handle.is_loaded());
    assert_eq!(specialist_handle.unload_count(), 1);
    assert_eq!(core.status().loaded_models, vec!["primary"]);
    assert_eq!(
        core.status().specialist_model.as_deref(),
        Some("specialist")
    );

    let primary_turn = core
        .handle_text("please advise on another topic", &CancelToken::new())
        .unwrap();
    assert_eq!(primary_turn.route, RouteSource::Model);
    assert_eq!(primary_turn.response, "primary again");
    assert_eq!(primary_handle.complete_count(), 2);
    assert_eq!(primary_handle.load_count(), 1);
    assert_eq!(core.models().load_count("primary"), 1);
    assert_eq!(specialist_handle.complete_count(), 1);
    assert_eq!(specialist_handle.load_count(), 1);
}

#[test]
fn handoff_is_bounded_and_does_not_copy_persistent_memory() {
    let root = TestDir::new("escalation-context");
    let (primary, primary_handle) =
        ScriptedProvider::from_results(vec![Ok(response("initial answer")), Ok(escalation())]);
    let (specialist, specialist_handle) =
        ScriptedProvider::repeating(response("specialist answer"));
    let (builder, _, _) = model_builder(primary, specialist);
    let mut core = builder
        .with_escalation_policy(EscalationPolicy {
            max_handoff_context_bytes: 20,
            cooldown: Duration::ZERO,
            unload_after_turn: true,
        })
        .with_memory_store(MemoryStore::open(root.path().join("memory.json")).unwrap())
        .build()
        .unwrap();
    let pending = core
        .remember("private-memory-marker", &CancelToken::new())
        .unwrap();
    core.confirm(pending.id(), &CancelToken::new()).unwrap();
    core.handle_text("please advise on alpha", &CancelToken::new())
        .unwrap();
    core.handle_text("please advise on beta", &CancelToken::new())
        .unwrap();

    let primary_request = primary_handle.last_request().unwrap();
    assert!(primary_request
        .system_prompt
        .contains("private-memory-marker"));
    let handoff = specialist_handle.last_request().unwrap();
    assert_eq!(handoff.context.len(), 1);
    assert_eq!(handoff.context[0].text, "initial answer");
    assert!(
        handoff
            .context
            .iter()
            .map(|message| message.text.len())
            .sum::<usize>()
            <= 20
    );
    assert!(handoff.input.contains("please advise on beta"));
    assert!(handoff.input.contains("Analyse the difficult request"));
    assert!(!handoff.allow_escalation);
    assert!(!handoff.system_prompt.contains("private-memory-marker"));
    assert!(handoff.system_prompt.contains("on-demand specialist"));
}

#[test]
fn specialist_sensitive_tool_still_requires_local_confirmation() {
    let root = TestDir::new("escalation-confirmation");
    let target = root.path().join("specialist-folder");
    let tool_call = create_folder_call(&target);
    let (builder, primary_handle, specialist_handle) = repeating_pair(&escalation(), &tool_call);
    let mut core = builder
        .with_policy(policy(root.path(), true, false))
        .build()
        .unwrap();

    let pending = core
        .handle_text("please create that folder", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(!target.exists());
    assert!(!specialist_handle.is_loaded());
    assert_eq!(specialist_handle.unload_count(), 1);
    let id = pending.pending.unwrap().id().to_string();
    let confirmed = core.confirm(&id, &CancelToken::new()).unwrap();
    assert_eq!(confirmed.status, TurnStatus::Completed);
    assert!(target.is_dir());
    assert_eq!(primary_handle.complete_count(), 1);
    assert_eq!(specialist_handle.complete_count(), 1);
}

#[test]
fn specialist_tool_policy_failure_is_not_retried_with_primary() {
    let tool_call =
        "{\"type\":\"tool_call\",\"tool\":\"shell\",\"arguments\":{\"command\":\"calc\"}}";
    let (builder, primary_handle, specialist_handle) = repeating_pair(&escalation(), tool_call);
    let mut core = builder.build().unwrap();
    assert!(matches!(
        core.handle_text("please run this", &CancelToken::new()),
        Err(CoreError::ToolNotFound(_))
    ));
    assert_eq!(primary_handle.complete_count(), 1);
    assert_eq!(specialist_handle.complete_count(), 1);
    assert_eq!(specialist_handle.unload_count(), 1);
}

struct FailingLoad {
    loads: Arc<Mutex<usize>>,
}

impl ModelProvider for FailingLoad {
    fn load(&mut self, _spec: &ModelSpec, _cancel: &CancelToken) -> Result<()> {
        *self.loads.lock().unwrap() += 1;
        Err(CoreError::ModelUnavailable(
            "injected load failure".to_string(),
        ))
    }

    fn unload(&mut self, _cancel: &CancelToken) -> Result<()> {
        Ok(())
    }

    fn complete(&mut self, _request: &ModelRequest, _cancel: &CancelToken) -> Result<String> {
        Err(CoreError::Internal("not loaded".to_string()))
    }

    fn usage(&self) -> ResourceUsage {
        ResourceUsage::default()
    }

    fn is_loaded(&self) -> bool {
        false
    }
}

#[test]
fn specialist_load_failure_falls_back_to_primary_with_escalation_disabled() {
    let (primary, primary_handle) =
        ScriptedProvider::from_results(vec![Ok(escalation()), Ok(response("primary fallback"))]);
    let loads = Arc::new(Mutex::new(0));
    let mut builder = JarvisCore::builder()
        .with_model_reload_cooldown(Duration::ZERO)
        .with_escalation_policy(EscalationPolicy {
            cooldown: Duration::ZERO,
            ..EscalationPolicy::default()
        });
    builder
        .register_model(
            model_spec("primary", ModelRole::Core, 1024),
            Box::new(primary),
        )
        .unwrap();
    builder
        .register_model(
            model_spec("specialist", ModelRole::Specialist, 1024),
            Box::new(FailingLoad {
                loads: Arc::clone(&loads),
            }),
        )
        .unwrap();
    builder.set_core_model("primary").unwrap();
    builder.set_specialist_model("specialist").unwrap();
    let mut core = builder.build().unwrap();

    let turn = core
        .handle_text("please advise on a difficult topic", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.route, RouteSource::Model);
    assert_eq!(turn.response, "primary fallback");
    assert!(turn.notice.unwrap().contains("model_unavailable"));
    assert_eq!(*loads.lock().unwrap(), 1);
    assert_eq!(primary_handle.complete_count(), 2);
    let fallback = primary_handle.last_request().unwrap();
    assert!(!fallback.allow_escalation);
    assert!(fallback.system_prompt.contains("escalation is forbidden"));
}

#[test]
fn specialist_inference_failure_cleans_up_then_falls_back() {
    let (primary, primary_handle) =
        ScriptedProvider::from_results(vec![Ok(escalation()), Ok(response("primary fallback"))]);
    let (specialist, specialist_handle) = ScriptedProvider::from_results(vec![Err(
        CoreError::ModelUnavailable("injected inference failure".to_string()),
    )]);
    let (builder, _, _) = model_builder(primary, specialist);
    let mut core = builder.build().unwrap();
    let turn = core
        .handle_text("please advise on a difficult topic", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.response, "primary fallback");
    assert_eq!(primary_handle.complete_count(), 2);
    assert_eq!(specialist_handle.complete_count(), 1);
    assert_eq!(specialist_handle.unload_count(), 1);
    assert!(!specialist_handle.is_loaded());
}

#[test]
fn resource_limit_refuses_specialist_load_and_preserves_primary_fallback() {
    let (primary, primary_handle) = ScriptedProvider::from_results(vec![
        Ok(escalation()),
        Ok(response("primary within budget")),
    ]);
    let (specialist, specialist_handle) =
        ScriptedProvider::repeating(response("specialist answer"));
    let (builder, _, _) = model_builder_with_sizes(primary, specialist, 1024, 20 * 1024 * 1024);
    let mut core = builder
        .with_resource_policy(ResourcePolicy {
            normal: budget(10 * 1024 * 1024),
            gaming: budget(10 * 1024 * 1024),
            ..ResourcePolicy::default()
        })
        .build()
        .unwrap();

    let turn = core
        .handle_text("please advise on a difficult topic", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.response, "primary within budget");
    assert!(turn.notice.unwrap().contains("resource_exceeded"));
    assert_eq!(specialist_handle.load_count(), 0);
    assert_eq!(primary_handle.complete_count(), 2);
}

#[test]
fn gaming_mode_rejects_specialist_and_uses_primary() {
    let (primary, primary_handle) = ScriptedProvider::from_results(vec![
        Ok(escalation()),
        Ok(response("primary gaming fallback")),
    ]);
    let (specialist, specialist_handle) =
        ScriptedProvider::repeating(response("specialist answer"));
    let (builder, _, _) = model_builder(primary, specialist);
    let mut core = builder.build().unwrap();
    let sample = ResourceSample {
        available_memory_bytes: 8 * 1024 * 1024 * 1024,
        memory_pressure: false,
        foreground: ForegroundClass::Gaming,
    };
    core.observe_resource(sample, &CancelToken::new()).unwrap();
    core.observe_resource(sample, &CancelToken::new()).unwrap();

    let turn = core
        .handle_text("please advise on a difficult topic", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.response, "primary gaming fallback");
    assert!(turn.notice.unwrap().contains("model_unavailable"));
    assert_eq!(specialist_handle.load_count(), 0);
    assert_eq!(primary_handle.complete_count(), 2);
}

#[test]
fn cooldown_prevents_repeated_escalation_and_primary_retry_loops() {
    let (primary, primary_handle) = ScriptedProvider::repeating(escalation());
    let (specialist, specialist_handle) =
        ScriptedProvider::repeating(response("specialist answer"));
    let (builder, _, _) = model_builder(primary, specialist);
    let mut core = builder
        .with_escalation_policy(EscalationPolicy {
            cooldown: Duration::from_secs(30),
            ..EscalationPolicy::default()
        })
        .build()
        .unwrap();
    core.handle_text("please advise on one topic", &CancelToken::new())
        .unwrap();
    for input in ["please advise on two", "please advise on three"] {
        let turn = core.handle_text(input, &CancelToken::new()).unwrap();
        assert_eq!(turn.status, TurnStatus::NoAction);
        assert!(turn.response.contains("cooldown"));
    }
    assert_eq!(primary_handle.complete_count(), 3);
    assert_eq!(specialist_handle.complete_count(), 1);
    assert_eq!(specialist_handle.load_count(), 1);
}

#[test]
fn specialist_cannot_escalate_again() {
    let (builder, primary_handle, specialist_handle) = repeating_pair(&escalation(), &escalation());
    let mut core = builder.build().unwrap();
    assert!(matches!(
        core.handle_text("please advise on a difficult topic", &CancelToken::new()),
        Err(CoreError::InvalidModelOutput(_))
    ));
    assert_eq!(primary_handle.complete_count(), 1);
    assert_eq!(specialist_handle.complete_count(), 1);
    assert_eq!(specialist_handle.unload_count(), 1);
}

struct CancellingSpecialist {
    loaded: bool,
    unloads: Arc<Mutex<usize>>,
}

impl ModelProvider for CancellingSpecialist {
    fn load(&mut self, _spec: &ModelSpec, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        self.loaded = true;
        Ok(())
    }

    fn unload(&mut self, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        self.loaded = false;
        *self.unloads.lock().unwrap() += 1;
        Ok(())
    }

    fn complete(&mut self, _request: &ModelRequest, cancel: &CancelToken) -> Result<String> {
        cancel.cancel();
        Err(CoreError::Cancelled)
    }

    fn usage(&self) -> ResourceUsage {
        ResourceUsage::default()
    }

    fn is_loaded(&self) -> bool {
        self.loaded
    }
}

#[test]
fn cancellation_cleans_up_with_fresh_token_and_does_not_fall_back() {
    let (primary, primary_handle) = ScriptedProvider::repeating(escalation());
    let unloads = Arc::new(Mutex::new(0));
    let mut builder = JarvisCore::builder()
        .with_model_reload_cooldown(Duration::ZERO)
        .with_escalation_policy(EscalationPolicy {
            cooldown: Duration::ZERO,
            ..EscalationPolicy::default()
        });
    builder
        .register_model(
            model_spec("primary", ModelRole::Core, 1024),
            Box::new(primary),
        )
        .unwrap();
    builder
        .register_model(
            model_spec("specialist", ModelRole::Specialist, 1024),
            Box::new(CancellingSpecialist {
                loaded: false,
                unloads: Arc::clone(&unloads),
            }),
        )
        .unwrap();
    builder.set_core_model("primary").unwrap();
    builder.set_specialist_model("specialist").unwrap();
    let mut core = builder.build().unwrap();

    assert!(matches!(
        core.handle_text("please advise on a difficult topic", &CancelToken::new()),
        Err(CoreError::Cancelled)
    ));
    assert_eq!(*unloads.lock().unwrap(), 1);
    assert_eq!(primary_handle.complete_count(), 1);
    assert!(primary_handle.is_loaded());
    assert_eq!(
        core.audit()
            .events()
            .iter()
            .filter(|event| {
                event.kind == AuditEventKind::ModelFailure
                    && event.tool.as_deref() == Some("primary")
            })
            .count(),
        0
    );
}

struct FailingCleanupSpecialist {
    loaded: bool,
    cleanup_pending: bool,
    intent: String,
}

impl ModelProvider for FailingCleanupSpecialist {
    fn load(&mut self, _spec: &ModelSpec, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        self.loaded = true;
        self.cleanup_pending = false;
        Ok(())
    }

    fn unload(&mut self, _cancel: &CancelToken) -> Result<()> {
        self.loaded = false;
        self.cleanup_pending = true;
        Err(CoreError::Internal(
            "injected specialist cleanup failure".to_string(),
        ))
    }

    fn complete(&mut self, _request: &ModelRequest, cancel: &CancelToken) -> Result<String> {
        cancel.check()?;
        Ok(self.intent.clone())
    }

    fn usage(&self) -> ResourceUsage {
        if self.cleanup_pending {
            ResourceUsage::unavailable()
        } else {
            ResourceUsage::default()
        }
    }

    fn is_loaded(&self) -> bool {
        self.loaded
    }

    fn needs_cleanup(&self) -> bool {
        self.cleanup_pending
    }
}

#[test]
fn specialist_cleanup_failure_blocks_tool_dispatch_and_fallback() {
    let root = TestDir::new("escalation-cleanup-failure");
    let target = root.path().join("must-not-exist");
    let intent = create_folder_call(&target);
    let (primary, primary_handle) = ScriptedProvider::repeating(escalation());
    let mut builder = JarvisCore::builder()
        .with_model_reload_cooldown(Duration::ZERO)
        .with_escalation_policy(EscalationPolicy {
            cooldown: Duration::ZERO,
            ..EscalationPolicy::default()
        });
    builder
        .register_model(
            model_spec("primary", ModelRole::Core, 1024),
            Box::new(primary),
        )
        .unwrap();
    builder
        .register_model(
            model_spec("specialist", ModelRole::Specialist, 1024),
            Box::new(FailingCleanupSpecialist {
                loaded: false,
                cleanup_pending: false,
                intent,
            }),
        )
        .unwrap();
    builder.set_core_model("primary").unwrap();
    builder.set_specialist_model("specialist").unwrap();
    let mut core = builder
        .with_policy(policy(root.path(), true, false))
        .build()
        .unwrap();

    let error = core
        .handle_text("please create that folder", &CancelToken::new())
        .unwrap_err();
    assert!(matches!(error, CoreError::Internal(_)));
    assert!(error
        .to_string()
        .contains("cleanup failed before tool dispatch"));
    assert!(!target.exists());
    assert_eq!(primary_handle.complete_count(), 1);
    assert_eq!(core.status().cleanup_pending_models, vec!["specialist"]);
}

#[test]
fn scripted_tool_calls_escape_windows_paths() {
    let windows_path = r"C:\Temp\specialist-folder";
    let raw = create_folder_call(std::path::Path::new(windows_path));
    assert!(raw.contains(r"C:\\Temp\\specialist-folder"));
    let intent = parse_model_intent(&raw).expect("Windows path must remain valid JSON");
    let jarvis_core::ModelIntent::ToolCall(call) = intent else {
        panic!("expected a tool call");
    };
    assert_eq!(call.arguments["path"], windows_path);
}

#[test]
fn escalation_intent_parser_rejects_unknown_reasons_and_extra_fields() {
    assert!(parse_model_intent(&escalation()).is_ok());
    for raw in [
        "{\"type\":\"escalate\",\"task\":\"task\",\"reason\":\"unknown\"}",
        "{\"type\":\"escalate\",\"task\":\"task\",\"reason\":\"low_confidence\",\"model\":\"any\"}",
        "{\"type\":\"escalate\",\"task\":\"\",\"reason\":\"low_confidence\"}",
    ] {
        assert!(parse_model_intent(raw).is_err(), "accepted {raw}");
    }
}

#[test]
fn registry_rejects_role_swapping_and_specialist_without_primary() {
    let (primary, _) = ScriptedProvider::repeating(response("primary"));
    let (specialist, _) = ScriptedProvider::repeating(response("specialist"));
    let mut builder = JarvisCore::builder();
    builder
        .register_model(
            model_spec("primary", ModelRole::Core, 1024),
            Box::new(primary),
        )
        .unwrap();
    builder
        .register_model(
            model_spec("specialist", ModelRole::Specialist, 1024),
            Box::new(specialist),
        )
        .unwrap();
    assert!(builder.set_core_model("specialist").is_err());
    assert!(builder.set_specialist_model("primary").is_err());
    builder.set_specialist_model("specialist").unwrap();
    assert!(builder.build().is_err());
}
