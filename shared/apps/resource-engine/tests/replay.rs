use std::time::Duration;

use resource_engine::{
    ratio_at_least, ratio_at_most, AckStatus, AppMessage, CapabilityV1, DirectiveAckV1,
    DirectiveKind, EngineMessage, ForegroundSignal, JarvisMessage, LoadState, MessageHeader,
    ModelSlot, OverrideV1, PolicyConfig, PolicyEngine, PolicyError, PolicyState, PowerSignal,
    ReplayEvent, ReplayReport, ResidencyAction, ResidencyStatusV1, ResidencyTier, SensorSource,
    SignalSample, TelemetrySnapshotV1, UsageReport, ValidFields, CONTRACT_VERSION, GIB,
};
use resource_engine::{FakeSensorSource, GpuMemorySignal, MemorySignal, Utilization};

fn normal_at(seconds: u64) -> SignalSample {
    SignalSample {
        at: Duration::from_secs(seconds),
        memory: MemorySignal {
            commit_bytes: 8 * GIB,
            commit_limit_bytes: 16 * GIB,
            available_bytes: 8 * GIB,
            low_memory_event: false,
        },
        cpu_utilization: Some(Utilization::from_basis_points(1_000)),
        gpu_utilization: Some(Utilization::from_basis_points(1_000)),
        gpu_memory: GpuMemorySignal {
            local_usage_bytes: Some(0),
            local_budget_bytes: Some(6 * GIB),
            non_local_usage_bytes: Some(0),
            non_local_budget_bytes: Some(8 * GIB),
            budget_changed: false,
        },
        foreground: ForegroundSignal::NoGameEvidence,
        power: PowerSignal::Ac,
        idle_profile: false,
    }
}

fn game_at(seconds: u64) -> SignalSample {
    let mut sample = normal_at(seconds);
    sample.foreground = ForegroundSignal::GameEvidence;
    sample
}

fn pressure_at(seconds: u64) -> SignalSample {
    memory_at(seconds, 9_000, 2 * GIB, false)
}

fn critical_at(seconds: u64) -> SignalSample {
    memory_at(seconds, 9_500, GIB, false)
}

fn memory_at(seconds: u64, commit_basis_points: u16, available: u64, low: bool) -> SignalSample {
    let mut sample = normal_at(seconds);
    sample.memory = MemorySignal {
        commit_bytes: (sample.memory.commit_limit_bytes as u128 * commit_basis_points as u128
            / 10_000) as u64,
        commit_limit_bytes: 16 * GIB,
        available_bytes: available,
        low_memory_event: low,
    };
    sample
}

fn idle_at(seconds: u64) -> SignalSample {
    let mut sample = normal_at(seconds);
    sample.idle_profile = true;
    sample
}

fn idle_game_at(seconds: u64) -> SignalSample {
    let mut sample = game_at(seconds);
    sample.idle_profile = true;
    sample
}

fn idle_pressure_at(seconds: u64) -> SignalSample {
    let mut sample = pressure_at(seconds);
    sample.idle_profile = true;
    sample
}

fn game_pressure_at(seconds: u64) -> SignalSample {
    let mut sample = pressure_at(seconds);
    sample.foreground = ForegroundSignal::GameEvidence;
    sample
}

fn utilization_at(
    seconds: u64,
    cpu_basis_points: u16,
    gpu_basis_points: u16,
    power: PowerSignal,
) -> SignalSample {
    let mut sample = normal_at(seconds);
    sample.cpu_utilization = Some(Utilization::from_basis_points(cpu_basis_points));
    sample.gpu_utilization = Some(Utilization::from_basis_points(gpu_basis_points));
    sample.power = power;
    sample
}

fn gpu_at(seconds: u64, usage: u64, budget: u64, budget_changed: bool) -> SignalSample {
    let mut sample = normal_at(seconds);
    sample.gpu_memory = GpuMemorySignal {
        local_usage_bytes: Some(usage),
        local_budget_bytes: Some(budget),
        non_local_usage_bytes: Some(0),
        non_local_budget_bytes: Some(100),
        budget_changed,
    };
    sample
}

fn events(samples: Vec<SignalSample>) -> Vec<ReplayEvent> {
    samples.into_iter().map(ReplayEvent::new).collect()
}

