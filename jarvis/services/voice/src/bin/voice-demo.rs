use lyfe_voice::asr::{AsrProvider, MockAsrProvider, ProcessAsrProvider};
#[cfg(feature = "native-audio")]
use lyfe_voice::cpal_io::{CpalAudioInput, CpalAudioOutput};
use lyfe_voice::contract::{Language, VoiceEvent};
use lyfe_voice::core::{CoreAdapter, MockCoreAdapter};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::io::{AudioInput, AudioOutput, FileAudioInput, MockAudioOutput};
use lyfe_voice::pipeline::{CaptureMode, PipelineConfig, VoicePipeline};
use lyfe_voice::tts::{MockTtsProvider, ProcessTtsProvider, TtsProvider};
use lyfe_voice::wake_word::{
    DisabledWakeWord, TemplateWakeWord, TemplateWakeWordConfig, WakeWordDetector,
};
use lyfe_voice::AudioData;
use std::fs;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct Args {
    input: Option<PathBuf>,
    microphone: bool,
    continuous: bool,
    list_devices: bool,
    text: Option<String>,
    transcript: Option<String>,
    language: Option<Language>,
    output: Option<PathBuf>,
    events: Option<PathBuf>,
    playback: bool,
    asr_executable: Option<PathBuf>,
    asr_args: Vec<String>,
    tinyasr_worker: Option<PathBuf>,
    tinyasr_model: Option<PathBuf>,
    tinyasr_fr_model: Option<PathBuf>,
    tinyasr_vad: Option<PathBuf>,
    tinyasr_finished: bool,
    tts_executable: Option<PathBuf>,
    tts_args: Vec<String>,
    espeak_worker: Option<PathBuf>,
    voice: Option<String>,
    wake_refs: Vec<PathBuf>,
    wake_name: Option<String>,
    threads: usize,
    beam: usize,
    timeout_ms: u64,
}

struct GeneratedInput {
    path: PathBuf,
}

impl Drop for GeneratedInput {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("voice-demo: {error}");
        std::process::exit(1);
    }
}

fn run() -> VoiceResult<()> {
    let Some(args) = parse_args()? else {
        return Ok(());
    };
    if args.list_devices {
        return list_devices();
    }
    validate(&args)?;
    let language = args.language.unwrap_or(Language::Auto);
    let asr = make_asr(&args)?;
    let tts = make_tts(&args)?;
    let wake_word = make_wake_word(&args)?;
    let mut generated = None;
    let input = make_input(&args, &mut generated)?;
    let mut mock_output = None;
    let output = make_output(&args, &mut mock_output)?;
    let (event_sender, event_receiver) = mpsc::channel::<VoiceEvent>();
    let mut config = PipelineConfig::default();
    config.capture_mode = if !args.wake_refs.is_empty() {
        CaptureMode::WakeWord {
            listen_timeout_ms: 5_000,
        }
    } else if args.continuous || !args.microphone {
        CaptureMode::Continuous
    } else {
        CaptureMode::PushToTalk
    };
    config.language = language;
    config.barge_in = args.microphone;
    let push_to_talk = matches!(config.capture_mode, CaptureMode::PushToTalk);
    let core: Arc<dyn CoreAdapter> = Arc::new(MockCoreAdapter::new().with_voice(args.voice.clone()));
    let pipeline = Arc::new(VoicePipeline::new(
        config,
        input,
        asr,
        core,
        tts,
        output,
        wake_word,
        event_sender,
    )?);
    if args.microphone {
        spawn_console_controls(Arc::clone(&pipeline), push_to_talk);
    }
    if args.text.is_none() && uses_mock_asr(&args) {
        eprintln!("DEMO ONLY: mock ASR transcript; no recognition model is running.");
    }
    if uses_mock_tts(&args) {
        eprintln!("DEMO ONLY: mock TTS tone; no speech synthesis model is running.");
    }
    if let Some(text) = &args.text {
        pipeline.submit_text(text, language)?;
        pipeline.drain_speech();
    } else {
        pipeline.run()?;
    }
    if let (Some(output_path), Some(mock)) = (&args.output, &mock_output) {
        for (index, audio) in mock.played().iter().enumerate() {
            let path = if index == 0 {
                output_path.clone()
            } else {
                numbered_path(output_path, index)
            };
            audio.write_wav(&path)?;
            eprintln!("Wrote requested demo audio to {}", path.display());
        }
    }
    let events: Vec<VoiceEvent> = event_receiver.try_iter().collect();
    let mut jsonl = String::new();
    for event in &events {
        let line = serde_json::to_string(event)
            .map_err(|error| VoiceError::InvalidConfig(error.to_string()))?;
        println!("{line}");
        jsonl.push_str(&line);
        jsonl.push('\n');
    }
    if let Some(path) = &args.events {
        fs::write(path, jsonl)?;
    }
    eprintln!(
        "{}",
        serde_json::to_string(&pipeline.metrics().snapshot())
            .map_err(|error| VoiceError::InvalidConfig(error.to_string()))?
    );
    Ok(())
}

