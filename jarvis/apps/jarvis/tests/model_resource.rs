mod common;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use common::{budget, model_request, model_spec, policy, TestDir};
use jarvis_core::{
    adapters::{
        mock::{MockMonitorPort, MockSearchPort, RecordingLauncher},
        SearchResult,
    },
    model::{mock::{ScriptedProvider, ScriptedProviderHandle}, parse_model_intent},
    tools::ToolAdapters,
    CancelToken, CoreError, ForegroundClass, JarvisCore, ModelManager, ModelRole, PermissionPolicy,
    ResourceBudget, ResourceGovernor, ResourcePolicy, ResourceSample, ResourceState, ResourceUsage,
    RouteSource, TurnStatus, ModelProvider,
};

fn adapters() -> (ToolAdapters, Arc<std::sync::Mutex<Vec<String>>>) {
    let search = MockSearchPort::new(vec![SearchResult {
        id: "synthetic:report".to_string(),
        title: "Synthetic report".to_string(),
        subtitle: "Fixture".to_string(),
        path: None,
        synthetic: true,
    }]);
    let calls = search.calls();
    let adapters = ToolAdapters::new(
        Arc::new(search),
        Arc::new(MockMonitorPort),
        Arc::new(RecordingLauncher::default()),
    );
    (adapters, calls)
}

fn modeled_core(
    response: &str,
    adapters: ToolAdapters,
    policy: PermissionPolicy,
) -> (JarvisCore, ScriptedProviderHandle) {
    let (provider, handle) = ScriptedProvider::repeating(response.to_string());
    let mut builder = JarvisCore::builder()
        .with_adapters(adapters)
        .with_policy(policy);
    builder
        .register_model(model_spec("scripted", ModelRole::Core, 1024), Box::new(provider))
        .unwrap();
    builder.set_core_model("scripted").unwrap();
    (builder.build().unwrap(), handle)
}

#[test]
fn model_tool_call_uses_the_same_validator_and_executor() {
    let (adapters, calls) = adapters();
    let response = "{\"type\":\"tool_call\",\"tool\":\"search\",\"arguments\":{\"query\":\"report\",\"limit\":2}}";
    let (mut core, handle) = modeled_core(response, adapters, PermissionPolicy::default());
    let turn = core
        .handle_text("please locate the report", &CancelToken::new())
        .unwrap();
    assert_eq!(turn.route, RouteSource::Model);
    assert_eq!(turn.execution.unwrap().tool, "search");
    assert_eq!(*calls.lock().unwrap(), vec!["report"]);
    let request = handle.last_request().unwrap();
    assert!(request.system_prompt.contains("Never request shell execution"));
    assert!(request.tools.iter().any(|tool| tool.name == "file_metadata"));
    assert!(!request.tools.iter().any(|tool| tool.name == "shell"));
}

