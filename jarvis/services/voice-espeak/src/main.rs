use lyfe_voice::audio::CancellationToken;
use lyfe_voice::contract::{Language, TtsRequest};
use lyfe_voice::core_contract::{ContractTextToSpeech, run_tts_stdio_worker};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::tts::TtsProvider;
use std::path::PathBuf;
use std::sync::Arc;
use voice_espeak_worker::EspeakNgProvider;

#[derive(Default)]
struct Config {
    one_shot: bool,
    text: Option<String>,
    language: Option<Language>,
    voice: Option<String>,
    output: Option<PathBuf>,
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
            "--one-shot" => config.one_shot = true,
            "--text" => config.text = Some(value("--text")?),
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
            "--voice" => config.voice = Some(value("--voice")?),
            "--output" => config.output = Some(PathBuf::from(value("--output")?)),
            _ => {
                return Err(VoiceError::InvalidConfig(format!(
                    "unknown argument {arg}"
                )))
            }
        }
    }
    if config.one_shot
        && (config.text.is_none() || config.language.is_none() || config.output.is_none())
    {
        return Err(VoiceError::InvalidConfig(
            "one-shot mode requires --text, --language and --output".to_string(),
        ));
    }
    Ok(config)
}

fn run() -> VoiceResult<()> {
    let config = parse_args()?;
    let provider = Arc::new(EspeakNgProvider::new()?);
    if config.one_shot {
        let mut request = TtsRequest::new(
            1,
            config.text.expect("validated text"),
            config.language.expect("validated language"),
        );
        request.voice = config.voice;
        request.interrupt_previous = false;
        let audio = provider.synthesize(&request, &CancellationToken::new())?;
        audio.write_wav(config.output.as_ref().expect("validated output"))?;
        return Ok(());
    }
    let mut handler = ContractTextToSpeech::new(provider)?;
    run_tts_stdio_worker(&mut handler)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("espeak-ng-worker: {error}");
        std::process::exit(1);
    }
}
