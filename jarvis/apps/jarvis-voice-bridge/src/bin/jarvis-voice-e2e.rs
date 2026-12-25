//! End-to-end spoken turn: speech clip -> ASR worker -> real Core model turn ->
//! TTS worker -> WAV. Every asset path is explicit; nothing is downloaded.

use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use jarvis_core::{
    CancelToken, CoreError, JarvisCore, Language, LlamaServerConfig, LlamaServerProvider,
    ModelRole, ModelSpec, Result,
};
use jarvis_voice_bridge::{
    run_voice_turn, VoiceTurnRequest, WorkerSpeechToText, WorkerTextToSpeech, CONTRACT_ID,
};
use lyfe_voice::{audio::AudioData, core_contract::WorkerProcessConfig};
use serde_json::json;

#[derive(Default)]
struct Options {
    llama_server: Option<PathBuf>,
    llama_model: Option<PathBuf>,
    api_key_file: Option<PathBuf>,
    port: u16,
    threads: Option<usize>,
    context_tokens: usize,
    asr_worker: Option<PathBuf>,
    asr_args: Vec<String>,
    tts_worker: Option<PathBuf>,
    tts_args: Vec<String>,
    input: Option<PathBuf>,
    language: Option<Language>,
    output_wav: Option<PathBuf>,
    worker_timeout_ms: u64,
    allow_tools: bool,
    cancel_after_ms: Option<u64>,
}

fn usage() -> String {
    "usage: jarvis-voice-e2e --llama-server PATH --llama-model PATH --api-key-file PATH \
     --asr-worker PATH [--asr-arg ARG]... --tts-worker PATH [--tts-arg ARG]... \
     --input CLIP [--language en|fr] [--output-wav PATH] [--port N] [--threads N] \
     [--context-tokens N] [--worker-timeout-ms N] [--allow-tools] [--cancel-after-ms N]"
        .to_string()
}

fn parse() -> Result<Options> {
    let mut options = Options {
        port: 9951,
        context_tokens: 1024,
        worker_timeout_ms: 120_000,
        ..Options::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| CoreError::InvalidInput(format!("{arg} needs a value\n{}", usage())))
        };
        let number = |text: String| {
            text.parse::<u64>()
                .map_err(|_| CoreError::InvalidInput(format!("invalid number {text}")))
        };
        match arg.as_str() {
            "--llama-server" => options.llama_server = Some(value()?.into()),
            "--llama-model" => options.llama_model = Some(value()?.into()),
            "--api-key-file" => options.api_key_file = Some(value()?.into()),
            "--port" => options.port = number(value()?)? as u16,
            "--threads" => options.threads = Some(number(value()?)? as usize),
            "--context-tokens" => options.context_tokens = number(value()?)? as usize,
            "--asr-worker" => options.asr_worker = Some(value()?.into()),
            "--asr-arg" => options.asr_args.push(value()?),
            "--tts-worker" => options.tts_worker = Some(value()?.into()),
            "--tts-arg" => options.tts_args.push(value()?),
            "--input" => options.input = Some(value()?.into()),
            "--language" => {
                options.language = Some(match value()?.as_str() {
                    "en" => Language::English,
                    "fr" => Language::French,
                    other => {
                        return Err(CoreError::InvalidInput(format!(
                            "language must be en or fr, got {other}"
                        )))
                    }
                })
            }
            "--output-wav" => options.output_wav = Some(value()?.into()),
            "--worker-timeout-ms" => options.worker_timeout_ms = number(value()?)?,
            "--allow-tools" => options.allow_tools = true,
            "--cancel-after-ms" => options.cancel_after_ms = Some(number(value()?)?),
            "--help" | "-h" => return Err(CoreError::InvalidInput(usage())),
            _ => {
                return Err(CoreError::InvalidInput(format!(
                    "unknown argument {arg}\n{}",
                    usage()
                )))
            }
        }
    }
    for (name, present) in [
        ("--llama-server", options.llama_server.is_some()),
        ("--llama-model", options.llama_model.is_some()),
        ("--api-key-file", options.api_key_file.is_some()),
        ("--asr-worker", options.asr_worker.is_some()),
        ("--tts-worker", options.tts_worker.is_some()),
        ("--input", options.input.is_some()),
    ] {
        if !present {
            return Err(CoreError::InvalidInput(format!(
                "{name} is required\n{}",
                usage()
            )));
        }
    }
    Ok(options)
}

fn voice(error: lyfe_voice::error::VoiceError) -> CoreError {
    jarvis_voice_bridge::core_error_from_voice(0, None, &error)
}