fn override_at(id: u64, seconds: u64, state: PolicyState) -> OverrideV1 {
    OverrideV1 {
        header: MessageHeader::new(id, 99, Duration::from_secs(seconds)),
        requested_state: Some(state),
        reason: None,
        expires_at: None,
        emergency_stop: false,
    }
}

fn expiring_override_at(id: u64, seconds: u64, state: PolicyState, expires_at: u64) -> OverrideV1 {
    OverrideV1 {
        expires_at: Some(Duration::from_secs(expires_at)),
        ..override_at(id, seconds, state)
    }
}

fn clear_override_at(id: u64, seconds: u64) -> OverrideV1 {
    OverrideV1 {
        header: MessageHeader::new(id, 99, Duration::from_secs(seconds)),
        requested_state: None,
        reason: None,
        expires_at: None,
        emergency_stop: false,
    }
}

fn emergency_at(id: u64, seconds: u64) -> OverrideV1 {
    OverrideV1 {
        emergency_stop: true,
        ..override_at(id, seconds, PolicyState::Standby)
    }
}

fn run(events: Vec<ReplayEvent>) -> ReplayReport {
    resource_engine::run_replay(PolicyConfig::default(), events).expect("replay should succeed")
}

fn assert_pair(name: &str, events: Vec<ReplayEvent>, from: PolicyState, to: PolicyState) {
    let report = run(events);
    assert!(
        report
            .transitions
            .iter()
            .any(|transition| { transition.from == Some(from) && transition.to == to }),
        "missing transition {name}: {from:?} -> {to:?} in {:?}",
        report.transitions
    );
}

#[test]
fn every_ordered_state_pair_has_a_replay() {
    let scenarios = vec![
        (
            "normal -> gaming",
            events(vec![normal_at(0), game_at(1), game_at(6)]),
            PolicyState::Normal,
            PolicyState::Gaming,
        ),
        (
            "gaming -> normal",
            events(vec![
                normal_at(0),
                game_at(1),
                game_at(6),
                normal_at(7),
                normal_at(22),
            ]),
            PolicyState::Gaming,
            PolicyState::Normal,
        ),
        (
            "normal -> pressure",
            events(vec![normal_at(0), pressure_at(1), pressure_at(5)]),
            PolicyState::Normal,
            PolicyState::Pressure,
        ),
        (
            "pressure -> normal",
            events(vec![
                normal_at(0),
                pressure_at(1),
                pressure_at(5),
                normal_at(6),
                normal_at(26),
            ]),
            PolicyState::Pressure,
            PolicyState::Normal,
        ),
        (
            "normal -> standby",
            events(vec![normal_at(0), idle_at(1)]),
            PolicyState::Normal,
            PolicyState::Standby,
        ),
        (
            "standby -> normal",
            events(vec![normal_at(0), idle_at(1), normal_at(2)]),
            PolicyState::Standby,
            PolicyState::Normal,
        ),
        (
            "gaming -> pressure",
            events(vec![
                normal_at(0),
                game_at(1),
                game_at(6),
                game_pressure_at(7),
                game_pressure_at(11),
            ]),
            PolicyState::Gaming,
            PolicyState::Pressure,
        ),
        (
            "pressure -> gaming",
            events(vec![
                normal_at(0),
                game_pressure_at(1),
                game_pressure_at(5),
                game_at(6),
                game_at(26),
            ]),
            PolicyState::Pressure,
            PolicyState::Gaming,
        ),
        (
            "gaming -> standby",
            vec![
                ReplayEvent::new(normal_at(0)),
                ReplayEvent::new(game_at(1)),
                ReplayEvent::new(game_at(6)),
                ReplayEvent::with_override(normal_at(7), override_at(1, 7, PolicyState::Standby)),
            ],
            PolicyState::Gaming,
            PolicyState::Standby,
        ),
        (
            "standby -> gaming",
            events(vec![
                normal_at(0),
                idle_at(1),
                idle_game_at(2),
                idle_game_at(7),
            ]),
            PolicyState::Standby,
            PolicyState::Gaming,
        ),
        (
            "pressure -> standby",
            vec![
                ReplayEvent::new(normal_at(0)),
                ReplayEvent::new(pressure_at(1)),
                ReplayEvent::new(pressure_at(5)),
                ReplayEvent::with_override(pressure_at(6), override_at(1, 6, PolicyState::Standby)),
            ],
            PolicyState::Pressure,
            PolicyState::Standby,
        ),
        (
            "standby -> pressure",
            events(vec![
                normal_at(0),
                idle_at(1),
                idle_pressure_at(2),
                idle_pressure_at(6),
            ]),
            PolicyState::Standby,
            PolicyState::Pressure,
        ),
    ];

    assert_eq!(scenarios.len(), 12);
    for (name, events, from, to) in scenarios {
        assert_pair(name, events, from, to);
    }
}

