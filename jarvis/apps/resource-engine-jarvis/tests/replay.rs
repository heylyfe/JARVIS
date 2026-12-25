use std::time::{Duration, Instant};

use jarvis_core::{
    model::mock::{ScriptedProvider, ScriptedProviderHandle},
    CancelToken, Language, ModelManager, ModelRequest, ModelRole, ModelSpec, ResourcePolicy,
    ResourceState, DEFAULT_RESIDENT_BUDGET_BYTES,
};
use resource_engine::{
    run_replay, GpuMemorySignal, MemorySignal, PolicyConfig, PolicyOutput, PowerSignal,
    ReplayEvent, ResidencyAction, ResidencyTier, SignalSample, GIB,
};
use resource_engine_jarvis::{resource_budget, AdapterError, JarvisResourceAdapter};

struct Fixture {
    adapter: JarvisResourceAdapter,
    core: ScriptedProviderHandle,
    specialist: ScriptedProviderHandle,
}

fn fixture() -> Fixture {
    let mut manager = ModelManager::default().with_reload_cooldown(Duration::from_secs(30));
    let (core_provider, core) = ScriptedProvider::repeating(noop("core"));
    let (specialist_provider, specialist) = ScriptedProvider::repeating(noop("specialist"));
    manager
        .register(spec("core", ModelRole::Core), Box::new(core_provider))
        .unwrap();
    manager
        .register(
            spec("specialist", ModelRole::Specialist),
            Box::new(specialist_provider),
        )
        .unwrap();
    Fixture {
        adapter: JarvisResourceAdapter::with_clock_origin(
            manager,
            ResourcePolicy::default(),
            Instant::now(),
        ),
        core,
        specialist,
    }
}

fn spec(id: &str, role: ModelRole) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        role,
        estimated_resident_bytes: 1024 * 1024,
        estimated_dedicated_vram_bytes: 0,
        estimated_shared_vram_bytes: 0,
        context_tokens: 2048,
    }
}

fn noop(text: &str) -> String {
    format!("{{\"type\":\"noop\",\"text\":\"{text}\"}}")
}

fn request() -> ModelRequest {
    ModelRequest {
        system_prompt: "test".to_string(),
        input: "test".to_string(),
        language: Language::English,
        context: Vec::new(),
        tools: Vec::new(),
        max_output_bytes: 16 * 1024,
        allow_escalation: false,
    }
}

fn sample(at: u64) -> SignalSample {
    SignalSample {
        at: Duration::from_secs(at),
        memory: MemorySignal {
            commit_bytes: 4 * GIB,
            commit_limit_bytes: 16 * GIB,
            available_bytes: 8 * GIB,
            low_memory_event: false,
        },
        cpu_utilization: None,
        gpu_utilization: None,
        gpu_memory: GpuMemorySignal {
            local_usage_bytes: Some(GIB),
            local_budget_bytes: Some(8 * GIB),
            non_local_usage_bytes: Some(GIB),
            non_local_budget_bytes: Some(8 * GIB),
            budget_changed: false,
        },
        foreground: resource_engine::ForegroundSignal::NoGameEvidence,
        power: PowerSignal::Ac,
        idle_profile: false,
    }
}

fn gaming(at: u64) -> SignalSample {
    let mut sample = sample(at);
    sample.foreground = resource_engine::ForegroundSignal::GameEvidence;
    sample
}

fn pressure(at: u64) -> SignalSample {
    let mut sample = sample(at);
    sample.memory.low_memory_event = true;
    sample
}

fn critical_pressure(at: u64) -> SignalSample {
    let mut sample = sample(at);
    sample.memory.commit_bytes = 19 * GIB;
    sample.memory.commit_limit_bytes = 20 * GIB;
    sample.memory.available_bytes = 0;
    sample
}

fn standby(at: u64) -> SignalSample {
    let mut sample = sample(at);
    sample.idle_profile = true;
    sample
}

fn replay(samples: Vec<SignalSample>) -> Vec<PolicyOutput> {
    run_replay(
        PolicyConfig::default(),
        samples.into_iter().map(ReplayEvent::new).collect(),
    )
    .unwrap()
    .outputs
}

fn apply(adapter: &mut JarvisResourceAdapter, output: &PolicyOutput) {
    adapter
        .apply(
            &output.directive,
            output.directive.issued_at,
            &CancelToken::new(),
        )
        .unwrap();
}

