use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::audio::{AudioData, CancellationToken};
use lyfe_voice::contract::{Language, TtsRequest};
use lyfe_voice::core_contract::{
    run_asr_stdio_worker, run_tts_stdio_worker, ContractSpeechToText, ContractTextToSpeech,
};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::tts::{TtsCapabilities, TtsProvider};
use std::sync::Arc;
use std::time::Duration;

struct DelayedTts {
    initial_delay: Duration,
}

impl TtsProvider for DelayedTts {
    fn name(&self) -> &str {
        "mock-streaming-worker"
    }

    fn capabilities(&self) -> TtsCapabilities {
        TtsCapabilities {
            offline: true,
            streaming: true,
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        vec![Language::English, Language::French]
    }

    fn synthesize(
        &self,
        _request: &TtsRequest,
        _cancel: &CancellationToken,
    ) -> VoiceResult<AudioData> {
        Ok(AudioData::mono(vec![0.25; 8_000], 16_000))
    }

    fn synthesize_streaming(
        &self,
        _request: &TtsRequest,
        cancel: &CancellationToken,
        on_chunk: &mut dyn FnMut(AudioData) -> VoiceResult<()>,
    ) -> VoiceResult<()> {
        std::thread::sleep(self.initial_delay);
        cancel.check()?;
        on_chunk(AudioData::mono(vec![0.25; 4_000], 16_000))?;
        std::thread::sleep(Duration::from_millis(400));
        cancel.check()?;
        on_chunk(AudioData::mono(vec![-0.25; 4_000], 16_000))
    }
}

fn run() -> VoiceResult<()> {
    let mut mode = None;
    let mut delay_ms = 0;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--asr" => mode = Some("asr"),
            "--tts" => mode = Some("tts"),
            "--delay-ms" => {
                delay_ms = args
                    .next()
                    .ok_or_else(|| VoiceError::InvalidConfig("missing delay".to_string()))?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid delay".to_string()))?;
            }
            _ => {
                return Err(VoiceError::InvalidConfig(
                    "unknown worker argument".to_string(),
                ))
            }
        }
    }
    match mode {
        Some("asr") => {
            let provider = Arc::new(MockAsrProvider::new("hello from worker", Language::English));
            let mut handler = ContractSpeechToText::with_defaults(provider)?;
            run_asr_stdio_worker(&mut handler)
        }
        Some("tts") => {
            let provider = Arc::new(DelayedTts {
                initial_delay: Duration::from_millis(delay_ms),
            });
            let mut handler = ContractTextToSpeech::new(provider)?;
            run_tts_stdio_worker(&mut handler)
        }
        _ => Err(VoiceError::InvalidConfig(
            "choose --asr or --tts".to_string(),
        )),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("jarvis-voice-test-worker: {error}");
        std::process::exit(1);
    }
}
