use lyfe_voice::asr::{MockAsrProvider, ProcessAsrProvider};
use lyfe_voice::audio::{AudioData, CancellationToken};
use lyfe_voice::benchmark::{
    BenchmarkOptions, BenchmarkReport, CORPUS_SCHEMA_VERSION, CorpusManifest, CorpusSample,
    ModelFileReport, ProviderReport, benchmark_asr, benchmark_tts, file_sha256, hardware_report,
    load_corpus, model_report,
};
use lyfe_voice::benchmark::benchmark_wake_word;
use lyfe_voice::contract::{Language, TtsRequest};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::tts::{MockTtsProvider, ProcessTtsProvider, TtsProvider};
use lyfe_voice::wake_word::{TemplateWakeWord, TemplateWakeWordConfig};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Config {
    corpus: PathBuf,
    output: PathBuf,
    options: BenchmarkOptions,
    gpu_model: Option<String>,
    notes: Vec<String>,
    asr: Vec<ProcessConfig>,
    tts: Vec<ProcessConfig>,
    generate_audio: Option<ProcessConfig>,
    wake_word: Vec<WakeConfig>,
    mock_asr: Vec<MockAsrConfig>,
    mock_tts: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ProcessConfig {
    name: String,
    executable: PathBuf,
    args: Vec<String>,
    models: Vec<PathBuf>,
    embedded_models: Vec<EmbeddedModel>,
    timeout_ms: u64,
    configuration: Value,
}

#[derive(Clone, Debug, Deserialize)]
struct EmbeddedModel {
    path: PathBuf,
    bytes: u64,
    sha256: String,
}

impl Default for ProcessConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            executable: PathBuf::new(),
            args: Vec::new(),
            models: Vec::new(),
            embedded_models: Vec::new(),
            timeout_ms: 120_000,
            configuration: json!({}),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WakeConfig {
    name: String,
    references: Vec<PathBuf>,
    wake_word: String,
    threshold: f32,
    min_scores: usize,
}

impl Default for WakeConfig {
    fn default() -> Self {
        Self {
            name: "template".to_string(),
            references: Vec::new(),
            wake_word: "jarvis".to_string(),
            threshold: TemplateWakeWordConfig::default().threshold,
            min_scores: TemplateWakeWordConfig::default().min_scores,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct MockAsrConfig {
    name: String,
    transcript: String,
    language: Language,
}

impl Default for MockAsrConfig {
    fn default() -> Self {
        Self {
            name: "mock-asr".to_string(),
            transcript: "mock transcript".to_string(),
            language: Language::Auto,
        }
    }
}

#[derive(Default)]
struct Cli {
    config: Option<PathBuf>,
    self_test: bool,
    output: Option<PathBuf>,
    repetitions: Option<usize>,
    warmup: Option<usize>,
    include_transcripts: bool,
    gpu_model: Option<String>,
}

struct SelfTestDirectory {
    path: PathBuf,
}

impl SelfTestDirectory {
    fn new() -> VoiceResult<Self> {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "lyfe-voice-bench-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir(&path)?;
        Ok(Self { path })
    }
}

impl Drop for SelfTestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("voice-bench: {error}");
        std::process::exit(1);
    }
}

fn run() -> VoiceResult<()> {
    let Some(cli) = parse_args()? else {
        return Ok(());
    };
    match (cli.config.as_ref(), cli.self_test) {
        (Some(_), true) => Err(VoiceError::InvalidConfig(
            "choose either --config or --self-test".to_string(),
        )),
        (Some(path), false) => run_config(path, &cli),
        (None, true) => run_self_test(&cli),
        (None, false) => Err(VoiceError::InvalidConfig(
            "--config or --self-test is required; use --help".to_string(),
        )),
    }
}

fn run_config(path: &Path, cli: &Cli) -> VoiceResult<()> {
    let bytes = fs::read(path)?;
    let mut config: Config = serde_json::from_slice(&bytes)
        .map_err(|error| VoiceError::InvalidConfig(format!("invalid config JSON: {error}")))?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    resolve_config_paths(&mut config, parent);
    if let Some(output) = &cli.output {
        config.output = output.clone();
    }
    if let Some(repetitions) = cli.repetitions {
        config.options.repetitions = repetitions;
    }
    if let Some(warmup) = cli.warmup {
        config.options.warmup = warmup;
    }
    if cli.include_transcripts {
        config.options.include_transcripts = true;
    }
    if let Some(gpu_model) = &cli.gpu_model {
        config.gpu_model = Some(gpu_model.clone());
    }
    validate_config(&config)?;
    if let Some(generator) = &config.generate_audio {
        generate_corpus_audio(&config.corpus, generator, &config.options)?;
    }
    let output = config.output.clone();
    let report = build_report(&config)?;
    write_report(&output, &report)
}

fn generate_corpus_audio(
    corpus_path: &Path,
    config: &ProcessConfig,
    options: &BenchmarkOptions,
) -> VoiceResult<()> {
    let bytes = fs::read(corpus_path)?;
    let corpus: CorpusManifest = serde_json::from_slice(&bytes)
        .map_err(|error| VoiceError::InvalidConfig(format!("invalid corpus JSON: {error}")))?;
    if corpus.schema_version != CORPUS_SCHEMA_VERSION || corpus.samples.is_empty() {
        return Err(VoiceError::InvalidConfig(
            "audio generation requires a supported, non-empty corpus".to_string(),
        ));
    }
    let provider = ProcessTtsProvider::new(
        &config.name,
        &config.executable,
        config.args.clone(),
        Duration::from_millis(config.timeout_ms),
    )?;
    let parent = corpus_path.parent().unwrap_or_else(|| Path::new("."));
    for (index, sample) in corpus.samples.iter().enumerate() {
        if sample.language == Language::Auto || sample.reference.trim().is_empty() {
            return Err(VoiceError::InvalidConfig(format!(
                "audio generation sample {} requires a reference and explicit language",
                sample.id
            )));
        }
        let path = resolve_path(&sample.audio, parent);
        if path.extension().and_then(|value| value.to_str()) != Some("wav") {
            return Err(VoiceError::InvalidConfig(format!(
                "generated audio path must use .wav: {}",
                path.display()
            )));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut request = TtsRequest::new(
            index as u64 + 1,
            sample.reference.clone(),
            sample.language,
        );
        request.voice = options.voice.clone();
        request.interrupt_previous = false;
        let audio = provider.synthesize(&request, &CancellationToken::new())?;
        audio.write_wav(&path)?;
        let actual = file_sha256(&path)?;
        if let Some(expected) = &sample.sha256 {
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(VoiceError::InvalidConfig(format!(
                    "generated SHA-256 mismatch for {}: expected {expected}, got {actual}",
                    sample.id
                )));
            }
        }
        eprintln!("Generated {} with SHA-256 {actual}", sample.id);
    }
    Ok(())
}

fn build_report(config: &Config) -> VoiceResult<BenchmarkReport> {
    let corpus = load_corpus(&config.corpus)?;
    let hardware = hardware_report(config.gpu_model.clone());
    let mut notes = vec![
        "Wall-clock latencies are local measurements; warmup trials are excluded.".to_string(),
        "RSS values are sampled process-tree RSS, not Windows private commit or proof of total application memory.".to_string(),
        "GPU utilization and memory remain null unless a separate collector supplies them.".to_string(),
        "No upstream benchmark result is substituted for a local measurement.".to_string(),
    ];
    notes.extend(config.notes.clone());
    let mut report = BenchmarkReport::new(file_sha256(&config.corpus)?, notes);
    report.record_corpus(&corpus)?;
    for provider in &config.asr {
        let native = ProcessAsrProvider::new(
            &provider.name,
            &provider.executable,
            provider.args.clone(),
            Duration::from_millis(provider.timeout_ms),
        )?;
        let configuration = json!({
            "executable": provider.executable,
            "args": provider.args,
            "timeout_ms": provider.timeout_ms,
            "provider": provider.configuration,
        });
        let mut models = model_report(&provider.models)?;
        models.extend(provider.embedded_models.iter().map(|model| ModelFileReport {
            path: model.path.clone(),
            bytes: model.bytes,
            sha256: model.sha256.clone(),
        }));
        let provider_report = ProviderReport::new(
            &provider.name,
            "asr_native_process",
            configuration,
            models,
            hardware.clone(),
        );
        report.providers.push(benchmark_asr(
            &native,
            &corpus,
            &config.options,
            provider_report,
        )?);
    }
    for provider in &config.tts {
        let native = ProcessTtsProvider::new(
            &provider.name,
            &provider.executable,
            provider.args.clone(),
            Duration::from_millis(provider.timeout_ms),
        )?;
        let configuration = json!({
            "executable": provider.executable,
            "args": provider.args,
            "timeout_ms": provider.timeout_ms,
            "provider": provider.configuration,
        });
        let mut models = model_report(&provider.models)?;
        models.extend(provider.embedded_models.iter().map(|model| ModelFileReport {
            path: model.path.clone(),
            bytes: model.bytes,
            sha256: model.sha256.clone(),
        }));
        let provider_report = ProviderReport::new(
            &provider.name,
            "tts_native_process",
            configuration,
            models,
            hardware.clone(),
        );
        report.providers.push(benchmark_tts(
            &native,
            &corpus,
            &config.options,
            provider_report,
        )?);
    }
    for provider in &config.mock_asr {
        let mock = MockAsrProvider::new(&provider.transcript, provider.language);
        let provider_report = ProviderReport::new(
            &provider.name,
            "asr_mock",
            json!({"mock": true, "transcript": provider.transcript}),
            Vec::new(),
            hardware.clone(),
        );
        report.providers.push(benchmark_asr(
            &mock,
            &corpus,
            &config.options,
            provider_report,
        )?);
    }
    if config.mock_tts {
        let mock = MockTtsProvider::default();
        let provider_report = ProviderReport::new(
            "mock-tts-tone",
            "tts_mock",
            json!({"mock": true, "audio": "tone_not_speech"}),
            Vec::new(),
            hardware.clone(),
        );
        report.providers.push(benchmark_tts(
            &mock,
            &corpus,
            &config.options,
            provider_report,
        )?);
    }
    for provider in &config.wake_word {
        let mut detector = TemplateWakeWord::load(
            &provider.wake_word,
            &provider.references,
            TemplateWakeWordConfig {
                threshold: provider.threshold,
                min_scores: provider.min_scores,
                ..TemplateWakeWordConfig::default()
            },
        )?;
        let provider_report = ProviderReport::new(
            &provider.name,
            "wake_word_template",
            json!({
                "wake_word": provider.wake_word,
                "threshold": provider.threshold,
                "min_scores": provider.min_scores,
            }),
            model_report(&provider.references)?,
            hardware.clone(),
        );
        report.providers.push(benchmark_wake_word(
            &mut detector,
            &corpus,
            &config.options,
            provider_report,
        )?);
    }
    if report.providers.is_empty() {
        return Err(VoiceError::InvalidConfig(
            "config selects no benchmark providers".to_string(),
        ));
    }
    Ok(report)
}

fn run_self_test(cli: &Cli) -> VoiceResult<()> {
    let directory = SelfTestDirectory::new()?;
    let english_path = directory.path.join("en-synthetic.wav");
    let french_path = directory.path.join("fr-synthetic.wav");
    write_fixture(&english_path, 220.0)?;
    write_fixture(&french_path, 330.0)?;
    let corpus = CorpusManifest {
        schema_version: "1.0.0".to_string(),
        description: "Deterministic synthetic tones for harness validation only, not speech".to_string(),
        samples: vec![
            CorpusSample {
                id: "en-synthetic".to_string(),
                language: Language::English,
                audio: PathBuf::from("en-synthetic.wav"),
                reference: "English synthetic sample".to_string(),
                license: "Generated locally by voice-bench".to_string(),
                source_url: None,
                sha256: Some(file_sha256(&english_path)?),
                accuracy_evaluable: false,
                wake_word: None,
                expected_wake: None,
            },
            CorpusSample {
                id: "fr-synthetic".to_string(),
                language: Language::French,
                audio: PathBuf::from("fr-synthetic.wav"),
                reference: "Échantillon français synthétique".to_string(),
                license: "Generated locally by voice-bench".to_string(),
                source_url: None,
                sha256: Some(file_sha256(&french_path)?),
                accuracy_evaluable: false,
                wake_word: None,
                expected_wake: None,
            },
        ],
    };
    let corpus_path = directory.path.join("corpus.json");
    fs::write(&corpus_path, serde_json::to_vec_pretty(&corpus).map_err(json_error)?)?;
    let corpus = load_corpus(&corpus_path)?;
    let options = BenchmarkOptions {
        repetitions: cli.repetitions.unwrap_or(3),
        warmup: cli.warmup.unwrap_or(1),
        include_transcripts: cli.include_transcripts,
        ..BenchmarkOptions::default()
    };
    options.validate()?;
    let hardware = hardware_report(cli.gpu_model.clone());
    let mut report = BenchmarkReport::new(
        file_sha256(&corpus_path)?,
        vec![
            "Synthetic tones validate repeatability, JSON reporting, latency and resource collection only.".to_string(),
            "No speech recognition accuracy, TTS intelligibility, or wake-word accuracy was measured.".to_string(),
            "Mock ASR returns a fixed transcript and mock TTS generates a tone; neither is a speech model.".to_string(),
            "RSS values are sampled process-tree RSS, not total application private memory.".to_string(),
            "GPU utilization and memory were not collected.".to_string(),
        ],
    );
    report.record_corpus(&corpus)?;
    let asr = MockAsrProvider::new("harness mock", Language::Auto);
    report.providers.push(benchmark_asr(
        &asr,
        &corpus,
        &options,
        ProviderReport::new(
            "mock-asr",
            "asr_mock",
            json!({"mock": true}),
            Vec::new(),
            hardware.clone(),
        ),
    )?);
    let tts = MockTtsProvider::default();
    report.providers.push(benchmark_tts(
        &tts,
        &corpus,
        &options,
        ProviderReport::new(
            "mock-tts-tone",
            "tts_mock",
            json!({"mock": true, "audio": "tone_not_speech"}),
            Vec::new(),
            hardware.clone(),
        ),
    )?);
    let output = cli
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from("voice-self-test-results.json"));
    write_report(&output, &report)
}

fn write_fixture(path: &Path, frequency: f32) -> VoiceResult<()> {
    let mut samples = vec![0.0; 1_600];
    samples.extend(AudioData::synthetic_tone(16_000, 500, frequency).samples);
    samples.extend(vec![0.0; 9_600]);
    AudioData::mono(samples, 16_000).write_wav(path)
}

fn write_report(path: &Path, report: &BenchmarkReport) -> VoiceResult<()> {
    let json = serde_json::to_string_pretty(report).map_err(json_error)?;
    if path == Path::new("-") {
        println!("{json}");
        return Ok(());
    }
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, json)?;
    let summary: Vec<Value> = report
        .providers
        .iter()
        .map(|provider| {
            json!({
                "name": provider.name,
                "kind": provider.kind,
                "aggregate": provider.aggregate,
            })
        })
        .collect();
    println!("{}", serde_json::to_string(&summary).map_err(json_error)?);
    eprintln!("Wrote measured report to {}", path.display());
    Ok(())
}

