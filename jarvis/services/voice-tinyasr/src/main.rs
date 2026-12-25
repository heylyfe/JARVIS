use lyfe_voice::asr::{AsrProvider, LanguageAsrRouter, ServedReply, ServedRequest};
use lyfe_voice::audio::{AudioData, CancellationToken};
use lyfe_voice::contract::Language;
use lyfe_voice::core_contract::{ContractSpeechToText, run_asr_stdio_worker};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::vad::{AudioSegment, SegmentEndReason};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use voice_tinyasr_worker::{TinyAsrDecodeMode, TinyAsrProvider};

struct Config {
    model: Option<PathBuf>,
    french_model: Option<PathBuf>,
    vad: Option<PathBuf>,
    threads: usize,
    beam: usize,
    decode_mode: TinyAsrDecodeMode,
    low_cpu: bool,
    decode_rtf: f32,
    one_shot: bool,
    serve: bool,
    input: Option<PathBuf>,
    language: Option<Language>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            model: None,
            french_model: None,
            vad: None,
            threads: 2,
            beam: 4,
            decode_mode: TinyAsrDecodeMode::Streaming,
            low_cpu: true,
            decode_rtf: 0.1,
            one_shot: false,
            serve: false,
            input: None,
            language: None,
        }
    }
}

fn parse_args() -> VoiceResult<Config> {
    let mut config = Config::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| VoiceError::InvalidConfig(format!("{name} requires a value")))
        };
        match arg.as_str() {
            "--model" => config.model = Some(PathBuf::from(value("--model")?)),
            "--french-model" => {
                config.french_model = Some(PathBuf::from(value("--french-model")?))
            }
            "--vad" => config.vad = Some(PathBuf::from(value("--vad")?)),
            "--threads" => {
                config.threads = value("--threads")?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid thread count".to_string()))?
            }
            "--beam" => {
                config.beam = value("--beam")?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid beam width".to_string()))?
            }
            "--decode-mode" => {
                config.decode_mode = match value("--decode-mode")?.as_str() {
                    "streaming" => TinyAsrDecodeMode::Streaming,
                    "finished_recording" => TinyAsrDecodeMode::FinishedRecording,
                    _ => {
                        return Err(VoiceError::InvalidConfig(
                            "decode mode must be streaming or finished_recording".to_string(),
                        ))
                    }
                }
            }
            "--low-cpu" => {
                config.low_cpu = match value("--low-cpu")?.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(VoiceError::InvalidConfig(
                            "--low-cpu must be true or false".to_string(),
                        ))
                    }
                }
            }
            "--decode-rtf" => {
                config.decode_rtf = value("--decode-rtf")?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid decode RTF".to_string()))?;
                if !config.decode_rtf.is_finite() || config.decode_rtf <= 0.0 {
                    return Err(VoiceError::InvalidConfig(
                        "decode RTF must be finite and positive".to_string(),
                    ));
                }
            }
            "--one-shot" => config.one_shot = true,
            "--serve" => config.serve = true,
            "--input" => config.input = Some(PathBuf::from(value("--input")?)),
            "--language" => {
                config.language = Some(match value("--language")?.as_str() {
                    "en" => Language::English,
                    "fr" => Language::French,
                    _ => {
                        return Err(VoiceError::InvalidConfig(
                            "language must be en or fr".to_string(),
                        ))
                    }
                })
            }
            _ => {
                return Err(VoiceError::InvalidConfig(format!(
                    "unknown argument {arg}"
                )))
            }
        }
    }
    if config.model.is_none() || config.vad.is_none() || config.threads == 0 || config.beam == 0 {
        return Err(VoiceError::InvalidConfig(
            "--model, --vad, positive --threads and --beam are required".to_string(),
        ));
    }
    if config.one_shot && (config.input.is_none() || config.language.is_none()) {
        return Err(VoiceError::InvalidConfig(
            "one-shot mode requires --input and --language".to_string(),
        ));
    }
    Ok(config)
}

fn load_provider(config: &Config, model: &Path) -> VoiceResult<Arc<dyn AsrProvider>> {
    Ok(Arc::new(
        TinyAsrProvider::load(
            model,
            config.vad.as_ref().expect("validated VAD"),
            config.threads,
            config.beam,
        )?
        .with_decode_mode(config.decode_mode)
        .with_streaming_options(config.low_cpu, config.decode_rtf)?,
    ))
}

fn make_provider(config: &Config) -> VoiceResult<Arc<dyn AsrProvider>> {
    let english = load_provider(config, config.model.as_ref().expect("validated model"))?;
    if let Some(french_model) = &config.french_model {
        let french = load_provider(config, french_model)?;
        return Ok(Arc::new(LanguageAsrRouter::new(vec![
            (Language::English, english),
            (Language::French, french),
        ])?));
    }
    Ok(english)
}

fn transcribe_file(
    provider: &dyn AsrProvider,
    input: &Path,
    language: Language,
) -> VoiceResult<String> {
    let audio = AudioData::read(input)?.resampled(16_000)?;
    let samples = audio.to_mono();
    let segment = AudioSegment {
        id: 1,
        end_sample: samples.len() as u64,
        samples,
        sample_rate: 16_000,
        start_sample: 0,
        reason: SegmentEndReason::EndOfStream,
    };
    provider
        .transcribe(&segment, language, &CancellationToken::new(), &mut |_| {})
        .map(|transcription| transcription.text)
}

/// Keeps the model loaded and answers one request a line until stdin closes.
fn serve(provider: &dyn AsrProvider) -> VoiceResult<()> {
    let mut stdout = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let reply = serde_json::from_str::<ServedRequest>(&line?)
            .map_err(|error| error.to_string())
            .and_then(|request| {
                transcribe_file(provider, &request.input, request.language)
                    .map_err(|error| error.to_string())
            });
        let reply = match reply {
            Ok(text) => ServedReply::Text(text),
            Err(error) => ServedReply::Error(error),
        };
        let reply = serde_json::to_string(&reply)
            .map_err(|error| VoiceError::Asr(error.to_string()))?;
        writeln!(stdout, "{reply}")?;
        stdout.flush()?;
    }
    Ok(())
}

fn run() -> VoiceResult<()> {
    let config = parse_args()?;
    let provider = make_provider(&config)?;
    if config.one_shot {
        let text = transcribe_file(
            provider.as_ref(),
            config.input.as_ref().expect("validated input"),
            config.language.expect("validated language"),
        )?;
        println!("{text}");
        return Ok(());
    }
    if config.serve {
        return serve(provider.as_ref());
    }
    let mut handler = ContractSpeechToText::with_defaults(provider)?;
    run_asr_stdio_worker(&mut handler)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("tinyasr-worker: {error}");
        std::process::exit(1);
    }
}