#[test]
fn gaming_hysteresis_and_reload_cooldown_are_exact() {
    let report = run(events(vec![
        normal_at(0),
        game_at(1),
        game_at(5),
        game_at(6),
        normal_at(7),
        normal_at(21),
        normal_at(22),
        normal_at(141),
        normal_at(142),
    ]));

    assert_eq!(report.outputs[2].state, PolicyState::Normal);
    assert_eq!(report.outputs[3].state, PolicyState::Gaming);
    assert_eq!(
        report.outputs[3].directive.residency_action,
        ResidencyAction::UnloadSpecialists
    );
    assert_eq!(report.outputs[5].state, PolicyState::Gaming);
    assert_eq!(report.outputs[6].state, PolicyState::Normal);
    assert!(!report.outputs[6].directive.allow_specialist_load);
    assert_eq!(
        report.outputs[6].directive.residency_tier,
        ResidencyTier::CoreOnly
    );
    assert!(!report.outputs[7].directive.allow_specialist_load);
    assert_eq!(
        report.outputs[8].directive.residency_action,
        ResidencyAction::ReloadPermitted
    );
    assert!(report.outputs[8].directive.allow_specialist_load);
    assert_eq!(
        report.outputs[8].directive.residency_tier,
        ResidencyTier::CoreAndSpecialists
    );
}

#[test]
fn pressure_hysteresis_and_critical_escalation_are_exact() {
    let report = run(events(vec![
        normal_at(0),
        pressure_at(1),
        pressure_at(4),
        pressure_at(5),
        critical_at(6),
        critical_at(9),
        critical_at(10),
        normal_at(11),
        normal_at(31),
        normal_at(41),
    ]));

    assert_eq!(report.outputs[2].state, PolicyState::Normal);
    assert_eq!(report.outputs[3].state, PolicyState::Pressure);
    assert!(!report.outputs[5].load.critical_pressure);
    assert!(report.outputs[6].load.critical_pressure);
    assert_eq!(
        report.outputs[6].directive.residency_action,
        ResidencyAction::CancelAndUnloadAll
    );
    assert!(report.outputs[6].directive.cancel_in_flight);
    assert_eq!(report.outputs[8].state, PolicyState::Pressure);
    assert!(report.outputs[8].load.critical_pressure);
    assert_eq!(report.outputs[9].state, PolicyState::Normal);
}

#[test]
fn low_memory_event_is_immediate_but_recovery_uses_hysteresis() {
    let report = run(events(vec![
        normal_at(0),
        memory_at(1, 5_000, 8 * GIB, true),
        memory_at(2, 5_000, 8 * GIB, true),
        normal_at(3),
        normal_at(22),
        normal_at(23),
    ]));
    assert_eq!(report.outputs[1].state, PolicyState::Pressure);
    assert_eq!(report.outputs[2].state, PolicyState::Pressure);
    assert_eq!(report.outputs[4].state, PolicyState::Pressure);
    assert_eq!(report.outputs[5].state, PolicyState::Normal);
}

