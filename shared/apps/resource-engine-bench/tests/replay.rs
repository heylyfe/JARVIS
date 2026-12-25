use std::path::PathBuf;

use resource_engine::{PolicyConfig, PolicyError};
use resource_engine_bench::{
    read_jsonl, replay_records, write_jsonl, BenchError, ErrorRecord, JsonlRecord, ReplaySummary,
};

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session.jsonl")
}

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "resource-engine-bench-{}-{name}.jsonl",
        std::process::id()
    ))
}

#[test]
fn recorded_fixture_replays_every_transition_and_action() {
    let records = read_jsonl(&fixture_path()).expect("fixture should parse");
    assert_eq!(records.len(), 12);
    let report = replay_records(&records, PolicyConfig::default()).expect("fixture should replay");
    let summary = ReplaySummary::from_report("session.jsonl", &report);
    let states: Vec<_> = summary
        .transitions
        .iter()
        .map(|transition| transition.to.as_str())
        .collect();
    assert_eq!(
        states,
        ["Normal", "Gaming", "Normal", "Pressure", "Standby", "Normal"]
    );
    let reasons: Vec<_> = summary
        .transitions
        .iter()
        .map(|transition| transition.reason.as_str())
        .collect();
    assert_eq!(
        reasons,
        [
            "Initial",
            "GamingEvidence",
            "GamingCleared",
            "Pressure",
            "PressureCleared",
            "NormalFallback"
        ]
    );
    assert_eq!(summary.sample_count, 12);
    assert_eq!(summary.directive_count, 12);
    assert_eq!(summary.transition_count, 6);
    assert_eq!(summary.final_state.as_deref(), Some("Normal"));

    let gaming = summary
        .transitions
        .iter()
        .find(|transition| transition.to == "Gaming")
        .expect("gaming transition");
    assert_eq!(gaming.monotonic_ms, 6_000);
    assert_eq!(gaming.directive.residency_action, "UnloadSpecialists");
    assert_eq!(gaming.directive.residency_tier, "CoreOnly");
    assert_eq!(gaming.directive.max_background_scan_percent, 0);

    let normal = summary
        .transitions
        .iter()
        .find(|transition| {
            transition.from.as_deref() == Some("Gaming") && transition.to == "Normal"
        })
        .expect("gaming exit");
    assert_eq!(normal.monotonic_ms, 22_000);
    assert!(!normal.directive.allow_specialist_load);
    assert_eq!(normal.directive.residency_tier, "CoreOnly");

    let pressure = summary
        .transitions
        .iter()
        .find(|transition| transition.to == "Pressure")
        .expect("pressure transition");
    assert_eq!(pressure.monotonic_ms, 27_000);
    assert_eq!(pressure.directive.residency_action, "UnloadAll");
    assert_eq!(pressure.directive.residency_tier, "Deterministic");
    assert!(!pressure.directive.cancel_in_flight);

    let standby = summary
        .transitions
        .iter()
        .find(|transition| transition.to == "Standby")
        .expect("standby transition");
    assert_eq!(standby.monotonic_ms, 49_000);
    assert_eq!(standby.directive.residency_action, "UnloadAll");
    assert_eq!(standby.directive.residency_tier, "Unloaded");

    let encoded = serde_json::to_string(&summary).expect("summary JSON");
    assert!(encoded.contains("UnloadSpecialists"));
    assert!(encoded.contains("UnloadAll"));
    assert!(encoded.contains("action_counts"));
}

#[test]
fn jsonl_roundtrip_preserves_unknown_values() {
    let mut records = read_jsonl(&fixture_path()).expect("fixture should parse");
    let mut record = records.remove(0);
    record.cpu_utilization_basis_points = None;
    record.gpu_utilization_basis_points = None;
    record.gpu_engine_utilization_basis_points.clear();
    record.gpu_memory.local.usage_bytes = None;
    record.gpu_memory.local.budget_bytes = None;
    record.gpu_memory.non_local.usage_bytes = None;
    record.gpu_memory.non_local.budget_bytes = None;
    record.sensor_warnings = vec!["synthetic unknown".to_string()];
    let path = temp_path("unknown-roundtrip");
    write_jsonl(&path, &[record]).expect("write unknown record");
    let decoded = read_jsonl(&path).expect("read unknown record");
    let _ = std::fs::remove_file(&path);
    assert_eq!(decoded[0].cpu_utilization_basis_points, None);
    assert_eq!(decoded[0].gpu_utilization_basis_points, None);
    assert_eq!(decoded[0].gpu_memory.local.usage_bytes, None);
    assert_eq!(decoded[0].gpu_memory.local.budget_bytes, None);
    assert_eq!(decoded[0].sensor_warnings, ["synthetic unknown"]);
    let sample = decoded[0]
        .to_signal_sample()
        .expect("unknowns remain valid");
    assert_eq!(sample.cpu_utilization, None);
    assert_eq!(sample.gpu_memory.local_usage_bytes, None);
    assert_eq!(sample.gpu_memory.local_budget_bytes, None);
}

#[test]
fn error_records_and_bad_sequences_are_rejected() {
    let path = temp_path("error-record");
    let envelope = JsonlRecord::Error(ErrorRecord {
        schema_version: 1,
        sequence: 1,
        monotonic_ms: 0,
        error: "synthetic sensor failure".to_string(),
    });
    let line = serde_json::to_string(&envelope).expect("error JSON");
    std::fs::write(&path, line + "\n").expect("write error record");
    let error = read_jsonl(&path).expect_err("error record must fail replay input");
    let _ = std::fs::remove_file(&path);
    assert!(error.to_string().contains("synthetic sensor failure"));

    let mut records = read_jsonl(&fixture_path()).expect("fixture should parse");
    records[0].sequence = 2;
    let path = temp_path("bad-sequence");
    write_jsonl(&path, &records[..1]).expect("write bad sequence");
    let error = read_jsonl(&path).expect_err("bad sequence must fail");
    let _ = std::fs::remove_file(&path);
    assert!(error.to_string().contains("expected 1"));
}

#[test]
fn inconsistent_evidence_and_gpu_maxima_are_rejected() {
    let records = read_jsonl(&fixture_path()).expect("fixture should parse");
    let mut game = records[1].clone();
    game.foreground.allowlist_match = false;
    assert!(game.to_signal_sample().is_err());

    let mut gpu = records[0].clone();
    gpu.gpu_engine_utilization_basis_points
        .insert("other".to_string(), 2_000);
    assert!(gpu.to_signal_sample().is_err());

    let mut schema = records[0].clone();
    schema.schema_version = 99;
    assert!(schema.to_signal_sample().is_err());
}

#[test]
fn non_monotonic_and_empty_replays_are_rejected() {
    let mut records = read_jsonl(&fixture_path()).expect("fixture should parse");
    records.truncate(2);
    records[0].monotonic_ms = 2_000;
    records[1].monotonic_ms = 1_000;
    let error = replay_records(&records, PolicyConfig::default())
        .expect_err("backwards timestamps must fail");
    assert!(matches!(
        error,
        BenchError::Replay(PolicyError::NonMonotonicTime { .. })
    ));
    assert!(replay_records(&[], PolicyConfig::default()).is_err());
}