fn spawn_console_controls(pipeline: Arc<VoicePipeline>, push_to_talk: bool) {
    std::thread::spawn(move || {
        let pressed = AtomicBool::new(false);
        if push_to_talk {
            eprintln!(
                "Push-to-talk active; press Enter to start, Enter again to end, or type q then Enter to quit."
            );
        } else {
            eprintln!("Microphone active; press Enter to stop.");
        }
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else {
                break;
            };
            let command = line.trim();
            if push_to_talk && command.is_empty() {
                let next = !pressed.load(Ordering::Acquire);
                pipeline.set_push_to_talk(next);
                pressed.store(next, Ordering::Release);
                eprintln!(
                    "Push-to-talk {}",
                    if next { "ON; speak now" } else { "OFF; utterance ended" }
                );
            } else if command.is_empty()
                || matches!(command, "q" | "quit" | "exit")
                || (!push_to_talk && !command.is_empty())
            {
                break;
            } else {
                eprintln!("Use an empty line to toggle push-to-talk or q then Enter to quit.");
            }
        }
        pipeline.cancel();
    });
}

fn make_asr(args: &Args) -> VoiceResult<Arc<dyn AsrProvider>> {
    if let Some(executable) = &args.asr_executable {
        return Ok(Arc::new(ProcessAsrProvider::new(
            "native-process-asr",
            executable,
            args.asr_args.clone(),
            Duration::from_millis(args.timeout_ms),
        )?));
    }
    if let Some(worker) = &args.tinyasr_worker {
        let model = args.tinyasr_model.as_ref().ok_or_else(|| {
            VoiceError::InvalidConfig("--tinyasr-worker requires --tinyasr-model".to_string())
        })?;
        let vad = args.tinyasr_vad.as_ref().ok_or_else(|| {
            VoiceError::InvalidConfig("--tinyasr-worker requires --tinyasr-vad".to_string())
        })?;
        let mut worker_args = vec![
            "--model".to_string(),
            model.to_string_lossy().into_owned(),
            "--vad".to_string(),
            vad.to_string_lossy().into_owned(),
            "--threads".to_string(),
            args.threads.to_string(),
            "--beam".to_string(),
            args.beam.to_string(),
            "--decode-mode".to_string(),
            if args.tinyasr_finished {
                "finished_recording".to_string()
            } else {
                "streaming".to_string()
            },
            "--one-shot".to_string(),
            "--input".to_string(),
            "{audio}".to_string(),
            "--language".to_string(),
            "{language}".to_string(),
        ];
        if let Some(french_model) = &args.tinyasr_fr_model {
            worker_args.extend([
                "--french-model".to_string(),
                french_model.to_string_lossy().into_owned(),
            ]);
        }
        return Ok(Arc::new(ProcessAsrProvider::new(
            "tinyasr-worker",
            worker,
            worker_args,
            Duration::from_millis(args.timeout_ms),
        )?));
    }
    let language = args.language.unwrap_or(Language::English);
    let language = if language == Language::Auto {
        Language::English
    } else {
        language
    };
    let transcript = args.transcript.clone().unwrap_or_else(|| {
        if language == Language::French {
            "Bonjour Jarvis".to_string()
        } else {
            "Hello Jarvis".to_string()
        }
    });
    Ok(Arc::new(MockAsrProvider::new(transcript, language)))
}