#[test]
fn cpu_gpu_and_power_thresholds_are_exact() {
    let report = run(events(vec![
        normal_at(0),
        utilization_at(1, 8_500, 9_000, PowerSignal::Ac),
        utilization_at(10, 8_500, 9_000, PowerSignal::Ac),
        utilization_at(11, 8_500, 9_000, PowerSignal::Ac),
        utilization_at(12, 6_500, 7_000, PowerSignal::Dc),
        utilization_at(31, 6_500, 7_000, PowerSignal::Dc),
        utilization_at(32, 6_500, 7_000, PowerSignal::Dc),
        utilization_at(33, 6_500, 7_000, PowerSignal::Ac),
        utilization_at(62, 6_500, 7_000, PowerSignal::Ac),
        utilization_at(63, 6_500, 7_000, PowerSignal::Ac),
    ]));

    assert!(!report.outputs[2].load.cpu_high);
    assert!(!report.outputs[2].load.gpu_high);
    assert!(report.outputs[3].load.cpu_high);
    assert!(report.outputs[3].load.gpu_high);
    assert_eq!(report.outputs[3].directive.max_background_scan_percent, 25);
    assert!(report.outputs[4].load.power_conservative);
    assert_eq!(report.outputs[4].directive.max_background_scan_percent, 0);
    assert!(report.outputs[5].load.cpu_high);
    assert!(report.outputs[5].load.gpu_high);
    assert!(!report.outputs[6].load.cpu_high);
    assert!(!report.outputs[6].load.gpu_high);
    assert!(report.outputs[8].load.power_conservative);
    assert!(!report.outputs[9].load.power_conservative);
    assert_eq!(report.outputs[9].directive.max_background_scan_percent, 100);
}

#[test]
fn worker_gpu_warning_violation_and_cooldown_are_exact() {
    let report = run(events(vec![
        normal_at(0),
        gpu_at(1, 90, 100, false),
        gpu_at(10, 90, 100, false),
        gpu_at(11, 90, 100, false),
        gpu_at(12, 70, 100, false),
        gpu_at(41, 70, 100, false),
        gpu_at(42, 70, 100, false),
        gpu_at(43, 101, 100, false),
        gpu_at(44, 0, 100, false),
        gpu_at(102, 0, 100, false),
        gpu_at(103, 0, 100, false),
    ]));

    assert!(!report.outputs[2].load.worker_gpu_warning);
    assert!(report.outputs[3].load.worker_gpu_warning);
    assert!(!report.outputs[3].directive.allow_specialist_load);
    assert!(report.outputs[5].load.worker_gpu_warning);
    assert!(!report.outputs[6].load.worker_gpu_warning);
    assert!(report.outputs[6].directive.allow_specialist_load);
    assert!(report.outputs[7].load.worker_gpu_violation);
    assert_eq!(
        report.outputs[7].directive.residency_action,
        ResidencyAction::UnloadSpecialists
    );
    assert!(!report.outputs[9].directive.allow_specialist_load);
    assert_eq!(
        report.outputs[10].directive.residency_action,
        ResidencyAction::ReloadPermitted
    );
    assert!(report.outputs[10].directive.allow_specialist_load);
}

#[test]
fn persistent_violation_does_not_repeat_unload_actions() {
    let report = run(events(vec![
        normal_at(0),
        gpu_at(1, 101, 100, false),
        gpu_at(2, 101, 100, false),
        gpu_at(3, 101, 100, false),
    ]));
    assert_eq!(
        report.outputs[1].directive.residency_action,
        ResidencyAction::UnloadSpecialists
    );
    assert_eq!(
        report.outputs[2].directive.residency_action,
        ResidencyAction::UnloadAll
    );
    assert_eq!(
        report.outputs[3].directive.residency_action,
        ResidencyAction::Maintain
    );
}

#[test]
fn budget_change_at_budget_is_a_violation() {
    let report = run(events(vec![normal_at(0), gpu_at(1, 100, 100, true)]));
    assert!(report.outputs[1].load.worker_gpu_violation);
    assert_eq!(
        report.outputs[1].directive.residency_action,
        ResidencyAction::UnloadSpecialists
    );
}

#[test]
fn unknown_gpu_memory_blocks_reload_instead_of_becoming_zero() {
    let mut unknown = normal_at(1);
    unknown.gpu_memory.local_usage_bytes = None;
    unknown.gpu_memory.local_budget_bytes = None;
    let report = run(events(vec![normal_at(0), unknown]));
    assert!(report.outputs[1].load.gpu_memory_unknown);
    assert!(!report.outputs[1].directive.allow_specialist_load);
    assert_eq!(report.outputs[1].directive.max_local_gpu_bytes, None);
}