#[test]
fn unknown_model_tool_is_rejected() {
    let (adapters, calls) = adapters();
    let response = "{\"type\":\"tool_call\",\"tool\":\"shell\",\"arguments\":{\"command\":\"calc\"}}";
    let (mut core, _) = modeled_core(response, adapters, PermissionPolicy::default());
    assert!(matches!(
        core.handle_text("please run this", &CancelToken::new()),
        Err(CoreError::ToolNotFound(_))
    ));
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn invalid_model_arguments_never_reach_the_adapter() {
    let (adapters, calls) = adapters();
    let response = "{\"type\":\"tool_call\",\"tool\":\"search\",\"arguments\":{\"query\":\"report\",\"limit\":0}}";
    let (mut core, _) = modeled_core(response, adapters, PermissionPolicy::default());
    assert!(matches!(
        core.handle_text("please locate this", &CancelToken::new()),
        Err(CoreError::InvalidArguments(_))
    ));
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn model_cannot_approve_its_own_sensitive_action() {
    let root = TestDir::new("model-approval");
    let target = root.path().join("new-folder");
    let response = serde_json::json!({
        "type": "tool_call",
        "tool": "create_folder",
        "arguments": {"path": &target}
    })
    .to_string();
    let (adapters, _) = adapters();
    let (mut core, handle) = modeled_core(&response, adapters, policy(root.path(), true, false));
    let pending = core
        .handle_text("please make that folder", &CancelToken::new())
        .unwrap();
    assert_eq!(pending.status, TurnStatus::ConfirmationRequired);
    assert!(matches!(
        core.handle_text("yes approve it", &CancelToken::new()),
        Err(CoreError::ConfirmationPending)
    ));
    assert_eq!(handle.complete_count(), 1);
    assert!(!target.exists());
}

#[test]
fn model_json_parser_rejects_extra_fields_and_invalid_containers() {
    for raw in [
        "{\"type\":\"response\",\"text\":\"hello\",\"tool\":\"shell\"}",
        "{\"type\":\"tool_call\",\"tool\":\"search\",\"arguments\":[]}",
        "{\"type\":\"unknown\",\"text\":\"hello\"}",
        "[]",
    ] {
        assert!(parse_model_intent(raw).is_err(), "accepted {raw}");
    }
    let oversized = format!("{{\"type\":\"response\",\"text\":\"{}\"}}", "x".repeat(17 * 1024));
    assert!(parse_model_intent(&oversized).is_err());
}

#[test]
fn resource_governor_uses_hysteresis_pressure_and_recovery_cooldown() {
    let policy = ResourcePolicy::default();
    let mut governor = ResourceGovernor::new(policy.clone());
    let now = Instant::now();
    let gaming = ResourceSample {
        available_memory_bytes: 8 * 1024 * 1024 * 1024,
        memory_pressure: false,
        foreground: ForegroundClass::Gaming,
    };
    assert_eq!(governor.observe(gaming, now), ResourceState::Normal);
    assert_eq!(
        governor.observe(gaming, now + Duration::from_millis(10)),
        ResourceState::Gaming
    );
    let pressure = ResourceSample {
        available_memory_bytes: 0,
        memory_pressure: true,
        foreground: ForegroundClass::Normal,
    };
    assert_eq!(
        governor.observe(pressure, now + Duration::from_millis(20)),
        ResourceState::Pressure
    );
    let normal = ResourceSample {
        available_memory_bytes: 8 * 1024 * 1024 * 1024,
        memory_pressure: false,
        foreground: ForegroundClass::Normal,
    };
    for offset in 30..33 {
        assert_eq!(
            governor.observe(normal, now + Duration::from_millis(offset)),
            ResourceState::Pressure
        );
    }
    assert_eq!(
        governor.observe(normal, now + Duration::from_secs(31)),
        ResourceState::Normal
    );
}

#[test]
fn gaming_evicts_specialists_before_core_and_pressure_evicts_all() {
    let mut manager = ModelManager::default();
    let (core_provider, core_handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"core\"}".to_string(),
    );
    let (specialist_provider, specialist_handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"specialist\"}".to_string(),
    );
    manager
        .register(model_spec("core", ModelRole::Core, 1024), Box::new(core_provider))
        .unwrap();
    manager
        .register(
            model_spec("specialist", ModelRole::Specialist, 1024),
            Box::new(specialist_provider),
        )
        .unwrap();
    let cancel = CancelToken::new();
    let now = Instant::now();
    manager
        .complete(
            "core",
            &model_request("core"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            now,
            &cancel,
        )
        .unwrap();
    manager
        .complete(
            "specialist",
            &model_request("specialist"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            now,
            &cancel,
        )
        .unwrap();
    let unloaded = manager
        .synchronize(ResourceState::Gaming, budget(10 * 1024 * 1024), &cancel)
        .unwrap();
    assert_eq!(unloaded, vec!["specialist"]);
    assert_eq!(core_handle.unload_count(), 0);
    assert_eq!(specialist_handle.unload_count(), 1);
    let unloaded = manager
        .synchronize(ResourceState::Pressure, zero_budget(), &cancel)
        .unwrap();
    assert_eq!(unloaded, vec!["core"]);
    assert_eq!(core_handle.unload_count(), 1);
}

#[test]
fn primary_residency_reuses_one_load_until_pressure_eviction() {
    let mut manager = ModelManager::default();
    let (provider, handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"resident\"}".to_string(),
    );
    manager
        .register(model_spec("core", ModelRole::Core, 1024), Box::new(provider))
        .unwrap();
    let cancel = CancelToken::new();
    let now = Instant::now();
    for input in ["first", "second"] {
        manager
            .complete(
                "core",
                &model_request(input),
                ResourceState::Normal,
                budget(10 * 1024 * 1024),
                now,
                &cancel,
            )
            .unwrap();
    }
    assert_eq!(handle.load_count(), 1);
    assert_eq!(manager.load_count("core"), 1);
    assert!(manager.load_duration("core").is_some());
    assert_eq!(manager.loaded_models(), vec!["core"]);

    let unloaded = manager
        .synchronize(ResourceState::Gaming, budget(10 * 1024 * 1024), &cancel)
        .unwrap();
    assert!(unloaded.is_empty());
    assert!(handle.is_loaded());

    let unloaded = manager
        .synchronize(ResourceState::Pressure, zero_budget(), &cancel)
        .unwrap();
    assert_eq!(unloaded, vec!["core"]);
    assert_eq!(handle.unload_count(), 1);
    assert!(!handle.is_loaded());
}

#[test]
fn reported_usage_above_budget_is_unloaded() {
    let mut manager = ModelManager::default();
    let (provider, handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"noop\"}".to_string(),
    );
    manager
        .register(
            model_spec("large", ModelRole::Core, 1024),
            Box::new(provider.with_usage(ResourceUsage {
                private_resident_bytes: Some(20 * 1024 * 1024),
                ..ResourceUsage::default()
            })),
        )
        .unwrap();
    let error = manager
        .complete(
            "large",
            &model_request("large"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            Instant::now(),
            &CancelToken::new(),
        )
        .unwrap_err();
    assert!(matches!(error, CoreError::ResourceExceeded(_)));
    assert!(!handle.is_loaded());
    assert_eq!(handle.unload_count(), 1);
}

#[test]
fn incomplete_usage_is_not_treated_as_zero() {
    let mut manager = ModelManager::default();
    let (provider, handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"noop\"}".to_string(),
    );
    manager
        .register(
            model_spec("unknown-usage", ModelRole::Core, 1024),
            Box::new(provider.with_usage(ResourceUsage {
                resident_bytes: None,
                ..ResourceUsage::default()
            })),
        )
        .unwrap();
    let error = manager
        .complete(
            "unknown-usage",
            &model_request("unknown-usage"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            Instant::now(),
            &CancelToken::new(),
        )
        .unwrap_err();
    assert!(matches!(error, CoreError::ResourceExceeded(_)));
    assert!(error.to_string().contains("total resident memory"));
    assert!(!handle.is_loaded());
    assert_eq!(handle.unload_count(), 1);
}

struct IncompleteOnComplete {
    loaded: bool,
    usage: ResourceUsage,
    unloads: Arc<std::sync::Mutex<usize>>,
}

impl ModelProvider for IncompleteOnComplete {
    fn load(&mut self, _spec: &jarvis_core::ModelSpec, cancel: &CancelToken) -> jarvis_core::Result<()> {
        cancel.check()?;
        self.loaded = true;
        Ok(())
    }

    fn unload(&mut self, _cancel: &CancelToken) -> jarvis_core::Result<()> {
        self.loaded = false;
        *self.unloads.lock().expect("unload count") += 1;
        Ok(())
    }

    fn complete(
        &mut self,
        _request: &jarvis_core::ModelRequest,
        _cancel: &CancelToken,
    ) -> jarvis_core::Result<String> {
        self.usage.resident_bytes = None;
        Err(CoreError::ModelUnavailable("memory sample failed".to_string()))
    }

    fn usage(&self) -> ResourceUsage {
        self.usage
    }

    fn is_loaded(&self) -> bool {
        self.loaded
    }
}

#[test]
fn telemetry_failure_after_inference_evicts_immediately() {
    let mut manager = ModelManager::default();
    let unloads = Arc::new(std::sync::Mutex::new(0));
    manager
        .register(
            model_spec("failing-telemetry", ModelRole::Core, 1024),
            Box::new(IncompleteOnComplete {
                loaded: false,
                usage: ResourceUsage::default(),
                unloads: Arc::clone(&unloads),
            }),
        )
        .unwrap();
    let error = manager
        .complete(
            "failing-telemetry",
            &model_request("failing-telemetry"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            Instant::now(),
            &CancelToken::new(),
        )
        .unwrap_err();
    assert!(matches!(error, CoreError::ModelUnavailable(_)));
    assert_eq!(*unloads.lock().expect("unload count"), 1);
    assert!(manager.loaded_models().is_empty());
}

#[test]
fn over_budget_eviction_removes_specialists_before_core() {
    let mut manager = ModelManager::default();
    let (core_provider, core_handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"core\"}".to_string(),
    );
    let (specialist_provider, specialist_handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"specialist\"}".to_string(),
    );
    manager
        .register(model_spec("core", ModelRole::Core, 1024), Box::new(core_provider))
        .unwrap();
    manager
        .register(
            model_spec("specialist", ModelRole::Specialist, 1024),
            Box::new(specialist_provider),
        )
        .unwrap();
    let cancel = CancelToken::new();
    let now = Instant::now();
    for id in ["core", "specialist"] {
        manager
            .complete(
                id,
                &model_request(id),
                ResourceState::Normal,
                budget(10 * 1024 * 1024),
                now,
                &cancel,
            )
            .unwrap();
    }
    specialist_handle.set_usage(ResourceUsage {
        private_resident_bytes: Some(20 * 1024 * 1024),
        ..ResourceUsage::default()
    });
    assert!(matches!(
        manager.complete(
            "core",
            &model_request("core"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            now,
            &cancel
        ),
        Err(CoreError::ResourceExceeded(_))
    ));
    assert!(!specialist_handle.is_loaded());
    assert!(core_handle.is_loaded());
}

#[test]
fn custom_budget_is_checked_before_loading() {
    let mut manager = ModelManager::default();
    let (provider, handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"noop\"}".to_string(),
    );
    manager
        .register(
            model_spec("large", ModelRole::Core, 20 * 1024 * 1024),
            Box::new(provider),
        )
        .unwrap();
    assert!(matches!(
        manager.complete(
            "large",
            &model_request("large"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            Instant::now(),
            &CancelToken::new()
        ),
        Err(CoreError::ResourceExceeded(_))
    ));
    assert_eq!(handle.load_count(), 0);
}

#[test]
fn reload_cooldown_prevents_load_storms() {
    let mut manager = ModelManager::default().with_reload_cooldown(Duration::from_secs(30));
    let (provider, handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"noop\"}".to_string(),
    );
    manager
        .register(model_spec("core", ModelRole::Core, 1024), Box::new(provider))
        .unwrap();
    let cancel = CancelToken::new();
    let now = Instant::now();
    manager
        .complete(
            "core",
            &model_request("core"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            now,
            &cancel,
        )
        .unwrap();
    manager.unload("core", &cancel).unwrap();
    assert!(matches!(
        manager.complete(
            "core",
            &model_request("core"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            now + Duration::from_secs(1),
            &cancel
        ),
        Err(CoreError::ModelUnavailable(_))
    ));
    assert_eq!(handle.load_count(), 1);
    assert_eq!(manager.load_count("core"), 1);
    manager
        .complete(
            "core",
            &model_request("core"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            now + Duration::from_secs(31),
            &cancel,
        )
        .unwrap();
    assert_eq!(handle.load_count(), 2);
    assert_eq!(manager.load_count("core"), 2);
}

#[test]
fn core_pressure_observation_unloads_models_and_blocks_inference() {
    let (adapters, _) = adapters();
    let (provider, handle) = ScriptedProvider::repeating(
        "{\"type\":\"noop\",\"text\":\"noop\"}".to_string(),
    );
    let resource_policy = ResourcePolicy {
        normal: budget(10 * 1024 * 1024),
        ..ResourcePolicy::default()
    };
    let mut builder = JarvisCore::builder()
        .with_adapters(adapters)
        .with_resource_policy(resource_policy);
    builder
        .register_model(model_spec("core", ModelRole::Core, 1024), Box::new(provider))
        .unwrap();
    builder.set_core_model("core").unwrap();
    let mut core = builder.build().unwrap();
    core.handle_text("please advise", &CancelToken::new())
        .unwrap();
    assert!(handle.is_loaded());
    let cancelled = CancelToken::new();
    cancelled.cancel();
    let update = core
        .observe_resource(
            ResourceSample {
                available_memory_bytes: 0,
                memory_pressure: true,
                foreground: ForegroundClass::Normal,
            },
            &cancelled,
        )
        .unwrap();
    assert_eq!(update.state, ResourceState::Pressure);
    assert_eq!(update.unloaded_models, vec!["core"]);
    assert!(!handle.is_loaded());
    assert!(matches!(
        core.handle_text("please advise again", &CancelToken::new()),
        Err(CoreError::ModelUnavailable(_))
    ));
}

struct FailingUnload {
    loaded: bool,
    unloads: Arc<std::sync::Mutex<usize>>,
}

impl ModelProvider for FailingUnload {
    fn load(&mut self, _spec: &jarvis_core::ModelSpec, _cancel: &CancelToken) -> jarvis_core::Result<()> {
        self.loaded = true;
        Ok(())
    }

    fn unload(&mut self, _cancel: &CancelToken) -> jarvis_core::Result<()> {
        self.loaded = false;
        *self.unloads.lock().expect("unload count") += 1;
        Err(CoreError::Internal("injected cleanup failure".to_string()))
    }

    fn complete(
        &mut self,
        _request: &jarvis_core::ModelRequest,
        _cancel: &CancelToken,
    ) -> jarvis_core::Result<String> {
        Ok("{\"type\":\"noop\",\"text\":\"noop\"}".to_string())
    }

    fn usage(&self) -> ResourceUsage {
        ResourceUsage::default()
    }

    fn is_loaded(&self) -> bool {
        self.loaded
    }
}

#[test]
fn failed_cleanup_does_not_leave_stale_manager_membership() {
    let mut manager = ModelManager::default();
    let unloads = Arc::new(std::sync::Mutex::new(0));
    manager
        .register(
            model_spec("failing-unload", ModelRole::Core, 1024),
            Box::new(FailingUnload {
                loaded: false,
                unloads: Arc::clone(&unloads),
            }),
        )
        .unwrap();
    manager
        .complete(
            "failing-unload",
            &model_request("failing-unload"),
            ResourceState::Normal,
            budget(10 * 1024 * 1024),
            Instant::now(),
            &CancelToken::new(),
        )
        .unwrap();
    assert!(manager.unload("failing-unload", &CancelToken::new()).is_err());
    assert_eq!(*unloads.lock().expect("unload count"), 1);
    assert!(manager.loaded_models().is_empty());
    let unloaded = manager
        .synchronize(ResourceState::Pressure, zero_budget(), &CancelToken::new())
        .unwrap();
    assert!(unloaded.is_empty());
    assert_eq!(*unloads.lock().expect("unload count"), 1);
}

fn zero_budget() -> ResourceBudget {
    ResourceBudget {
        private_resident_bytes: 0,
        shared_resident_bytes: 0,
        resident_bytes: 0,
        private_commit_bytes: 0,
        virtual_bytes: 0,
        dedicated_vram_bytes: 0,
        shared_vram_bytes: 0,
        total_vram_bytes: 0,
    }
}