fn make_tts(args: &Args) -> VoiceResult<Arc<dyn TtsProvider>> {
    if let Some(worker) = &args.espeak_worker {
        let mut worker_args = vec![
            "--one-shot".to_string(),
            "--text".to_string(),
            "{text}".to_string(),
            "--language".to_string(),
            "{language}".to_string(),
            "--output".to_string(),
            "{output}".to_string(),
        ];
        if args.voice.is_some() {
            worker_args.extend(["--voice".to_string(), "{voice}".to_string()]);
        }
        return Ok(Arc::new(ProcessTtsProvider::new(
            "espeak-ng-worker",
            worker,
            worker_args,
            Duration::from_millis(args.timeout_ms),
        )?));
    }
    if let Some(executable) = &args.tts_executable {
        return Ok(Arc::new(ProcessTtsProvider::new(
            "native-process-tts",
            executable,
            args.tts_args.clone(),
            Duration::from_millis(args.timeout_ms),
        )?));
    }
    Ok(Arc::new(MockTtsProvider::default()))
}

fn make_wake_word(args: &Args) -> VoiceResult<Box<dyn WakeWordDetector>> {
    if !args.wake_refs.is_empty() {
        return Ok(Box::new(TemplateWakeWord::load(
            args.wake_name.clone().unwrap_or_else(|| "jarvis".to_string()),
            &args.wake_refs,
            TemplateWakeWordConfig::default(),
        )?));
    }
    Ok(Box::new(DisabledWakeWord))
}

fn make_input(
    args: &Args,
    generated: &mut Option<GeneratedInput>,
) -> VoiceResult<Arc<dyn AudioInput>> {
    if let Some(path) = &args.input {
        return Ok(Arc::new(FileAudioInput::new(path, 20, false)?));
    }
    if args.microphone {
        #[cfg(feature = "native-audio")]
        {
            return Ok(Arc::new(CpalAudioInput));
        }
        #[cfg(not(feature = "native-audio"))]
        {
            return Err(VoiceError::InvalidConfig(
                "Microphone input requires rebuilding with --features native-audio".to_string(),
            ));
        }
    }
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "lyfe-voice-demo-{}-{unique}.wav",
        std::process::id()
    ));
    let mut samples = vec![0.0; 1_600];
    samples.extend(AudioData::synthetic_tone(16_000, 500, 220.0).samples);
    samples.extend(vec![0.0; 11_200]);
    AudioData::mono(samples, 16_000).write_wav(&path)?;
    *generated = Some(GeneratedInput { path: path.clone() });
    Ok(Arc::new(FileAudioInput::new(path, 20, false)?))
}

fn make_output(
    args: &Args,
    mock: &mut Option<Arc<MockAudioOutput>>,
) -> VoiceResult<Arc<dyn AudioOutput>> {
    if args.playback {
        #[cfg(feature = "native-audio")]
        {
            return Ok(Arc::new(CpalAudioOutput));
        }
        #[cfg(not(feature = "native-audio"))]
        {
            return Err(VoiceError::InvalidConfig(
                "Playback requires rebuilding with --features native-audio".to_string(),
            ));
        }
    }
    let output = Arc::new(MockAudioOutput::default());
    *mock = Some(output.clone());
    Ok(output)
}

fn list_devices() -> VoiceResult<()> {
    #[cfg(feature = "native-audio")]
    {
        println!("Inputs: {}", serde_json::to_string(&CpalAudioInput.list_devices()?).unwrap());
        println!("Outputs: {}", serde_json::to_string(&CpalAudioOutput.list_devices()?).unwrap());
        return Ok(());
    }
    #[cfg(not(feature = "native-audio"))]
    {
        Err(VoiceError::InvalidConfig(
            "Device enumeration requires rebuilding with --features native-audio".to_string(),
        ))
    }
}

fn uses_mock_asr(args: &Args) -> bool {
    args.asr_executable.is_none() && args.tinyasr_worker.is_none()
}

fn uses_mock_tts(args: &Args) -> bool {
    args.tts_executable.is_none() && args.espeak_worker.is_none()
}

