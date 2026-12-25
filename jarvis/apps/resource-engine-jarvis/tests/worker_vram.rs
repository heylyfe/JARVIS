use std::time::Duration;

use resource_engine::{PolicyConfig, SensorError, SensorSource, SignalSample};
use resource_engine_bench::{read_jsonl, replay_records, BenchRecord, JsonlRecord};
use resource_engine_jarvis::{WorkerExportStatus, WorkerSensor, WorkerSensorExporter};

struct FakeSensor {
    next: Option<Result<Option<SignalSample>, SensorError>>,
    record: Option<BenchRecord>,
    error: Option<String>,
}

impl SensorSource for FakeSensor {
    fn next_sample(&mut self) -> Result<Option<SignalSample>, SensorError> {
        self.next.take().unwrap_or(Ok(None))
    }
}

impl WorkerSensor for FakeSensor {
    fn last_record(&self) -> Option<&BenchRecord> {
        self.record.as_ref()
    }

    fn last_error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

fn fixture_record() -> BenchRecord {
    let line = include_str!("../../../../shared/apps/resource-engine-bench/tests/fixtures/session.jsonl")
        .lines()
        .next()
        .unwrap();
    match serde_json::from_str::<JsonlRecord>(line).unwrap() {
        JsonlRecord::Sample(record) => *record,
        JsonlRecord::Error(_) => panic!("fixture must start with a sample"),
    }
}

fn current_process_name() -> String {
    std::env::current_exe()
        .unwrap()
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn measured_sensor() -> (FakeSensor, BenchRecord) {
    let mut record = fixture_record();
    record.sequence = 1;
    record.gpu_memory.process_id = std::process::id();
    record.gpu_memory.process_name = current_process_name();
    let sample = record.to_signal_sample().unwrap();
    (
        FakeSensor {
            next: Some(Ok(Some(sample))),
            record: Some(record.clone()),
            error: None,
        },
        record,
    )
}

fn temp_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "resource-engine-jarvis-{label}-{}.jsonl",
        std::process::id()
    ))
}

#[test]
fn measured_worker_jsonl_round_trips_through_bench_replay() {
    let (sensor, expected) = measured_sensor();
    let mut exporter = WorkerSensorExporter::new(sensor);
    let mut jsonl = Vec::new();
    let report = exporter
        .export_next_at(&mut jsonl, Duration::from_secs(1))
        .unwrap();
    assert_eq!(report.status, WorkerExportStatus::Measured);
    assert_eq!(report.sequence, 1);

    let path = temp_path("measured");
    std::fs::write(&path, &jsonl).unwrap();
    let records = read_jsonl(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].gpu_memory.process_id, std::process::id());
    assert_eq!(
        records[0].gpu_memory.process_name,
        expected.gpu_memory.process_name
    );
    let replay = replay_records(&records, PolicyConfig::default()).unwrap();
    assert_eq!(replay.outputs.len(), 1);
}

#[test]
fn sensor_failure_writes_not_measured_and_bench_rejects_partial_replay() {
    let sensor = FakeSensor {
        next: Some(Err(SensorError::Unavailable)),
        record: None,
        error: Some("DXGI unavailable".to_string()),
    };
    let mut exporter = WorkerSensorExporter::new(sensor);
    let mut jsonl = Vec::new();
    let report = exporter
        .export_next_at(&mut jsonl, Duration::from_secs(1))
        .unwrap();
    assert_eq!(report.status, WorkerExportStatus::NotMeasured);
    match serde_json::from_slice::<JsonlRecord>(&jsonl).unwrap() {
        JsonlRecord::Error(record) => {
            assert!(record.error.starts_with("not measured:"));
            assert!(record.error.contains("DXGI unavailable"));
        }
        JsonlRecord::Sample(_) => panic!("unavailable sensor produced a measured sample"),
    }

    let path = temp_path("unavailable");
    std::fs::write(&path, &jsonl).unwrap();
    let error = read_jsonl(&path).unwrap_err().to_string();
    std::fs::remove_file(&path).unwrap();
    assert!(error.contains("not measured"));
}

#[test]
fn process_identity_mismatch_is_never_exported_as_worker_measurement() {
    let (mut sensor, _) = measured_sensor();
    sensor.record.as_mut().unwrap().gpu_memory.process_id += 1;
    let mut exporter = WorkerSensorExporter::new(sensor);
    let mut jsonl = Vec::new();
    let report = exporter
        .export_next_at(&mut jsonl, Duration::from_secs(1))
        .unwrap();
    assert_eq!(report.status, WorkerExportStatus::NotMeasured);
    match serde_json::from_slice::<JsonlRecord>(&jsonl).unwrap() {
        JsonlRecord::Error(record) => assert!(record.error.contains("identity mismatch")),
        JsonlRecord::Sample(_) => panic!("mismatched process identity was accepted"),
    }
}