#[test]
fn override_expiry_clear_and_emergency_stop_are_deterministic() {
    let report = run(vec![
        ReplayEvent::new(normal_at(0)),
        ReplayEvent::with_override(
            normal_at(1),
            expiring_override_at(1, 1, PolicyState::Gaming, 5),
        ),
        ReplayEvent::new(normal_at(4)),
        ReplayEvent::new(normal_at(5)),
        ReplayEvent::with_override(normal_at(6), emergency_at(2, 6)),
        ReplayEvent::new(normal_at(7)),
        ReplayEvent::with_override(normal_at(8), clear_override_at(3, 8)),
    ]);

    assert_eq!(report.outputs[1].state, PolicyState::Gaming);
    assert_eq!(report.outputs[1].applied_override_id, Some(1));
    assert_eq!(report.outputs[2].state, PolicyState::Gaming);
    assert_eq!(report.outputs[3].state, PolicyState::Normal);
    assert_eq!(report.outputs[3].applied_override_id, None);
    assert_eq!(report.outputs[4].state, PolicyState::Standby);
    assert!(report.outputs[4].directive.cancel_in_flight);
    assert_eq!(
        report.outputs[4].directive.residency_action,
        ResidencyAction::CancelAndUnloadAll
    );
    assert_eq!(report.outputs[5].state, PolicyState::Standby);
    assert_eq!(
        report.outputs[5].directive.residency_action,
        ResidencyAction::Maintain
    );
    assert_eq!(report.outputs[6].state, PolicyState::Normal);
}

#[test]
fn pressure_rejects_normal_and_gaming_overrides_but_allows_standby() {
    let report = run(vec![
        ReplayEvent::new(normal_at(0)),
        ReplayEvent::new(pressure_at(1)),
        ReplayEvent::new(pressure_at(5)),
        ReplayEvent::with_override(pressure_at(6), override_at(1, 6, PolicyState::Gaming)),
        ReplayEvent::with_override(pressure_at(7), override_at(2, 7, PolicyState::Normal)),
        ReplayEvent::with_override(pressure_at(8), override_at(3, 8, PolicyState::Standby)),
    ]);

    assert_eq!(report.outputs[3].state, PolicyState::Pressure);
    assert_eq!(report.outputs[4].state, PolicyState::Pressure);
    assert_eq!(report.outputs[5].state, PolicyState::Standby);
}

#[test]
fn invalid_time_samples_and_configs_are_rejected() {
    let error = resource_engine::run_replay(
        PolicyConfig::default(),
        events(vec![normal_at(1), normal_at(0)]),
    )
    .expect_err("backwards time must fail");
    assert!(matches!(error, PolicyError::NonMonotonicTime { .. }));

    let mut invalid_memory = normal_at(0);
    invalid_memory.memory.commit_limit_bytes = 0;
    let error = resource_engine::run_replay(PolicyConfig::default(), events(vec![invalid_memory]))
        .expect_err("zero commit limit must fail");
    assert!(matches!(error, PolicyError::InvalidSample(_)));

    let mut invalid_gpu = normal_at(0);
    invalid_gpu.gpu_memory.local_budget_bytes = None;
    let error = resource_engine::run_replay(PolicyConfig::default(), events(vec![invalid_gpu]))
        .expect_err("unpaired GPU values must fail");
    assert!(matches!(error, PolicyError::InvalidSample(_)));

    let mut config = PolicyConfig::default();
    config.thresholds.directive_ttl = Duration::ZERO;
    assert!(matches!(
        PolicyEngine::new(config),
        Err(PolicyError::InvalidConfig(_))
    ));
}

#[test]
fn integer_ratios_and_directive_expiry_are_exact() {
    assert!(ratio_at_least(90, 100, 9_000));
    assert!(!ratio_at_least(89, 100, 9_000));
    assert!(ratio_at_most(80, 100, 8_000));
    assert!(!ratio_at_most(81, 100, 8_000));
    assert!(!ratio_at_least(1, 0, 1));

    let report = run(events(vec![normal_at(0)]));
    let directive = &report.outputs[0].directive;
    assert_eq!(directive.header.contract_version, CONTRACT_VERSION);
    assert_eq!(directive.max_total_gpu_bytes, 6 * GIB);
    assert_eq!(directive.max_local_gpu_bytes, None);
    assert_eq!(directive.max_non_local_gpu_bytes, None);
    assert!(!directive.is_expired(Duration::from_secs(29)));
    assert!(directive.is_expired(Duration::from_secs(30)));
}