fn validate(args: &Args) -> VoiceResult<()> {
    if args.input.is_some() && args.microphone {
        return Err(VoiceError::InvalidConfig(
            "choose either --input or --microphone".to_string(),
        ));
    }
    if args.continuous && !args.wake_refs.is_empty() {
        return Err(VoiceError::InvalidConfig(
            "choose either --continuous or --wake-ref".to_string(),
        ));
    }
    if args.output.is_some() && args.playback {
        return Err(VoiceError::InvalidConfig(
            "choose either --output or --playback".to_string(),
        ));
    }
    if args.text.is_some() && (args.input.is_some() || args.microphone) {
        return Err(VoiceError::InvalidConfig(
            "--text cannot be combined with audio input".to_string(),
        ));
    }
    if args.asr_executable.is_some() && args.tinyasr_worker.is_some() {
        return Err(VoiceError::InvalidConfig(
            "choose one ASR provider".to_string(),
        ));
    }
    if args.tinyasr_worker.is_none()
        && (args.tinyasr_model.is_some()
            || args.tinyasr_fr_model.is_some()
            || args.tinyasr_vad.is_some()
            || args.tinyasr_finished)
    {
        return Err(VoiceError::InvalidConfig(
            "TinyASR options require --tinyasr-worker".to_string(),
        ));
    }
    if args.tinyasr_worker.is_some()
        && (args.tinyasr_model.is_none() || args.tinyasr_vad.is_none())
    {
        return Err(VoiceError::InvalidConfig(
            "TinyASR requires --tinyasr-model and --tinyasr-vad".to_string(),
        ));
    }
    if args.tinyasr_fr_model.is_some() && args.tinyasr_model.is_none() {
        return Err(VoiceError::InvalidConfig(
            "--tinyasr-fr-model requires --tinyasr-model for English".to_string(),
        ));
    }
    if args.tinyasr_worker.is_some()
        && args.language.unwrap_or(Language::Auto) == Language::Auto
    {
        return Err(VoiceError::InvalidConfig(
            "TinyASR requires --language en or fr; automatic language identification is not configured".to_string(),
        ));
    }
    if args.asr_executable.is_none() && !args.asr_args.is_empty() {
        return Err(VoiceError::InvalidConfig(
            "--asr-arg requires --asr-executable".to_string(),
        ));
    }
    if args.tts_executable.is_some() && args.espeak_worker.is_some() {
        return Err(VoiceError::InvalidConfig(
            "choose either --tts-executable or --espeak-worker".to_string(),
        ));
    }
    if args.tts_executable.is_none() && !args.tts_args.is_empty() {
        return Err(VoiceError::InvalidConfig(
            "--tts-arg requires --tts-executable".to_string(),
        ));
    }
    if (args.tts_executable.is_some() || args.espeak_worker.is_some())
        && args.language.unwrap_or(Language::Auto) == Language::Auto
    {
        return Err(VoiceError::InvalidConfig(
            "native TTS requires --language en or fr".to_string(),
        ));
    }
    if args.timeout_ms == 0 || args.threads == 0 || args.beam == 0 {
        return Err(VoiceError::InvalidConfig(
            "timeout, threads and beam must be positive".to_string(),
        ));
    }
    Ok(())
}

