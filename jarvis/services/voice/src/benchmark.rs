use crate::asr::AsrProvider;
use crate::audio::{AudioData, CancellationToken};
use crate::contract::{Language, TtsRequest};
use crate::error::{VoiceError, VoiceResult};
use crate::resources::{
    ProcessSample, ResourceUsage, clock_ticks, cpu_ticks_to_ms, process_high_water_mark,
    sample_process_tree,
};
use crate::tts::TtsProvider;
use crate::vad::{AudioSegment, SegmentEndReason};
use crate::wake_word::WakeWordDetector;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const BENCHMARK_SCHEMA_VERSION: &str = "1.0.0";

pub fn duration_to_ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}
pub const CORPUS_SCHEMA_VERSION: &str = "1.0.0";

fn default_accuracy() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CorpusManifest {
    pub schema_version: String,
    pub description: String,
    pub samples: Vec<CorpusSample>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CorpusSample {
    pub id: String,
    pub language: Language,
    pub audio: PathBuf,
    #[serde(default)]
    pub reference: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default = "default_accuracy")]
    pub accuracy_evaluable: bool,
    #[serde(default)]
    pub wake_word: Option<String>,
    #[serde(default)]
    pub expected_wake: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BenchmarkOptions {
    pub repetitions: usize,
    pub warmup: usize,
    pub sample_rate: u32,
    pub include_transcripts: bool,
    pub voice: Option<String>,
}

impl Default for BenchmarkOptions {
    fn default() -> Self {
        Self {
            repetitions: 5,
            warmup: 1,
            sample_rate: 16_000,
            include_transcripts: false,
            voice: None,
        }
    }
}