fn load_both(fixture: &mut Fixture) {
    fixture
        .adapter
        .complete("core", &request(), Duration::ZERO, &CancelToken::new())
        .unwrap();
    fixture
        .adapter
        .complete(
            "specialist",
            &request(),
            Duration::ZERO,
            &CancelToken::new(),
        )
        .unwrap();
    assert!(fixture.core.is_loaded());
    assert!(fixture.specialist.is_loaded());
}

#[test]
fn gaming_unloads_specialist_and_refuses_reload_through_recovery_cooldown() {
    let outputs = replay(vec![
        sample(0),
        gaming(1),
        gaming(6),
        sample(7),
        sample(22),
        sample(52),
        sample(82),
        sample(112),
        sample(142),
    ]);
    let mut fixture = fixture();
    apply(&mut fixture.adapter, &outputs[0]);
    load_both(&mut fixture);

    apply(&mut fixture.adapter, &outputs[1]);
    apply(&mut fixture.adapter, &outputs[2]);
    assert_eq!(fixture.adapter.state(), ResourceState::Gaming);
    assert_eq!(fixture.adapter.residency_tier(), ResidencyTier::CoreOnly);
    assert!(fixture.core.is_loaded());
    assert!(!fixture.specialist.is_loaded());
    assert_eq!(fixture.specialist.unload_count(), 1);
    assert!(matches!(
        fixture.adapter.complete(
            "specialist",
            &request(),
            Duration::from_secs(6),
            &CancelToken::new()
        ),
        Err(AdapterError::LoadRefused { .. })
    ));
    assert_eq!(fixture.specialist.load_count(), 1);

    apply(&mut fixture.adapter, &outputs[3]);
    apply(&mut fixture.adapter, &outputs[4]);
    assert_eq!(fixture.adapter.state(), ResourceState::Normal);
    assert!(matches!(
        fixture.adapter.complete(
            "specialist",
            &request(),
            Duration::from_secs(22),
            &CancelToken::new()
        ),
        Err(AdapterError::LoadRefused { .. })
    ));
    assert_eq!(fixture.specialist.load_count(), 1);

    for output in &outputs[5..] {
        apply(&mut fixture.adapter, output);
    }
    assert_eq!(
        fixture.adapter.residency_tier(),
        ResidencyTier::CoreAndSpecialists
    );
    fixture
        .adapter
        .complete(
            "specialist",
            &request(),
            Duration::from_secs(142),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(fixture.specialist.load_count(), 2);
}

#[test]
fn pressure_unloads_everything_and_recovery_honours_cooldown() {
    let outputs = replay(vec![
        sample(0),
        pressure(5),
        sample(6),
        sample(26),
        sample(56),
        sample(86),
        sample(116),
        sample(146),
    ]);
    let mut fixture = fixture();
    apply(&mut fixture.adapter, &outputs[0]);
    load_both(&mut fixture);

    let report = fixture
        .adapter
        .apply(
            &outputs[1].directive,
            Duration::from_secs(5),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(report.state, ResourceState::Pressure);
    assert_eq!(report.unloaded_models, vec!["specialist", "core"]);
    assert!(fixture.adapter.manager().loaded_models().is_empty());
    assert!(!fixture.core.is_loaded());
    assert!(!fixture.specialist.is_loaded());

    for output in outputs.iter().take(4).skip(2) {
        apply(&mut fixture.adapter, output);
    }
    assert_eq!(fixture.adapter.state(), ResourceState::Normal);
    assert!(matches!(
        fixture.adapter.complete(
            "core",
            &request(),
            Duration::from_secs(26),
            &CancelToken::new()
        ),
        Err(AdapterError::LoadRefused { .. })
    ));
    assert_eq!(fixture.core.load_count(), 1);

    for output in &outputs[4..] {
        apply(&mut fixture.adapter, output);
    }
    fixture
        .adapter
        .complete(
            "core",
            &request(),
            Duration::from_secs(146),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(fixture.core.load_count(), 2);
}

#[test]
fn standby_unloads_and_blocks_all_models() {
    let outputs = replay(vec![sample(0), standby(5), sample(6)]);
    let mut fixture = fixture();
    apply(&mut fixture.adapter, &outputs[0]);
    load_both(&mut fixture);

    let report = fixture
        .adapter
        .apply(
            &outputs[1].directive,
            Duration::from_secs(5),
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(report.state, ResourceState::Standby);
    assert_eq!(report.residency_tier, ResidencyTier::Unloaded);
    assert_eq!(report.unloaded_models, vec!["specialist", "core"]);
    for model in ["core", "specialist"] {
        assert!(matches!(
            fixture.adapter.complete(
                model,
                &request(),
                Duration::from_secs(5),
                &CancelToken::new()
            ),
            Err(AdapterError::LoadRefused { .. })
        ));
    }

    apply(&mut fixture.adapter, &outputs[2]);
    assert!(matches!(
        fixture.adapter.complete(
            "core",
            &request(),
            Duration::from_secs(6),
            &CancelToken::new()
        ),
        Err(AdapterError::LoadRefused { .. })
    ));
}

#[test]
fn critical_pressure_cancels_in_flight_work_but_unload_still_runs() {
    let outputs = replay(vec![sample(0), critical_pressure(5), critical_pressure(9)]);
    let mut fixture = fixture();
    apply(&mut fixture.adapter, &outputs[0]);
    load_both(&mut fixture);
    apply(&mut fixture.adapter, &outputs[1]);
    assert!(fixture.core.is_loaded());
    assert!(fixture.specialist.is_loaded());

    let cancel = CancelToken::new();
    let report = fixture
        .adapter
        .apply(&outputs[2].directive, Duration::from_secs(9), &cancel)
        .unwrap();
    assert_eq!(
        outputs[2].directive.residency_action,
        ResidencyAction::CancelAndUnloadAll
    );
    assert!(report.cancellation_requested);
    assert!(cancel.is_cancelled());
    assert_eq!(report.unloaded_models, vec!["specialist", "core"]);
    assert!(fixture.adapter.manager().loaded_models().is_empty());
}

#[test]
fn expired_directive_pauses_loads_without_evicting_or_opening_normal_mode() {
    let outputs = replay(vec![sample(0)]);
    let mut fixture = fixture();
    apply(&mut fixture.adapter, &outputs[0]);
    fixture
        .adapter
        .complete("core", &request(), Duration::ZERO, &CancelToken::new())
        .unwrap();

    assert!(matches!(
        fixture.adapter.complete(
            "core",
            &request(),
            Duration::from_secs(30),
            &CancelToken::new()
        ),
        Err(AdapterError::LoadRefused { .. })
    ));
    assert!(fixture.adapter.loads_paused());
    assert!(fixture.core.is_loaded());
    assert_eq!(fixture.core.unload_count(), 0);
}

#[test]
fn mapping_preserves_core_four_gib_resident_cap_and_never_raises_caps() {
    let outputs = replay(vec![sample(0)]);
    let policy = ResourcePolicy::default();
    let normal = resource_budget(&policy, &outputs[0].directive);
    assert_eq!(normal.resident_bytes, DEFAULT_RESIDENT_BUDGET_BYTES);
    assert_eq!(normal.private_commit_bytes, GIB);
    assert_eq!(normal.total_vram_bytes, 6 * GIB);

    let mut gaming = outputs[0].directive.clone();
    gaming.state = resource_engine::PolicyState::Gaming;
    gaming.max_total_gpu_bytes = u64::MAX;
    gaming.max_local_gpu_bytes = Some(GIB);
    gaming.max_non_local_gpu_bytes = Some(2 * GIB);
    let mapped = resource_budget(&policy, &gaming);
    assert_eq!(mapped.resident_bytes, DEFAULT_RESIDENT_BUDGET_BYTES);
    assert_eq!(mapped.dedicated_vram_bytes, GIB);
    assert_eq!(mapped.shared_vram_bytes, 2 * GIB);
    assert_eq!(mapped.total_vram_bytes, 2 * GIB);

    gaming.max_total_gpu_bytes = 3 * GIB;
    gaming.max_local_gpu_bytes = Some(8 * GIB);
    gaming.max_non_local_gpu_bytes = Some(8 * GIB);
    let mapped = resource_budget(&policy, &gaming);
    assert_eq!(mapped.dedicated_vram_bytes, 2 * GIB);
    assert_eq!(mapped.shared_vram_bytes, 2 * GIB);
    assert_eq!(mapped.total_vram_bytes, 2 * GIB);

    let mut normal_split = outputs[0].directive.clone();
    normal_split.max_total_gpu_bytes = 3 * GIB;
    normal_split.max_local_gpu_bytes = Some(8 * GIB);
    normal_split.max_non_local_gpu_bytes = Some(8 * GIB);
    let mapped = resource_budget(&policy, &normal_split);
    assert_eq!(mapped.dedicated_vram_bytes, 6 * GIB);
    assert_eq!(mapped.shared_vram_bytes, 6 * GIB);
    assert_eq!(mapped.total_vram_bytes, 3 * GIB);
}