fn run() -> Result<()> {
    let options = parse()?;
    let model_path = options.llama_model.clone().expect("validated");
    let model_bytes = fs::metadata(&model_path)
        .map_err(|error| CoreError::InvalidInput(format!("Cannot inspect GGUF: {error}")))?
        .len();
    let mut config = LlamaServerConfig::new(
        options.llama_server.clone().expect("validated"),
        model_path.clone(),
        options.api_key_file.clone().expect("validated"),
        options.port,
    );
    config.threads = options.threads;

    let mut builder = JarvisCore::builder();
    builder.register_model(
        ModelSpec {
            id: "primary".to_string(),
            role: ModelRole::Core,
            estimated_resident_bytes: model_bytes.saturating_add(256 * 1024 * 1024),
            estimated_dedicated_vram_bytes: 0,
            estimated_shared_vram_bytes: 0,
            context_tokens: options.context_tokens,
        },
        Box::new(LlamaServerProvider::new(config)),
    )?;
    builder.set_core_model("primary")?;
    let mut core = builder.build()?;
    if !options.allow_tools {
        // Same isolation as Core's real_inference test: measure the voice/model
        // path, not tool-selection quality, which is not yet verified.
        let names = core
            .tool_availability()
            .into_iter()
            .map(|tool| tool.definition.name)
            .collect::<Vec<_>>();
        for name in names {
            core.tools_mut().policy_mut().deny_tool(&name);
        }
    }

    let timeout = Duration::from_millis(options.worker_timeout_ms);
    let mut stt = WorkerSpeechToText::new(
        WorkerProcessConfig::new(
            options.asr_worker.clone().expect("validated"),
            options.asr_args.clone(),
            timeout,
        )
        .map_err(voice)?,
    );
    let mut tts = WorkerTextToSpeech::new(
        WorkerProcessConfig::new(
            options.tts_worker.clone().expect("validated"),
            options.tts_args.clone(),
            timeout,
        )
        .map_err(voice)?,
    );

    let input = options.input.clone().expect("validated");
    let audio = AudioData::read(&input)
        .and_then(|audio| audio.resampled(16_000))
        .map_err(voice)?;
    let pcm: Vec<i16> = audio
        .to_mono()
        .iter()
        .map(|sample| (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
        .collect();
    let input_ms = pcm.len() as f64 / 16.0;

    let cancel = CancelToken::new();
    if let Some(delay) = options.cancel_after_ms {
        let remote = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(delay));
            remote.cancel();
        });
    }
    let started = Instant::now();
    let result = run_voice_turn(
        &mut core,
        &mut stt,
        &mut tts,
        &VoiceTurnRequest {
            requested_language: options.language,
            ..VoiceTurnRequest::default()
        },
        &pcm,
        &cancel,
    );
    let wall_ms = started.elapsed().as_secs_f64() * 1_000.0;
    let status = core.status();
    let unloaded = core.emergency_stop(&CancelToken::new())?;
    if let Some(delay) = options.cancel_after_ms {
        let error = match &result {
            Ok(_) => None,
            Err(error) => Some(error.clone()),
        };
        let report = json!({
            "contract": CONTRACT_ID,
            "cancel_after_ms": delay,
            "error_category": error.as_ref().map(|error| error.category()),
            "error": error.as_ref().map(|error| error.to_string()),
            "wall_ms": wall_ms,
            "loaded_models_at_cancel_return": status.loaded_models,
            "cleanup_pending_models": status.cleanup_pending_models,
            "unloaded_at_shutdown": unloaded,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&report).expect("report serializes")
        );
        return match error {
            Some(CoreError::Cancelled) => Ok(()),
            Some(other) => Err(other),
            None => Err(CoreError::Internal(
                "turn finished before the requested cancellation".to_string(),
            )),
        };
    }
    let turn = result?;

    let speech_ms = turn
        .speech_sample_rate_hz
        .map(|rate| turn.speech_pcm.len() as f64 * 1_000.0 / f64::from(rate));
    if let (Some(path), Some(rate)) = (options.output_wav.as_ref(), turn.speech_sample_rate_hz) {
        AudioData::mono(
            turn.speech_pcm
                .iter()
                .map(|sample| f32::from(*sample) / 32_768.0)
                .collect(),
            rate,
        )
        .write_wav(path)
        .map_err(voice)?;
    }
    let peak = turn
        .speech_pcm
        .iter()
        .map(|sample| i32::from(*sample).unsigned_abs())
        .max()
        .unwrap_or(0);

    let report = json!({
        "contract": CONTRACT_ID,
        "input": input.file_name().map(|name| name.to_string_lossy().to_string()),
        "input_audio_ms": input_ms,
        "requested_language": options.language.map(|language| language.as_str()),
        "transcript": {
            "text": turn.transcript.text,
            "language": turn.transcript.language.as_str(),
            "segment_id": turn.transcript.segment_id,
            "start_ms": turn.transcript.start_ms,
            "end_ms": turn.transcript.end_ms,
        },
        "core": {
            "route": format!("{:?}", turn.turn.route),
            "status": format!("{:?}", turn.turn.status),
            "language": turn.turn.language.as_str(),
            "response": turn.turn.response,
            "notice": turn.turn.notice,
            "loaded_models_after_turn": status.loaded_models,
            "unloaded_at_shutdown": unloaded,
            "tools_visible": options.allow_tools,
        },
        "speech": {
            "language": turn.speech_language.as_str(),
            "chunks": turn.speech_chunks,
            "finished": turn.speech_finished,
            "sample_rate_hz": turn.speech_sample_rate_hz,
            "samples": turn.speech_pcm.len(),
            "duration_ms": speech_ms,
            "peak_abs_i16": peak,
            "wav": options.output_wav.as_ref().map(|path| path.display().to_string()),
        },
        "timings_ms": turn.timings,
        "wall_ms": wall_ms,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).expect("report serializes")
    );
    if turn.speech_chunks == 0 || !turn.speech_finished || peak == 0 {
        return Err(CoreError::Internal(
            "TTS worker produced no audible finished speech".to_string(),
        ));
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("jarvis-voice-e2e: {} ({})", error, error.category());
        std::process::exit(1);
    }
}