fn resolve_config_paths(config: &mut Config, parent: &Path) {
    config.corpus = resolve_path(&config.corpus, parent);
    config.output = resolve_path(&config.output, parent);
    for provider in &mut config.asr {
        resolve_process_paths(provider, parent);
    }
    for provider in &mut config.tts {
        resolve_process_paths(provider, parent);
    }
    if let Some(provider) = &mut config.generate_audio {
        resolve_process_paths(provider, parent);
    }
    for provider in &mut config.wake_word {
        resolve_models(&mut provider.references, parent);
    }
}

fn resolve_process_paths(provider: &mut ProcessConfig, parent: &Path) {
    if provider.executable.is_relative() && provider.executable.components().count() > 1 {
        provider.executable = parent.join(&provider.executable);
    }
    let unresolved_models = provider.models.clone();
    resolve_models(&mut provider.models, parent);
    for (index, unresolved) in unresolved_models.iter().enumerate() {
        for argument in &mut provider.args {
            if Path::new(argument.as_str()) == unresolved.as_path() {
                *argument = provider.models[index].to_string_lossy().into_owned();
            }
        }
    }
}

fn resolve_models(models: &mut [PathBuf], parent: &Path) {
    for model in models {
        *model = resolve_path(model, parent);
    }
}

fn resolve_path(path: &Path, parent: &Path) -> PathBuf {
    if path.is_relative() {
        parent.join(path)
    } else {
        path.to_path_buf()
    }
}

