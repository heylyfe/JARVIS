use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use resource_engine::{PolicyConfig, PolicyOutput, ReplayEvent, StateTransition};
use serde::{Deserialize, Serialize};

use crate::error::{BenchError, Result};
use crate::model::{AdapterRecord, BenchRecord, JSONL_SCHEMA_VERSION};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorRecord {
    pub schema_version: u32,
    pub sequence: u64,
    pub monotonic_ms: u64,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum JsonlRecord {
    Sample(Box<BenchRecord>),
    Error(ErrorRecord),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayReport {
    pub outputs: Vec<PolicyOutput>,
    pub transitions: Vec<StateTransition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DirectiveRecord {
    pub directive_id: u64,
    pub state: String,
    pub issued_at_monotonic_ms: u64,
    pub expires_at_monotonic_ms: u64,
    pub max_background_scan_percent: u8,
    pub max_private_commit_bytes: u64,
    pub max_total_gpu_bytes: u64,
    pub max_local_gpu_bytes: Option<u64>,
    pub max_non_local_gpu_bytes: Option<u64>,
    pub residency_tier: String,
    pub residency_action: String,
    pub allow_specialist_load: bool,
    pub cancel_in_flight: bool,
    pub grace_deadline_monotonic_ms: Option<u64>,
}

impl From<&PolicyOutput> for DirectiveRecord {
    fn from(output: &PolicyOutput) -> Self {
        let directive = &output.directive;
        Self {
            directive_id: directive.directive_id,
            state: format!("{:?}", directive.state),
            issued_at_monotonic_ms: directive.issued_at.as_millis() as u64,
            expires_at_monotonic_ms: directive.expires_at.as_millis() as u64,
            max_background_scan_percent: directive.max_background_scan_percent,
            max_private_commit_bytes: directive.max_private_commit_bytes,
            max_total_gpu_bytes: directive.max_total_gpu_bytes,
            max_local_gpu_bytes: directive.max_local_gpu_bytes,
            max_non_local_gpu_bytes: directive.max_non_local_gpu_bytes,
            residency_tier: format!("{:?}", directive.residency_tier),
            residency_action: format!("{:?}", directive.residency_action),
            allow_specialist_load: directive.allow_specialist_load,
            cancel_in_flight: directive.cancel_in_flight,
            grace_deadline_monotonic_ms: directive
                .grace_deadline_at
                .map(|deadline| deadline.as_millis() as u64),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TransitionRecord {
    pub monotonic_ms: u64,
    pub from: Option<String>,
    pub to: String,
    pub reason: String,
    pub directive: DirectiveRecord,
}

pub type ActionCount = BTreeMap<String, u64>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplaySummary {
    pub schema_version: u32,
    pub input: String,
    pub sample_count: usize,
    pub directive_count: usize,
    pub transition_count: usize,
    pub final_state: Option<String>,
    pub action_counts: ActionCount,
    pub transitions: Vec<TransitionRecord>,
}

impl ReplaySummary {
    pub fn from_report(input: &str, report: &ReplayReport) -> Self {
        let mut action_counts = ActionCount::new();
        let mut transitions = Vec::new();
        for output in &report.outputs {
            *action_counts
                .entry(format!("{:?}", output.directive.residency_action))
                .or_default() += 1;
            if let Some(transition) = output.transition {
                transitions.push(TransitionRecord {
                    monotonic_ms: transition.at.as_millis() as u64,
                    from: transition.from.map(|state| format!("{state:?}")),
                    to: format!("{:?}", transition.to),
                    reason: format!("{:?}", transition.reason),
                    directive: DirectiveRecord::from(output),
                });
            }
        }
        Self {
            schema_version: JSONL_SCHEMA_VERSION,
            input: input.to_string(),
            sample_count: report.outputs.len(),
            directive_count: report.outputs.len(),
            transition_count: transitions.len(),
            final_state: report
                .outputs
                .last()
                .map(|output| format!("{:?}", output.state)),
            action_counts,
            transitions,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PressureSummary {
    pub requested_bytes: usize,
    pub cap_bytes: usize,
    pub released: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RecordingSummary {
    pub schema_version: u32,
    pub jsonl_path: String,
    pub sample_count: usize,
    pub sensor_warning_count: usize,
    pub started_unix_ms: i64,
    pub ended_unix_ms: i64,
    pub duration_monotonic_ms: u64,
    pub adapter: Option<AdapterRecord>,
    pub allowlist_entries: usize,
    pub idle_timeout_seconds: u64,
    pub pressure: Option<PressureSummary>,
    pub replay: Option<ReplaySummary>,
    pub replay_error: Option<String>,
}

pub fn write_envelope<W: Write>(writer: &mut W, record: &JsonlRecord) -> Result<()> {
    serde_json::to_writer(&mut *writer, record)?;
    writer.write_all(b"\n")?;
    Ok(())
}

pub fn write_jsonl(path: &Path, records: &[BenchRecord]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    for record in records {
        write_envelope(&mut writer, &JsonlRecord::Sample(Box::new(record.clone())))?;
    }
    writer.flush()?;
    Ok(())
}

pub fn read_jsonl(path: &Path) -> Result<Vec<BenchRecord>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut records = Vec::new();
    let mut expected_sequence = 1;
    for (index, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let envelope: JsonlRecord = serde_json::from_str(&line)
            .map_err(|error| BenchError::InvalidRecord(format!("line {}: {error}", index + 1)))?;
        match envelope {
            JsonlRecord::Sample(record) => {
                if record.sequence != expected_sequence {
                    return Err(BenchError::InvalidRecord(format!(
                        "line {} has sequence {}, expected {expected_sequence}",
                        index + 1,
                        record.sequence
                    )));
                }
                expected_sequence += 1;
                records.push(*record);
            }
            JsonlRecord::Error(error) => {
                return Err(BenchError::InvalidRecord(format!(
                    "recorded sensor error at sequence {}: {}",
                    error.sequence, error.error
                )));
            }
        }
    }
    Ok(records)
}

pub fn replay_records(records: &[BenchRecord], config: PolicyConfig) -> Result<ReplayReport> {
    if records.is_empty() {
        return Err(BenchError::InvalidRecord(
            "cannot replay an empty recording".to_string(),
        ));
    }
    let events = records
        .iter()
        .map(|record| Ok(ReplayEvent::new(record.to_signal_sample()?)))
        .collect::<Result<Vec<_>>>()?;
    let report = resource_engine::run_replay(config, events)?;
    Ok(ReplayReport {
        outputs: report.outputs,
        transitions: report.transitions,
    })
}

pub fn replay_file(path: &Path, config: PolicyConfig) -> Result<ReplaySummary> {
    let records = read_jsonl(path)?;
    let report = replay_records(&records, config)?;
    Ok(ReplaySummary::from_report(&path.to_string_lossy(), &report))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writer.flush()?;
    Ok(())
}
