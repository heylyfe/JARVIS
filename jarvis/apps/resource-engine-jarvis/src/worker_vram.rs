use std::{
    io::Write,
    time::{Duration, Instant},
};

use resource_engine::SensorSource;
pub use resource_engine_bench::sensors::SensorOptions;
use resource_engine_bench::{
    sensors::WindowsSensorSource, write_envelope, BenchError, BenchRecord, ErrorRecord,
    JsonlRecord, JSONL_SCHEMA_VERSION,
};

pub type WindowsWorkerExporter = WorkerSensorExporter<WindowsSensorSource>;

pub fn windows_worker_exporter(options: SensorOptions) -> Result<WindowsWorkerExporter, String> {
    WindowsSensorSource::new(options).map(WorkerSensorExporter::new)
}

pub trait WorkerSensor: SensorSource {
    fn last_record(&self) -> Option<&BenchRecord>;
    fn last_error(&self) -> Option<&str>;
}

impl WorkerSensor for WindowsSensorSource {
    fn last_record(&self) -> Option<&BenchRecord> {
        WindowsSensorSource::last_record(self)
    }

    fn last_error(&self) -> Option<&str> {
        WindowsSensorSource::last_error(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerExportStatus {
    Measured,
    NotMeasured,
    NoSample,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerExportReport {
    pub status: WorkerExportStatus,
    pub sequence: u64,
    pub monotonic: Duration,
}

pub struct WorkerSensorExporter<S> {
    sensor: S,
    started: Instant,
    sequence: u64,
    process_id: u32,
    process_name: String,
}

impl<S: WorkerSensor> WorkerSensorExporter<S> {
    pub fn new(sensor: S) -> Self {
        Self {
            sensor,
            started: Instant::now(),
            sequence: 0,
            process_id: std::process::id(),
            process_name: current_process_name(),
        }
    }

    pub fn export_next<W: Write>(
        &mut self,
        writer: &mut W,
    ) -> Result<WorkerExportReport, BenchError> {
        let monotonic = self.started.elapsed();
        self.export_next_at(writer, monotonic)
    }

    pub fn export_next_at<W: Write>(
        &mut self,
        writer: &mut W,
        monotonic: Duration,
    ) -> Result<WorkerExportReport, BenchError> {
        let sequence = self.sequence.saturating_add(1);
        match self.sensor.next_sample() {
            Ok(Some(_)) => {
                let validation = self.validated_record(sequence);
                match validation {
                    Ok(record) => {
                        write_envelope(writer, &JsonlRecord::Sample(Box::new(record)))?;
                        self.sequence = sequence;
                        Ok(WorkerExportReport {
                            status: WorkerExportStatus::Measured,
                            sequence,
                            monotonic,
                        })
                    }
                    Err(reason) => self.write_unavailable(writer, sequence, monotonic, &reason),
                }
            }
            Ok(None) => Ok(WorkerExportReport {
                status: WorkerExportStatus::NoSample,
                sequence: self.sequence,
                monotonic,
            }),
            Err(error) => {
                let reason = match self.sensor.last_error() {
                    Some(detail) => format!("{error}: {detail}"),
                    None => error.to_string(),
                };
                self.write_unavailable(writer, sequence, monotonic, &reason)
            }
        }
    }

    pub fn process_id(&self) -> u32 {
        self.process_id
    }

    pub fn process_name(&self) -> &str {
        &self.process_name
    }

    pub fn sensor(&self) -> &S {
        &self.sensor
    }

    pub fn into_inner(self) -> S {
        self.sensor
    }

    fn validated_record(&self, sequence: u64) -> Result<BenchRecord, String> {
        let record = self
            .sensor
            .last_record()
            .cloned()
            .ok_or_else(|| "sensor returned a sample without its JSONL record".to_string())?;
        if record.sequence != sequence {
            return Err(format!(
                "sensor sequence {} does not match exporter sequence {sequence}",
                record.sequence
            ));
        }
        if record.gpu_memory.process_id != self.process_id
            || !record
                .gpu_memory
                .process_name
                .eq_ignore_ascii_case(&self.process_name)
        {
            return Err(format!(
                "DXGI process identity mismatch: exporter is {}/{} but record is {}/{}",
                self.process_id,
                self.process_name,
                record.gpu_memory.process_id,
                record.gpu_memory.process_name
            ));
        }
        record
            .to_signal_sample()
            .map_err(|error| format!("invalid worker sample: {error}"))?;
        Ok(record)
    }

    fn write_unavailable<W: Write>(
        &mut self,
        writer: &mut W,
        sequence: u64,
        monotonic: Duration,
        reason: &str,
    ) -> Result<WorkerExportReport, BenchError> {
        write_not_measured(writer, sequence, monotonic, reason)?;
        self.sequence = sequence;
        Ok(WorkerExportReport {
            status: WorkerExportStatus::NotMeasured,
            sequence,
            monotonic,
        })
    }
}

pub fn write_not_measured<W: Write>(
    writer: &mut W,
    sequence: u64,
    monotonic: Duration,
    reason: &str,
) -> Result<(), BenchError> {
    let reason = reason.chars().take(512).collect::<String>();
    write_envelope(
        writer,
        &JsonlRecord::Error(ErrorRecord {
            schema_version: JSONL_SCHEMA_VERSION,
            sequence,
            monotonic_ms: monotonic.as_millis() as u64,
            error: format!("not measured: {reason}"),
        }),
    )
}

fn current_process_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "unknown".to_string())
}