fn validate_config(config: &Config) -> VoiceResult<()> {
    if config.corpus.as_os_str().is_empty() || config.output.as_os_str().is_empty() {
        return Err(VoiceError::InvalidConfig(
            "config requires corpus and output paths".to_string(),
        ));
    }
    config.options.validate()?;
    for provider in config
        .asr
        .iter()
        .chain(&config.tts)
        .chain(&config.generate_audio)
    {
        if provider.name.trim().is_empty()
            || provider.executable.as_os_str().is_empty()
            || provider.timeout_ms == 0
            || (provider.models.is_empty() && provider.embedded_models.is_empty())
        {
            return Err(VoiceError::InvalidConfig(
                "native providers require name, executable, timeout and model metadata".to_string(),
            ));
        }
    }
    for provider in &config.wake_word {
        if provider.references.is_empty() || provider.min_scores == 0 {
            return Err(VoiceError::InvalidConfig(
                "wake-word providers require reference clips and positive min_scores".to_string(),
            ));
        }
    }
    Ok(())
}

fn parse_args() -> VoiceResult<Option<Cli>> {
    let mut cli = Cli::default();
    let mut iterator = std::env::args().skip(1);
    while let Some(argument) = iterator.next() {
        let mut value = |name: &str| {
            iterator.next().ok_or_else(|| {
                VoiceError::InvalidConfig(format!("{name} requires a value"))
            })
        };
        match argument.as_str() {
            "--config" => cli.config = Some(PathBuf::from(value("--config")?)),
            "--self-test" => cli.self_test = true,
            "--output" => cli.output = Some(PathBuf::from(value("--output")?)),
            "--repetitions" => {
                cli.repetitions = Some(value("--repetitions")?.parse().map_err(|_| {
                    VoiceError::InvalidConfig("invalid repetitions".to_string())
                })?);
            }
            "--warmup" => {
                cli.warmup = Some(value("--warmup")?.parse().map_err(|_| {
                    VoiceError::InvalidConfig("invalid warmup count".to_string())
                })?);
            }
            "--include-transcripts" => cli.include_transcripts = true,
            "--gpu-model" => cli.gpu_model = Some(value("--gpu-model")?),
            "--help" | "-h" => {
                print_help();
                return Ok(None);
            }
            other => {
                return Err(VoiceError::InvalidConfig(format!(
                    "unknown argument {other}; use --help"
                )));
            }
        }
    }
    Ok(Some(cli))
}

fn json_error(error: serde_json::Error) -> VoiceError {
    VoiceError::InvalidConfig(error.to_string())
}

fn print_help() {
    print!("{}", r#"voice-bench [OPTIONS]

--config FILE          Run a declarative provider/corpus configuration
--self-test            Generate deterministic synthetic fixtures and measure mocks
--output FILE          Override report path; use - for stdout
--repetitions N        Override measured repetitions per sample
--warmup N             Override excluded warmup repetitions per sample
--include-transcripts  Include hypotheses in ASR trial reports
--gpu-model TEXT       Record user-supplied GPU metadata; does not collect GPU metrics
--help                 Show this help

Config providers: asr, tts, wake_word, mock_asr, mock_tts. GPL providers are explicit worker executables.
Optional generate_audio synthesizes each corpus reference to its pinned WAV before measurement.
Native arguments support {audio}, {language}, {output}, {text}, and {voice} as applicable.
No provider config downloads models or audio."#);
}