impl BenchmarkOptions {
    pub fn validate(&self) -> VoiceResult<()> {
        if self.repetitions == 0 || self.sample_rate == 0 {
            return Err(VoiceError::InvalidConfig(
                "benchmark repetitions and sample rate must be positive".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HardwareReport {
    pub operating_system: String,
    pub architecture: String,
    pub logical_cores: usize,
    pub cpu_model: Option<String>,
    pub total_memory_bytes: Option<u64>,
    pub rustc_version: Option<String>,
    pub gpu_model: Option<String>,
    pub gpu_collection: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelFileReport {
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderReport {
    pub name: String,
    pub kind: String,
    pub configuration: serde_json::Value,
    pub models: Vec<ModelFileReport>,
    pub total_model_bytes: u64,
    pub hardware: HardwareReport,
    pub trials: Vec<TrialReport>,
    pub aggregate: AggregateReport,
}

impl ProviderReport {
    pub fn new(
        name: impl Into<String>,
        kind: impl Into<String>,
        configuration: serde_json::Value,
        models: Vec<ModelFileReport>,
        hardware: HardwareReport,
    ) -> Self {
        let total_model_bytes = models.iter().map(|model| model.bytes).sum();
        Self {
            name: name.into(),
            kind: kind.into(),
            configuration,
            models,
            total_model_bytes,
            hardware,
            trials: Vec::new(),
            aggregate: AggregateReport::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApplicationReport {
    pub name: String,
    pub version: String,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CorpusSampleReport {
    pub id: String,
    pub language: Language,
    pub audio: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    pub license: String,
    pub source_url: Option<String>,
    pub accuracy_evaluable: bool,
    pub wake_word: Option<String>,
    pub expected_wake: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub schema_version: String,
    pub application: ApplicationReport,
    pub created_at_unix_ms: u128,
    pub measurement_kind: String,
    pub corpus_sha256: String,
    pub corpus_samples: Vec<CorpusSampleReport>,
    pub notes: Vec<String>,
    pub providers: Vec<ProviderReport>,
}

impl BenchmarkReport {
    pub fn new(corpus_sha256: String, notes: Vec<String>) -> Self {
        Self {
            schema_version: BENCHMARK_SCHEMA_VERSION.to_string(),
            application: ApplicationReport {
                name: env!("CARGO_PKG_NAME").to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                features: [
                    ("native-audio", cfg!(feature = "native-audio")),
                    ("corpus-codecs", cfg!(feature = "corpus-codecs")),
                ]
                .into_iter()
                .filter(|(_, enabled)| *enabled)
                .map(|(name, _)| name.to_string())
                .collect(),
            },
            created_at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            measurement_kind: "measured".to_string(),
            corpus_sha256,
            corpus_samples: Vec::new(),
            notes,
            providers: Vec::new(),
        }
    }

    pub fn record_corpus(&mut self, corpus: &CorpusManifest) -> VoiceResult<()> {
        self.corpus_samples = corpus
            .samples
            .iter()
            .map(|sample| {
                Ok(CorpusSampleReport {
                    id: sample.id.clone(),
                    language: sample.language,
                    audio: sample.audio.clone(),
                    bytes: fs::metadata(&sample.audio)?.len(),
                    sha256: match &sample.sha256 {
                        Some(hash) => hash.clone(),
                        None => file_sha256(&sample.audio)?,
                    },
                    license: sample.license.clone(),
                    source_url: sample.source_url.clone(),
                    accuracy_evaluable: sample.accuracy_evaluable,
                    wake_word: sample.wake_word.clone(),
                    expected_wake: sample.expected_wake,
                })
            })
            .collect::<VoiceResult<Vec<_>>>()?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrialStatus {
    Measured,
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrialReport {
    pub sample_id: String,
    pub language: Language,
    pub repetition: usize,
    pub status: TrialStatus,
    pub wall_time_ms: Option<f64>,
    pub first_partial_ms: Option<f64>,
    pub audio_duration_ms: Option<u64>,
    pub real_time_factor: Option<f64>,
    pub wer: Option<f64>,
    pub exact_match: Option<bool>,
    pub wake_expected: Option<bool>,
    pub wake_detected: Option<bool>,
    pub false_accept: Option<bool>,
    pub false_reject: Option<bool>,
    pub transcript: Option<String>,
    pub error: Option<String>,
    pub resources: ResourceUsage,
}

impl TrialReport {
    fn new(sample: &CorpusSample, repetition: usize) -> Self {
        Self {
            sample_id: sample.id.clone(),
            language: sample.language,
            repetition,
            status: TrialStatus::Measured,
            wall_time_ms: None,
            first_partial_ms: None,
            audio_duration_ms: None,
            real_time_factor: None,
            wer: None,
            exact_match: None,
            wake_expected: None,
            wake_detected: None,
            false_accept: None,
            false_reject: None,
            transcript: None,
            error: None,
            resources: ResourceUsage::unavailable("not_collected"),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AggregateReport {
    pub measured_trials: usize,
    pub error_trials: usize,
    pub wall_time_ms_p50: Option<f64>,
    pub wall_time_ms_p95: Option<f64>,
    pub first_partial_ms_p50: Option<f64>,
    pub first_partial_ms_p95: Option<f64>,
    pub mean_wer: Option<f64>,
    pub exact_match_rate: Option<f64>,
    pub mean_real_time_factor: Option<f64>,
    pub max_peak_rss_bytes_sampled: Option<u64>,
    pub total_cpu_time_ms_sampled: Option<u64>,
    pub false_accept_rate: Option<f64>,
    pub false_reject_rate: Option<f64>,
}

pub fn load_corpus(path: impl AsRef<Path>) -> VoiceResult<CorpusManifest> {
    let path = path.as_ref();
    let bytes = fs::read(path)?;
    let mut corpus: CorpusManifest = serde_json::from_slice(&bytes)
        .map_err(|error| VoiceError::InvalidConfig(format!("invalid corpus JSON: {error}")))?;
    if corpus.schema_version != CORPUS_SCHEMA_VERSION {
        return Err(VoiceError::InvalidConfig(format!(
            "unsupported corpus schema {}",
            corpus.schema_version
        )));
    }
    if corpus.samples.is_empty() {
        return Err(VoiceError::InvalidConfig(
            "corpus contains no samples".to_string(),
        ));
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    for sample in &mut corpus.samples {
        if sample.id.trim().is_empty() {
            return Err(VoiceError::InvalidConfig(
                "corpus sample id is empty".to_string(),
            ));
        }
        if sample.audio.is_relative() {
            sample.audio = parent.join(&sample.audio);
        }
        let metadata = fs::metadata(&sample.audio).map_err(|error| {
            VoiceError::InvalidConfig(format!(
                "cannot access {}: {error}",
                sample.audio.display()
            ))
        })?;
        if !metadata.is_file() {
            return Err(VoiceError::InvalidConfig(format!(
                "corpus audio is not a file: {}",
                sample.audio.display()
            )));
        }
        if sample.license.trim().is_empty() || sample.license.starts_with("REPLACE_") {
            return Err(VoiceError::InvalidConfig(format!(
                "sample {} requires a verified license",
                sample.id
            )));
        }
        if sample.accuracy_evaluable && sample.reference.trim().is_empty() {
            return Err(VoiceError::InvalidConfig(format!(
                "sample {} has no reference transcript",
                sample.id
            )));
        }
        if sample.expected_wake.is_some() && sample.wake_word.is_none() {
            return Err(VoiceError::InvalidConfig(format!(
                "wake sample {} has no wake_word label",
                sample.id
            )));
        }
        let expected = sample.sha256.clone();
        let actual = file_sha256(&sample.audio)?;
        if let Some(expected) = expected {
            if !actual.eq_ignore_ascii_case(&expected) {
                return Err(VoiceError::InvalidConfig(format!(
                    "SHA-256 mismatch for {}: expected {expected}, got {actual}",
                    sample.audio.display()
                )));
            }
        }
        sample.sha256 = Some(actual);
    }
    Ok(corpus)
}

pub fn file_sha256(path: impl AsRef<Path>) -> VoiceResult<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn model_report(paths: &[PathBuf]) -> VoiceResult<Vec<ModelFileReport>> {
    let mut seen = HashSet::new();
    paths
        .iter()
        .filter(|path| seen.insert((*path).clone()))
        .map(|path| {
            let metadata = fs::metadata(path)?;
            if !metadata.is_file() {
                return Err(VoiceError::InvalidConfig(format!(
                    "model path is not a file: {}",
                    path.display()
                )));
            }
            Ok(ModelFileReport {
                path: path.clone(),
                bytes: metadata.len(),
                sha256: file_sha256(path)?,
            })
        })
        .collect()
}

pub fn hardware_report(gpu_model: Option<String>) -> HardwareReport {
    HardwareReport {
        operating_system: std::env::consts::OS.to_string(),
        architecture: std::env::consts::ARCH.to_string(),
        logical_cores: std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1),
        cpu_model: linux_cpu_model(),
        total_memory_bytes: linux_total_memory(),
        rustc_version: rustc_version(),
        gpu_collection: if gpu_model.is_some() {
            "manual_metadata_only".to_string()
        } else {
            "not_collected".to_string()
        },
        gpu_model,
    }
}

fn rustc_version() -> Option<String> {
    let output = std::process::Command::new("rustc")
        .arg("--version")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}

pub fn benchmark_asr(
    provider: &dyn AsrProvider,
    corpus: &CorpusManifest,
    options: &BenchmarkOptions,
    mut report: ProviderReport,
) -> VoiceResult<ProviderReport> {
    options.validate()?;
    for (sample_index, sample) in corpus.samples.iter().enumerate() {
        let segment = load_segment(sample, sample_index, options.sample_rate)?;
        for _ in 0..options.warmup {
            provider.transcribe(
                &segment,
                sample.language,
                &CancellationToken::new(),
                &mut |_| {},
            )?;
        }
        for repetition in 1..=options.repetitions {
            let mut trial = TrialReport::new(sample, repetition);
            let audio_duration_ms = segment.duration_ms();
            trial.audio_duration_ms = Some(audio_duration_ms);
            let before = sample_process_tree(std::process::id());
            let started = Instant::now();
            let mut first_partial_ms = None;
            let mut on_partial = |transcription: crate::contract::Transcription| {
                if first_partial_ms.is_none() && !transcription.text.trim().is_empty() {
                    first_partial_ms = Some(duration_to_ms(started.elapsed()));
                }
            };
            let result = provider.transcribe(
                &segment,
                sample.language,
                &CancellationToken::new(),
                &mut on_partial,
            );
            let wall_time_ms = duration_to_ms(started.elapsed());
            let after = sample_process_tree(std::process::id());
            trial.wall_time_ms = Some(wall_time_ms);
            trial.first_partial_ms = first_partial_ms;
            if audio_duration_ms > 0 {
                trial.real_time_factor = Some(wall_time_ms / audio_duration_ms as f64);
            }
            trial.resources = provider
                .last_resource_usage()
                .unwrap_or_else(|| current_resources(before, after));
            match result {
                Ok(transcription) => {
                    if sample.accuracy_evaluable {
                        trial.wer = word_error_rate(&sample.reference, &transcription.text);
                        trial.exact_match = Some(
                            normalized_words(&sample.reference)
                                == normalized_words(&transcription.text),
                        );
                    }
                    if options.include_transcripts {
                        trial.transcript = Some(transcription.text);
                    }
                }
                Err(error) => {
                    trial.status = TrialStatus::Error;
                    trial.error = Some(error.to_string());
                }
            }
            report.trials.push(trial);
        }
    }
    report.aggregate = aggregate(&report.trials);
    Ok(report)
}

pub fn benchmark_tts(
    provider: &dyn TtsProvider,
    corpus: &CorpusManifest,
    options: &BenchmarkOptions,
    mut report: ProviderReport,
) -> VoiceResult<ProviderReport> {
    options.validate()?;
    for (index, sample) in corpus.samples.iter().enumerate() {
        for warmup in 0..options.warmup {
            let request = tts_request(sample, index, warmup, options)?;
            provider.synthesize(&request, &CancellationToken::new())?;
        }
        for repetition in 1..=options.repetitions {
            let mut trial = TrialReport::new(sample, repetition);
            let request = tts_request(sample, index, repetition, options)?;
            let before = sample_process_tree(std::process::id());
            let started = Instant::now();
            let result = provider.synthesize(&request, &CancellationToken::new());
            let wall_time_ms = duration_to_ms(started.elapsed());
            let after = sample_process_tree(std::process::id());
            trial.wall_time_ms = Some(wall_time_ms);
            trial.resources = provider
                .last_resource_usage()
                .unwrap_or_else(|| current_resources(before, after));
            match result {
                Ok(audio) => {
                    let duration_ms = audio.duration_ms();
                    trial.audio_duration_ms = Some(duration_ms);
                    if duration_ms > 0 {
                        trial.real_time_factor = Some(wall_time_ms / duration_ms as f64);
                    }
                }
                Err(error) => {
                    trial.status = TrialStatus::Error;
                    trial.error = Some(error.to_string());
                }
            }
            report.trials.push(trial);
        }
    }
    report.aggregate = aggregate(&report.trials);
    Ok(report)
}

pub fn benchmark_wake_word(
    detector: &mut dyn WakeWordDetector,
    corpus: &CorpusManifest,
    options: &BenchmarkOptions,
    mut report: ProviderReport,
) -> VoiceResult<ProviderReport> {
    options.validate()?;
    for (sample_index, sample) in corpus.samples.iter().enumerate() {
        if sample.expected_wake.is_none() {
            continue;
        }
        let segment = load_segment(sample, sample_index, 16_000)?;
        for _ in 0..options.warmup {
            let trial = run_wake_trial(detector, sample, &segment, 0);
            if trial.status == TrialStatus::Error {
                return Err(VoiceError::WakeWord(
                    trial.error.unwrap_or_else(|| "warmup failed".to_string()),
                ));
            }
        }
        for repetition in 1..=options.repetitions {
            let trial = run_wake_trial(detector, sample, &segment, repetition);
            report.trials.push(trial);
        }
        detector.reset();
    }
    if report.trials.is_empty() {
        return Err(VoiceError::InvalidConfig(
            "wake-word benchmark requires samples with expected_wake labels".to_string(),
        ));
    }
    report.aggregate = aggregate(&report.trials);
    Ok(report)
}

fn run_wake_trial(
    detector: &mut dyn WakeWordDetector,
    sample: &CorpusSample,
    segment: &AudioSegment,
    repetition: usize,
) -> TrialReport {
    let mut trial = TrialReport::new(sample, repetition);
    let audio_duration_ms = segment.duration_ms();
    trial.audio_duration_ms = Some(audio_duration_ms);
    detector.reset();
    let before = sample_process_tree(std::process::id());
    let started = Instant::now();
    let mut detected = false;
    let mut failure = None;
    for chunk in segment.samples.chunks(480) {
        let audio = AudioData::mono(chunk.to_vec(), 16_000);
        match detector.process(&audio, &CancellationToken::new()) {
            Ok(detections) => {
                if detections.iter().any(|detection| {
                    sample
                        .wake_word
                        .as_ref()
                        .is_none_or(|expected| detection.name == *expected)
                }) {
                    detected = true;
                }
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    let wall_time_ms = duration_to_ms(started.elapsed());
    let after = sample_process_tree(std::process::id());
    let expected = sample.expected_wake.unwrap_or(false);
    trial.wall_time_ms = Some(wall_time_ms);
    if audio_duration_ms > 0 {
        trial.real_time_factor = Some(wall_time_ms / audio_duration_ms as f64);
    }
    trial.resources = current_resources(before, after);
    trial.wake_expected = Some(expected);
    trial.wake_detected = Some(detected);
    trial.false_accept = Some(!expected && detected);
    trial.false_reject = Some(expected && !detected);
    if let Some(error) = failure {
        trial.status = TrialStatus::Error;
        trial.error = Some(error.to_string());
    }
    trial
}

fn tts_request(
    sample: &CorpusSample,
    index: usize,
    repetition: usize,
    options: &BenchmarkOptions,
) -> VoiceResult<TtsRequest> {
    if sample.reference.trim().is_empty() {
        return Err(VoiceError::InvalidConfig(format!(
            "TTS sample {} has empty text",
            sample.id
        )));
    }
    if sample.language == Language::Auto {
        return Err(VoiceError::InvalidConfig(format!(
            "TTS sample {} must have an explicit language",
            sample.id
        )));
    }
    let mut request = TtsRequest::new(
        ((index + 1) * 1_000_000 + repetition) as u64,
        sample.reference.clone(),
        sample.language,
    );
    request.voice = options.voice.clone();
    request.interrupt_previous = false;
    Ok(request)
}

fn load_segment(
    sample: &CorpusSample,
    index: usize,
    sample_rate: u32,
) -> VoiceResult<AudioSegment> {
    let audio = AudioData::read(&sample.audio)?.resampled(sample_rate)?;
    let samples = audio.to_mono();
    let frames = samples.len() as u64;
    Ok(AudioSegment {
        id: index as u64 + 1,
        samples,
        sample_rate,
        start_sample: 0,
        end_sample: frames,
        reason: SegmentEndReason::EndOfStream,
    })
}

fn current_resources(before: Option<ProcessSample>, after: Option<ProcessSample>) -> ResourceUsage {
    let mut usage = ResourceUsage::unavailable("current-process-tree-before-after");
    if let Some(before) = before {
        usage.rss_before_bytes = before.rss_bytes;
    }
    if let Some(after) = after {
        usage.rss_after_bytes = after.rss_bytes;
        usage.peak_rss_bytes_sampled = match (before.and_then(|sample| sample.rss_bytes), after.rss_bytes) {
            (Some(before), Some(after)) => Some(before.max(after)),
            (None, Some(after)) => Some(after),
            (Some(before), None) => Some(before),
            (None, None) => None,
        };
        usage.process_high_water_mark_bytes = process_high_water_mark(std::process::id());
        usage.cpu_time_ms_sampled = match (
            before.and_then(|sample| sample.cpu_ticks),
            after.cpu_ticks,
        ) {
            (Some(before), Some(after)) => cpu_ticks_to_ms(after.saturating_sub(before)),
            _ => None,
        };
        usage.sample_count = 2;
        usage.cpu_tick_hz = clock_ticks();
    }
    usage
}

fn aggregate(trials: &[TrialReport]) -> AggregateReport {
    let measured: Vec<&TrialReport> = trials
        .iter()
        .filter(|trial| trial.status == TrialStatus::Measured)
        .collect();
    let wall = values(&measured, |trial| trial.wall_time_ms);
    let partial = values(&measured, |trial| trial.first_partial_ms);
    let wer = values(&measured, |trial| trial.wer);
    let rtf = values(&measured, |trial| trial.real_time_factor);
    let exact: Vec<f64> = measured
        .iter()
        .filter_map(|trial| trial.exact_match)
        .map(|value| if value { 1.0 } else { 0.0 })
        .collect();
    let negative: Vec<&TrialReport> = measured
        .iter()
        .filter(|trial| trial.wake_expected == Some(false))
        .copied()
        .collect();
    let positive: Vec<&TrialReport> = measured
        .iter()
        .filter(|trial| trial.wake_expected == Some(true))
        .copied()
        .collect();
    let false_accepts = negative
        .iter()
        .filter(|trial| trial.false_accept == Some(true))
        .count();
    let false_rejects = positive
        .iter()
        .filter(|trial| trial.false_reject == Some(true))
        .count();
    let cpu_values: Vec<u64> = measured
        .iter()
        .filter_map(|trial| trial.resources.cpu_time_ms_sampled)
        .collect();
    AggregateReport {
        measured_trials: measured.len(),
        error_trials: trials.len() - measured.len(),
        wall_time_ms_p50: percentile(wall.clone(), 50.0),
        wall_time_ms_p95: percentile(wall, 95.0),
        first_partial_ms_p50: percentile(partial.clone(), 50.0),
        first_partial_ms_p95: percentile(partial, 95.0),
        mean_wer: mean(&wer),
        exact_match_rate: mean(&exact),
        mean_real_time_factor: mean(&rtf),
        max_peak_rss_bytes_sampled: measured
            .iter()
            .filter_map(|trial| trial.resources.peak_rss_bytes_sampled)
            .max(),
        total_cpu_time_ms_sampled: (!cpu_values.is_empty())
            .then(|| cpu_values.iter().sum()),
        false_accept_rate: (!negative.is_empty())
            .then(|| false_accepts as f64 / negative.len() as f64),
        false_reject_rate: (!positive.is_empty())
            .then(|| false_rejects as f64 / positive.len() as f64),
    }
}

fn values(
    trials: &[&TrialReport],
    select: impl Fn(&TrialReport) -> Option<f64>,
) -> Vec<f64> {
    trials.iter().filter_map(|trial| select(trial)).collect()
}

fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

pub fn percentile(mut values: Vec<f64>, percentile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let rank = (percentile.clamp(0.0, 100.0) / 100.0 * values.len() as f64).ceil() as usize;
    values.get(rank.saturating_sub(1).min(values.len() - 1)).copied()
}

pub fn normalized_words(text: &str) -> Vec<String> {
    let mut normalized = String::with_capacity(text.len());
    for character in text.chars().flat_map(char::to_lowercase) {
        if character.is_alphanumeric() || matches!(character, '\'' | '’') {
            normalized.push(character);
        } else {
            normalized.push(' ');
        }
    }
    normalized
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

pub fn word_error_rate(reference: &str, hypothesis: &str) -> Option<f64> {
    let reference = normalized_words(reference);
    if reference.is_empty() {
        return None;
    }
    let hypothesis = normalized_words(hypothesis);
    let mut previous: Vec<usize> = (0..=hypothesis.len()).collect();
    for (row, expected) in reference.iter().enumerate() {
        let mut current = vec![row + 1; hypothesis.len() + 1];
        for (column, actual) in hypothesis.iter().enumerate() {
            let substitution = previous[column] + usize::from(expected != actual);
            let deletion = previous[column + 1] + 1;
            let insertion = current[column] + 1;
            current[column + 1] = substitution.min(deletion).min(insertion);
        }
        previous = current;
    }
    Some(previous[hypothesis.len()] as f64 / reference.len() as f64)
}

#[cfg(target_os = "linux")]
fn linux_cpu_model() -> Option<String> {
    let cpuinfo = fs::read_to_string("/proc/cpuinfo").ok()?;
    cpuinfo
        .lines()
        .find(|line| line.starts_with("model name"))
        .and_then(|line| line.split_once(':'))
        .map(|(_, value)| value.trim().to_string())
}

#[cfg(not(target_os = "linux"))]
fn linux_cpu_model() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
fn linux_total_memory() -> Option<u64> {
    let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
    let line = meminfo.lines().find(|line| line.starts_with("MemTotal:"))?;
    let kb = line
        .split_whitespace()
        .nth(1)?
        .parse::<u64>()
        .ok()?;
    Some(kb.saturating_mul(1024))
}

#[cfg(not(target_os = "linux"))]
fn linux_total_memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Transcription;

    #[test]
    fn wer_counts_insertions_substitutions_and_deletions() {
        assert_eq!(word_error_rate("hello world", "hello there world"), Some(0.5));
        assert_eq!(word_error_rate("hello world", "hello"), Some(0.5));
        assert_eq!(word_error_rate("hello world", "hello world"), Some(0.0));
        assert_eq!(word_error_rate("", "anything"), None);
    }

    #[test]
    fn french_accents_and_apostrophes_are_preserved() {
        assert_eq!(
            normalized_words("L’été, c’est l’explorateur!"),
            vec!["l’été", "c’est", "l’explorateur"]
        );
        assert_eq!(word_error_rate("l’été", "l'ete"), Some(1.0));
    }

    #[test]
    fn percentile_uses_nearest_rank() {
        assert_eq!(percentile(vec![4.0, 1.0, 3.0, 2.0], 50.0), Some(2.0));
        assert_eq!(percentile(vec![4.0, 1.0, 3.0, 2.0], 95.0), Some(4.0));
        let values: Vec<f64> = (1..=10).map(|value| value as f64).collect();
        assert_eq!(percentile(values.clone(), 0.0), Some(1.0));
        assert_eq!(percentile(values.clone(), 50.0), Some(5.0));
        assert_eq!(percentile(values.clone(), 95.0), Some(10.0));
        assert_eq!(percentile(values.clone(), 100.0), Some(10.0));
        assert_eq!(percentile(values.clone(), -1.0), Some(1.0));
        assert_eq!(percentile(values, 101.0), Some(10.0));
        assert_eq!(percentile(Vec::new(), 95.0), None);
    }

    #[test]
    fn duration_conversion_uses_milliseconds_without_unit_scaling_errors() {
        assert!((duration_to_ms(Duration::from_nanos(294)) - 0.000294).abs() < 1e-12);
        assert!((duration_to_ms(Duration::new(1, 234_567_890)) - 1234.56789).abs() < 1e-9);
        assert_eq!(duration_to_ms(Duration::from_micros(2_000)), 2.0);
    }

    #[test]
    fn json_fields_match_their_duration_units_and_aggregate_formulas() {
        let (_directory, path) = corpus_with_license("CC0-1.0");
        let corpus = load_corpus(&path).unwrap();
        let mut trial = TrialReport::new(&corpus.samples[0], 1);
        trial.wall_time_ms = Some(12.5);
        trial.first_partial_ms = Some(3.25);
        trial.audio_duration_ms = Some(1_000);
        trial.real_time_factor = Some(0.0125);
        let value = serde_json::to_value(&trial).unwrap();
        assert_eq!(value["wall_time_ms"], 12.5);
        assert_eq!(value["first_partial_ms"], 3.25);
        assert_eq!(value["audio_duration_ms"], 1_000);
        assert_eq!(value["real_time_factor"], 0.0125);
        assert!(value.get("wall_time_us").is_none());
        assert!(value.get("first_partial_seconds").is_none());
        let aggregate = serde_json::to_value(aggregate(&[trial])).unwrap();
        assert_eq!(aggregate["wall_time_ms_p50"], 12.5);
        assert_eq!(aggregate["wall_time_ms_p95"], 12.5);
        assert_eq!(aggregate["first_partial_ms_p50"], 3.25);
        assert_eq!(aggregate["mean_real_time_factor"], 0.0125);
        let report = serde_json::to_value(BenchmarkReport::new(
            "corpus-hash".to_string(),
            Vec::new(),
        ))
        .unwrap();
        assert!(report["created_at_unix_ms"].is_u64());
        assert!(report.get("created_at_unix_seconds").is_none());
    }

    struct DelayedAsr;

    impl AsrProvider for DelayedAsr {
        fn name(&self) -> &str {
            "delayed-test-asr"
        }

        fn capabilities(&self) -> crate::asr::AsrCapabilities {
            crate::asr::AsrCapabilities {
                offline: true,
                streaming: true,
                word_timestamps: false,
                confidence: false,
            }
        }

        fn supported_languages(&self) -> Vec<Language> {
            vec![Language::English]
        }

        fn transcribe(
            &self,
            segment: &AudioSegment,
            language: Language,
            cancel: &CancellationToken,
            on_partial: &mut dyn FnMut(Transcription),
        ) -> VoiceResult<Transcription> {
            let empty = Transcription::new(
                segment.id,
                String::new(),
                language,
                self.name().to_string(),
            );
            on_partial(empty);
            std::thread::sleep(Duration::from_millis(2));
            cancel.check()?;
            let mut transcription = Transcription::new(
                segment.id,
                "test".to_string(),
                language,
                self.name().to_string(),
            );
            transcription.detected_language = Some(language);
            on_partial(transcription.clone());
            transcription.is_final = true;
            Ok(transcription)
        }
    }

    #[test]
    fn delayed_asr_is_reported_in_milliseconds() {
        let (_directory, path) = corpus_with_license("CC0-1.0");
        let corpus = load_corpus(&path).unwrap();
        let options = BenchmarkOptions {
            repetitions: 1,
            warmup: 0,
            ..BenchmarkOptions::default()
        };
        let report = benchmark_asr(
            &DelayedAsr,
            &corpus,
            &options,
            ProviderReport::new(
                "delayed-test-asr",
                "asr_test",
                serde_json::json!({}),
                Vec::new(),
                hardware_report(None),
            ),
        )
        .unwrap();
        let trial = &report.trials[0];
        assert!(trial.wall_time_ms.unwrap() >= 2.0);
        assert!(trial.first_partial_ms.unwrap() >= 2.0);
        assert_eq!(trial.audio_duration_ms, Some(10));
        assert_eq!(
            trial.real_time_factor,
            Some(trial.wall_time_ms.unwrap() / 10.0)
        );
        assert_eq!(report.aggregate.wall_time_ms_p50, trial.wall_time_ms);
        assert_eq!(report.aggregate.first_partial_ms_p50, trial.first_partial_ms);
        assert_eq!(report.aggregate.mean_real_time_factor, trial.real_time_factor);
    }

    fn corpus_with_license(license: &str) -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("sample.wav");
        AudioData::mono(vec![0.0; 160], 16_000)
            .write_wav(&audio)
            .unwrap();
        let corpus = CorpusManifest {
            schema_version: CORPUS_SCHEMA_VERSION.to_string(),
            description: "test".to_string(),
            samples: vec![CorpusSample {
                id: "sample".to_string(),
                language: Language::English,
                audio: PathBuf::from("sample.wav"),
                reference: "test".to_string(),
                license: license.to_string(),
                source_url: None,
                sha256: None,
                accuracy_evaluable: true,
                wake_word: None,
                expected_wake: None,
            }],
        };
        let path = directory.path().join("corpus.json");
        fs::write(&path, serde_json::to_vec_pretty(&corpus).unwrap()).unwrap();
        (directory, path)
    }

    #[test]
    fn corpus_hashes_are_computed_and_embedded() {
        let (_directory, path) = corpus_with_license("CC0-1.0");
        let corpus = load_corpus(&path).unwrap();
        assert_eq!(corpus.samples[0].sha256.as_ref().map(String::len), Some(64));
        let mut report = BenchmarkReport::new(file_sha256(&path).unwrap(), Vec::new());
        report.record_corpus(&corpus).unwrap();
        assert_eq!(report.corpus_samples.len(), 1);
        assert!(report.corpus_samples[0].bytes > 0);
        assert_eq!(report.corpus_samples[0].license, "CC0-1.0");
    }

    #[test]
    fn duplicate_model_paths_are_counted_once() {
        let (_directory, path) = corpus_with_license("CC0-1.0");
        let corpus = load_corpus(&path).unwrap();
        let audio = corpus.samples[0].audio.clone();
        let reports = model_report(&[audio.clone(), audio]).unwrap();
        assert_eq!(reports.len(), 1);
    }

    #[test]
    fn placeholder_licenses_are_rejected() {
        let (_directory, path) = corpus_with_license("REPLACE_WITH_VERIFIED_LICENSE");
        assert!(matches!(load_corpus(&path), Err(VoiceError::InvalidConfig(_))));
    }
}