fn parse_args() -> VoiceResult<Option<Args>> {
    let mut args = Args {
        threads: 2,
        beam: 4,
        timeout_ms: 120_000,
        ..Args::default()
    };
    let mut iterator = std::env::args().skip(1);
    while let Some(argument) = iterator.next() {
        let mut value = |name: &str| {
            iterator.next().ok_or_else(|| {
                VoiceError::InvalidConfig(format!("{name} requires a value"))
            })
        };
        match argument.as_str() {
            "--input" => args.input = Some(PathBuf::from(value("--input")?)),
            "--microphone" => args.microphone = true,
            "--continuous" => args.continuous = true,
            "--list-devices" => args.list_devices = true,
            "--text" => args.text = Some(value("--text")?),
            "--transcript" => args.transcript = Some(value("--transcript")?),
            "--language" => {
                args.language = Some(match value("--language")?.as_str() {
                    "auto" => Language::Auto,
                    "en" | "en-US" => Language::English,
                    "fr" | "fr-FR" => Language::French,
                    other => {
                        return Err(VoiceError::InvalidConfig(format!(
                            "unsupported language {other}; use auto, en or fr"
                        )));
                    }
                })
            }
            "--output" => args.output = Some(PathBuf::from(value("--output")?)),
            "--events" => args.events = Some(PathBuf::from(value("--events")?)),
            "--playback" => args.playback = true,
            "--asr-executable" => {
                args.asr_executable = Some(PathBuf::from(value("--asr-executable")?));
            }
            "--asr-arg" => args.asr_args.push(value("--asr-arg")?),
            "--tinyasr-worker" => {
                args.tinyasr_worker = Some(PathBuf::from(value("--tinyasr-worker")?));
            }
            "--tinyasr-model" => {
                args.tinyasr_model = Some(PathBuf::from(value("--tinyasr-model")?));
            }
            "--tinyasr-fr-model" => {
                args.tinyasr_fr_model = Some(PathBuf::from(value("--tinyasr-fr-model")?));
            }
            "--tinyasr-finished" => args.tinyasr_finished = true,
            "--tinyasr-vad" => {
                args.tinyasr_vad = Some(PathBuf::from(value("--tinyasr-vad")?));
            }
            "--tts-executable" => {
                args.tts_executable = Some(PathBuf::from(value("--tts-executable")?));
            }
            "--tts-arg" => args.tts_args.push(value("--tts-arg")?),
            "--espeak-worker" => {
                args.espeak_worker = Some(PathBuf::from(value("--espeak-worker")?));
            }
            "--voice" => args.voice = Some(value("--voice")?),
            "--wake-ref" => args.wake_refs.push(PathBuf::from(value("--wake-ref")?)),
            "--wake-name" => args.wake_name = Some(value("--wake-name")?),
            "--threads" => {
                args.threads = value("--threads")?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid thread count".to_string()))?;
            }
            "--beam" => {
                args.beam = value("--beam")?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid beam width".to_string()))?;
            }
            "--timeout-ms" => {
                args.timeout_ms = value("--timeout-ms")?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid timeout".to_string()))?;
            }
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
    Ok(Some(args))
}

fn numbered_path(path: &PathBuf, index: usize) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}-{index}.{extension}"))
}

fn print_help() {
    println!("voice-demo [OPTIONS]\n\
        --input FILE              WAV/FLAC/Opus → VAD → ASR → mock Core → TTS → output\n\
        --microphone             Capture the default microphone; push-to-talk is the default\n\
        --continuous             Use continuous microphone capture instead of push-to-talk\n\
        --text TEXT              Send text directly to the Core contract\n\
        --language auto|en|fr    Requested language (default auto)\n\
        --transcript TEXT        Mock ASR transcript; never represents recognition\n\
        --output FILE.wav        Save mock/played audio; no file is retained by default\n\
        --events FILE.jsonl      Save structured voice events\n\
        --playback               Use the default audio output (native-audio feature)\n\
        --asr-executable PATH    Trusted native ASR executable\n\
        --asr-arg ARG            ASR argument; supports {{audio}}, {{language}}, {{output}}\n\
        --tinyasr-worker PATH    Separate GPL TinyASR worker executable\n\
        --tinyasr-model FILE     TinyASR English .tzf model\n\
        --tinyasr-fr-model FILE  Optional separate TinyASR French .tzf model\n\
        --tinyasr-finished       Use finished-recording decoder instead of streaming\n\
        --tinyasr-vad FILE       Silero VAD .onnx model\n\
        --tts-executable PATH    Trusted native TTS executable\n\
        --tts-arg ARG            TTS argument; supports {{text}}, {{language}}, {{voice}}, {{output}}\n\
        --espeak-worker PATH     Separate GPL eSpeak NG worker executable\n\
        --wake-ref FILE          Wake-word reference WAV (repeat; enables wake mode)\n\
        --wake-name NAME         Wake-word label (default jarvis)\n\
        --list-devices           Enumerate CPAL devices\n\
        --threads N              TinyASR worker threads (default 2)\n\
        --beam N                 TinyASR beam width (default 4)\n\
        --timeout-ms N           Native provider timeout (default 120000)");
}