#[test]
fn replay_is_repeatable_and_ids_are_sequential() {
    let events = events(vec![
        normal_at(0),
        game_at(1),
        game_at(6),
        normal_at(7),
        normal_at(22),
    ]);
    let first = run(events.clone());
    let second = run(events);
    assert_eq!(first, second);
    for (index, output) in first.outputs.iter().enumerate() {
        assert_eq!(output.directive.directive_id, index as u64 + 1);
        assert_eq!(output.directive.header.message_id, index as u64 + 1);
    }
    let transitions: Vec<_> = first
        .outputs
        .iter()
        .filter_map(|output| output.transition)
        .collect();
    assert_eq!(first.transitions, transitions);
}

#[test]
fn fake_sensor_source_is_exhausted_cleanly() {
    let mut source = FakeSensorSource::new(vec![normal_at(0)]);
    assert_eq!(source.remaining(), 1);
    assert_eq!(source.next_sample().expect("sample"), Some(normal_at(0)));
    assert_eq!(source.remaining(), 0);
    assert_eq!(source.next_sample().expect("end"), None);
    source.push_back(normal_at(1));
    assert_eq!(source.remaining(), 1);
}

#[test]
fn app_and_jarvis_message_contract_preserves_unknown_usage() {
    let report = run(events(vec![normal_at(0)]));
    let directive = report.outputs[0].directive.clone();
    let usage = UsageReport::default();
    let ack = DirectiveAckV1 {
        header: MessageHeader::new(2, 99, Duration::ZERO),
        directive_id: directive.directive_id,
        status: AckStatus::Applied,
        applied_at: Duration::ZERO,
        reason: None,
        usage,
    };
    let capability = CapabilityV1 {
        header: MessageHeader::new(3, 99, Duration::ZERO),
        app_id: "search".to_string(),
        app_version: "0.1.0".to_string(),
        process_identity: 42,
        supported_directives: vec![DirectiveKind::BackgroundScan],
        minimum_scan_interval: Duration::from_secs(2),
        ack_timeout: Duration::from_secs(5),
    };
    let residency = ResidencyStatusV1 {
        header: MessageHeader::new(4, 99, Duration::ZERO),
        worker_identity: 42,
        slot: ModelSlot::Core,
        load_state: LoadState::Resident,
        in_flight_count: 0,
        usage,
        last_transition_at: Duration::ZERO,
    };
    let telemetry = TelemetrySnapshotV1 {
        header: MessageHeader::new(5, 99, Duration::ZERO),
        sequence: 1,
        sample: normal_at(0),
        valid_fields: ValidFields::default(),
    };
    let override_message = override_at(6, 0, PolicyState::Normal);

    let messages = [
        AppMessage::Capability(capability),
        AppMessage::Directive(directive.clone()),
        AppMessage::DirectiveAck(ack.clone()),
    ];
    assert!(matches!(messages[0], AppMessage::Capability(_)));
    assert!(matches!(messages[1], AppMessage::Directive(_)));
    assert!(matches!(messages[2], AppMessage::DirectiveAck(_)));

    let jarvis_messages = [
        JarvisMessage::ResidencyStatus(residency),
        JarvisMessage::Directive(directive.clone()),
        JarvisMessage::DirectiveAck(ack.clone()),
    ];
    assert!(matches!(
        jarvis_messages[0],
        JarvisMessage::ResidencyStatus(_)
    ));
    let JarvisMessage::ResidencyStatus(status) = &jarvis_messages[0] else {
        unreachable!()
    };
    assert_eq!(status.usage.private_commit_bytes, None);
    assert_eq!(status.usage.local_gpu_bytes, None);
    assert_eq!(status.usage.non_local_gpu_bytes, None);

    let engine_messages = [
        EngineMessage::Telemetry(telemetry),
        EngineMessage::Override(override_message),
        EngineMessage::Directive(directive),
    ];
    assert!(matches!(engine_messages[0], EngineMessage::Telemetry(_)));
    assert!(matches!(engine_messages[1], EngineMessage::Override(_)));
    assert!(matches!(engine_messages[2], EngineMessage::Directive(_)));
}
