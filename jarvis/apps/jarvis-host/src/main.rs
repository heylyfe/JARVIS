use desktop_agent::control::ControlClient;
use jarvis_core::llama_server::{LlamaDevice, LlamaServerConfig, LlamaServerProvider};
use jarvis_core::model::{ModelRole, ModelSpec};
#[cfg(windows)]
use jarvis_host::{engines_memory, OwnEngines, ResourceEngineActivity, WithSession};
use jarvis_host::{
    load_host_settings, look_for_engine_updates, platform_hotkey, platform_panic_hotkey,
    run_host_watched, ActivityPoll, FakeAudioInput, FixedActivity, HostControl, HostCoreAdapter,
    HostRenderer, HostSettings, HostWatch, HotkeyBackend, NoopHotkey, NoteVault, QuietTts,
    VoiceAppTable, VoiceHost, ECHO_PANIC_HOTKEY,
};

#[cfg(feature = "native-audio")]
use jarvis_host::RestartingTtsProvider;
#[cfg(any(not(windows), not(feature = "native-audio")))]
use jarvis_host::ConsoleTts;
#[cfg(not(feature = "native-audio"))]
use jarvis_host::SilentAudioInput;
use jarvis_pill::{PillConfig, PillFrame};
use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::asr::{AsrCapabilities, AsrProvider, ServedAsrProvider};
use lyfe_voice::contract::Language;
use lyfe_voice::vad::AudioSegment;
use lyfe_voice::{CancellationToken, Transcription, VoiceResult};
#[cfg(feature = "native-audio")]
use lyfe_voice::cpal_io::{CpalAudioInput, CpalAudioOutput};
use lyfe_voice::io::{AudioInput, AudioOutput, NullAudioOutput};
use lyfe_voice::metrics::MetricsSnapshot;
use lyfe_voice::pipeline::{CaptureMode, PipelineConfig};
#[cfg(feature = "native-audio")]
use lyfe_voice::pocket::PocketTtsProvider;
use lyfe_voice::tts::MockTtsProvider;
#[cfg(feature = "native-audio")]
use lyfe_voice::tts::ProcessTtsProvider;
use lyfe_voice::wake_word::{
    DisabledWakeWord, TemplateWakeWord, TemplateWakeWordConfig, WakeWordDetector,
};
use lyfe_voice::TtsProvider;
#[cfg(windows)]
use notifications_core::windows::WindowsPresence;
use notifications_core::PolicyState;
#[cfg(not(windows))]
use notifications_core::{FixedPresence, SystemPresence};
#[cfg(windows)]
use resource_engine::PolicyConfig;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::Duration;

#[cfg(windows)]
use resource_engine_bench::sensors::{SensorOptions, WindowsSensorSource};

type AudioPair = (Arc<dyn AudioInput>, Arc<dyn AudioOutput>);

const WORKER_TIMEOUT: Duration = Duration::from_secs(30);

enum Command {
    Disabled,
    MicTest(SettingsOptions),
    Run(Box<LiveOptions>),
}

#[derive(Default)]
struct SettingsOptions {
    path: Option<PathBuf>,
}

struct LiveOptions {
    settings: SettingsOptions,
    enabled: bool,
    tinyasr_worker: Option<PathBuf>,
    tinyasr_model: Option<PathBuf>,
    tinyasr_vad: Option<PathBuf>,
    tinyasr_french_model: Option<PathBuf>,
    espeak_worker: Option<PathBuf>,
    pocket_tts: Option<PathBuf>,
    pocket_home: Option<PathBuf>,
    voice: Option<String>,
    game_allowlist: Option<PathBuf>,
    vault_root: Option<PathBuf>,
    wake_refs: Vec<PathBuf>,
    language: Language,
    llama: LlamaOptions,
}

/// LFM 3 or another GGUF model, run by llama.cpp's own server program.
#[derive(Default)]
struct LlamaOptions {
    server: Option<PathBuf>,
    model: Option<PathBuf>,
    key: Option<PathBuf>,
    port: Option<u16>,
    gpu: Option<String>,
    threads: Option<usize>,
}

impl Default for LiveOptions {
    fn default() -> Self {
        Self {
            settings: SettingsOptions::default(),
            enabled: false,
            tinyasr_worker: None,
            tinyasr_model: None,
            tinyasr_vad: None,
            tinyasr_french_model: None,
            espeak_worker: None,
            pocket_tts: None,
            pocket_home: None,
            voice: None,
            game_allowlist: None,
            vault_root: None,
            wake_refs: Vec::new(),
            language: Language::English,
            llama: LlamaOptions::default(),
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("jarvis-host: {error}");
        std::process::exit(2);
    }
}

fn run() -> Result<(), String> {
    match parse_args()? {
        Command::Disabled => {
            println!("jarvis-host is off by default; no audio or workers were started.");
            print_usage();
            Ok(())
        }
        Command::MicTest(options) => run_mic_test(options),
        Command::Run(options) => run_live(*options),
    }
}

fn parse_args() -> Result<Command, String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h" | "help") {
        return Ok(Command::Disabled);
    }
    let command = args.remove(0);
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h" | "help"))
    {
        return Ok(Command::Disabled);
    }
    match command.as_str() {
        "mic-test" => Ok(Command::MicTest(parse_settings_args(args)?)),
        "run" => parse_live_args(args).map(|options| Command::Run(Box::new(options))),
        _ => Err(format!("unknown command {command:?}\n{}", usage())),
    }
}

fn parse_settings_args(args: Vec<String>) -> Result<SettingsOptions, String> {
    let mut options = SettingsOptions::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--settings" => {
                options.path = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--settings requires a path".to_string())?,
                ));
            }
            "--help" | "-h" => return Ok(options),
            _ => return Err(format!("unknown mic-test argument {arg:?}\n{}", usage())),
        }
    }
    Ok(options)
}

fn parse_live_args(args: Vec<String>) -> Result<LiveOptions, String> {
    let mut options = LiveOptions::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .ok_or_else(|| format!("{name} requires a value"))
        };
        match arg.as_str() {
            "--enabled" => options.enabled = true,
            "--settings" => options.settings.path = Some(PathBuf::from(value("--settings")?)),
            "--tinyasr-worker" => {
                options.tinyasr_worker = Some(PathBuf::from(value("--tinyasr-worker")?));
            }
            "--tinyasr-model" => {
                options.tinyasr_model = Some(PathBuf::from(value("--tinyasr-model")?));
            }
            "--tinyasr-vad" => {
                options.tinyasr_vad = Some(PathBuf::from(value("--tinyasr-vad")?));
            }
            "--tinyasr-french-model" => {
                options.tinyasr_french_model =
                    Some(PathBuf::from(value("--tinyasr-french-model")?));
            }
            "--espeak-worker" => {
                options.espeak_worker = Some(PathBuf::from(value("--espeak-worker")?));
            }
            "--pocket-tts" => options.pocket_tts = Some(value("--pocket-tts")?.into()),
            "--pocket-home" => options.pocket_home = Some(value("--pocket-home")?.into()),
            "--voice" => options.voice = Some(value("--voice")?),
            "--game-allowlist" => {
                options.game_allowlist = Some(PathBuf::from(value("--game-allowlist")?));
            }
            "--vault-root" => {
                options.vault_root = Some(PathBuf::from(value("--vault-root")?));
            }
            "--llama-server" => options.llama.server = Some(value("--llama-server")?.into()),
            "--llama-model" => options.llama.model = Some(value("--llama-model")?.into()),
            "--llama-key" => options.llama.key = Some(value("--llama-key")?.into()),
            "--llama-gpu" => options.llama.gpu = Some(value("--llama-gpu")?),
            "--llama-port" => {
                options.llama.port = Some(
                    value("--llama-port")?
                        .parse()
                        .map_err(|_| "--llama-port must be 1 to 65535".to_string())?,
                );
            }
            "--llama-threads" => {
                options.llama.threads = Some(
                    value("--llama-threads")?
                        .parse()
                        .map_err(|_| "--llama-threads must be a number".to_string())?,
                );
            }
            "--wake-ref" => options.wake_refs.push(PathBuf::from(value("--wake-ref")?)),
            "--language" => {
                options.language = match value("--language")?.as_str() {
                    "en" => Language::English,
                    "fr" => Language::French,
                    _ => return Err("--language must be en or fr".to_string()),
                };
            }
            "--help" | "-h" => return Ok(LiveOptions::default()),
            _ => return Err(format!("unknown run argument {arg:?}\n{}", usage())),
        }
    }
    Ok(options)
}

fn run_mic_test(options: SettingsOptions) -> Result<(), String> {
    let settings = load_host_settings(options.path)?;
    let hotkey_label = settings.push_to_talk_hotkey.label();
    let pill_config = settings.pill;
    let config = PipelineConfig {
        capture_mode: CaptureMode::PushToTalk,
        language: Language::English,
        barge_in: false,
        ..PipelineConfig::default()
    };
    let host = VoiceHost::new(
        config,
        Arc::new(FakeAudioInput::mic_test()),
        Arc::new(MockAsrProvider::new("mic test", Language::English)),
        Arc::new(MockTtsProvider::default()),
        Arc::new(NullAudioOutput),
        Box::new(DisabledWakeWord),
    )
    .map_err(|error| error.to_string())?;
    let (_sender, controls) = mpsc::channel();
    let mut activity = FixedActivity::new(PolicyState::Normal);
    println!("mic-test: scripted fake audio; no real microphone or speaker is used.");
    println!(
        "mic-test: push-to-talk hotkey setting is {hotkey_label}; global registration is not used."
    );
    let mut hotkey = NoopHotkey;
    let metrics = run_frontend(
        host,
        &mut activity,
        &mut hotkey,
        pill_config,
        controls,
        true,
        None,
    )?;
    println!("mic-test complete: {metrics:?}");
    Ok(())
}

fn run_live(options: LiveOptions) -> Result<(), String> {
    if !options.enabled {
        println!("jarvis-host is off; pass --enabled to start Voice explicitly.");
        return Ok(());
    }
    #[cfg(feature = "native-audio")]
    let (tinyasr_worker, tinyasr_model, tinyasr_vad, espeak_worker) = required_workers(&options)?;
    let settings = load_host_settings(options.settings.path.clone())?;
    // Programs JARVIS's own engines run as, so the memory sensors can leave
    // their memory out. This includes workers found in the voice folder and
    // the engine Jarvis Settings started.
    let mut engines: Vec<PathBuf> = Vec::new();
    #[cfg(feature = "native-audio")]
    {
        engines.push(tinyasr_worker.clone());
        engines.push(espeak_worker.clone());
    }
    if let Some(pocket) = &options.pocket_tts {
        engines.push(pocket.clone());
    }
    let model = llama_model(&options.llama, settings.dflash2, &settings, &mut engines)?;
    if settings.engine_updates {
        look_for_engine_updates(options.llama.server.clone());
    }
    let hotkey = settings.push_to_talk_hotkey;
    let pill_config = settings.pill;
    #[cfg(feature = "native-audio")]
    let voice_dir = tinyasr_worker
        .parent()
        .map(Path::to_path_buf)
        .or_else(installed_voice_dir);
    #[cfg(feature = "native-audio")]
    let asr = make_asr(
        &options,
        &settings.jarvis,
        &tinyasr_worker,
        &tinyasr_model,
        &tinyasr_vad,
        voice_dir.as_deref(),
        &mut engines,
    );
    #[cfg(feature = "native-audio")]
    let espeak = make_tts(&espeak_worker)?;
    #[cfg(feature = "native-audio")]
    let pocket = pocket_tts(&options, Arc::clone(&espeak))?;
    #[cfg(feature = "native-audio")]
    let tts: Arc<dyn TtsProvider> = match &pocket {
        Some(pocket) => Arc::clone(pocket) as Arc<dyn TtsProvider>,
        None => espeak,
    };
    #[cfg(not(feature = "native-audio"))]
    let asr: Arc<dyn lyfe_voice::asr::AsrProvider> =
        Arc::new(MockAsrProvider::new("console-only", Language::English));
    #[cfg(not(feature = "native-audio"))]
    let tts: Arc<dyn TtsProvider> = Arc::new(MockTtsProvider::default());
    // Quiet hours mute speech inside the host's TTS wrapper, so Jarvis and
    // Echo stay quiet without changing Echo or the voice pipeline.
    let quiet_speech = Arc::new(AtomicBool::new(false));
    let tts: Arc<dyn TtsProvider> = Arc::new(QuietTts::new(tts, Arc::clone(&quiet_speech)));
    // Outside the quiet-hours wrapper: a muted answer can still be read.
    #[cfg(any(not(windows), not(feature = "native-audio")))]
    let tts: Arc<dyn TtsProvider> = Arc::new(ConsoleTts::new(tts));
    let watch = HostWatch::new(settings.jarvis_paths.clone())
        .with_quiet_flag(Arc::clone(&quiet_speech));
    let wake_word = make_wake_word(&options.wake_refs)?;
    let apps = VoiceAppTable::load_system()?;
    let notes = match &options.vault_root {
        Some(root) => NoteVault::new(root.clone()),
        None => NoteVault::from_user(),
    };
    let mut core = HostCoreAdapter::with_native_apps_and_notes(apps, notes)
        .map_err(|error| error.to_string())?;
    core.use_settings(options.settings.path.clone());
    core.use_jarvis_paths(&settings.jarvis_paths);
    #[cfg(feature = "native-audio")]
    core.allow_drafts(asr.drafts_allowed());
    #[cfg(not(windows))]
    core.ring_clock(daily_core::app::Config::for_user().clock_path());
    match model {
        Some((spec, provider)) => core
            .attach_model(spec, Box::new(provider), options.language)
            .map_err(|error| error.to_string())?,
        None => eprintln!("No language model is set, so only known commands work."),
    }
    #[cfg(feature = "native-audio")]
    if let Some(pocket) = pocket {
        let language = options.language;
        core.on_rest(move |rest| {
            if rest {
                pocket.rest();
            } else if let Err(error) = pocket.warm_up(language) {
                eprintln!("jarvis-host: {error}");
            }
        });
    }
    #[cfg(feature = "native-audio")]
    {
        let speech = Arc::clone(&asr);
        core.on_screen_free(move |free| {
            if !free {
                speech.rest();
            } else if let Err(error) = speech.warm_up() {
                eprintln!("jarvis-host: {error}");
            }
        });
    }
    let agent = ControlClient::from_env()?;
    // A wake word can be set off by a video, so only a held key gets hands-on.
    if settings.voice_drive && options.wake_refs.is_empty() {
        eprintln!("Voice control is on: say \"Echo, ...\". Esc twice or the talk key stops it.");
        core.attach_hands_on_agent(Arc::new(agent.with_voice_drive()))
    } else {
        core.attach_desktop_agent(Arc::new(agent))
    }
    .map_err(|error| error.to_string())?;
    let mut activity = live_activity(options.game_allowlist.as_deref(), &engines)?;
    #[cfg(not(windows))]
    eprintln!("Game and resource sensors are Windows-only; JARVIS runs without them on Linux.");
    let (input, output) = live_audio()?;
    #[cfg(not(feature = "native-audio"))]
    eprintln!(
        "Console mode: no microphone or speaker in this build; type Core commands here to get answers. Build with --features native-audio and worker paths for voice."
    );
    let capture_mode = if options.wake_refs.is_empty() {
        CaptureMode::PushToTalk
    } else {
        CaptureMode::WakeWord {
            listen_timeout_ms: 5_000,
        }
    };
    let config = PipelineConfig {
        language: options.language,
        capture_mode,
        barge_in: true,
        ..PipelineConfig::default()
    };
    let push_to_talk = matches!(config.capture_mode, CaptureMode::PushToTalk);
    let (sender, controls) = mpsc::channel();
    let mut hotkey: Box<dyn HotkeyBackend> = if push_to_talk {
        #[cfg(windows)]
        {
            let backend = platform_hotkey(hotkey, sender.clone())?;
            eprintln!("Push-to-talk global hotkey: {}", hotkey.label());
            backend
        }
        #[cfg(not(windows))]
        {
            let _ = platform_hotkey(hotkey, sender.clone())?;
            eprintln!(
                "Global push-to-talk hotkey {} is Windows-only; press Enter in the console to talk.",
                hotkey.label()
            );
            Box::new(NoopHotkey)
        }
    } else {
        // Wake-word mode has no push-to-talk key, but the Echo panic key
        // must still work from any app.
        #[cfg(windows)]
        {
            let backend = platform_panic_hotkey(sender.clone())?;
            eprintln!(
                "Echo panic key: {ECHO_PANIC_HOTKEY} (wake-word mode; push-to-talk is off)"
            );
            backend
        }
        #[cfg(not(windows))]
        {
            Box::new(NoopHotkey)
        }
    };
    let host = VoiceHost::with_core(config, input, asr, Arc::new(core), tts, output, wake_word)
        .map_err(|error| error.to_string())?;
    spawn_console_controls(sender, push_to_talk);
    let metrics = run_frontend(
        host,
        &mut activity,
        &mut *hotkey,
        pill_config,
        controls,
        false,
        Some(watch),
    )?;
    println!("jarvis-host stopped: {metrics:?}");
    Ok(())
}

/// The DFlash2 file in the model's own folder.
fn drafter_beside(model: &Path) -> Option<PathBuf> {
    let files = std::fs::read_dir(model.parent()?).ok()?;
    files.flatten().map(|file| file.path()).find(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name = name.to_lowercase();
        name.contains("dflash2") && name.ends_with(".gguf")
    })
}

/// Everything needed to start llama-server for the primary model.
struct LlamaChoice {
    server: PathBuf,
    model: PathBuf,
    key: PathBuf,
    port: u16,
    threads: Option<usize>,
    gpu: Option<String>,
    context_tokens: usize,
}

fn llama_provider(
    choice: LlamaChoice,
    dflash2: bool,
    attached: bool,
) -> Result<Option<(ModelSpec, LlamaServerProvider)>, String> {
    let bytes = std::fs::metadata(&choice.model)
        .map_err(|error| format!("cannot read the model {}: {error}", choice.model.display()))?
        .len();
    let mut config = LlamaServerConfig::new(
        choice.server.clone(),
        choice.model.clone(),
        choice.key.clone(),
        choice.port,
    );
    config.threads = choice.threads;
    config.keep_on_cancel = true;
    if let Some(name) = &choice.gpu {
        config.device = LlamaDevice::Gpu(name.clone());
    }
    const MIB: u64 = 1024 * 1024;
    let mut draft_bytes = 0;
    if dflash2 {
        let draft = drafter_beside(&choice.model);
        match (&choice.gpu, &draft) {
            (None, _) => eprintln!("DFlash2 needs --llama-gpu: a processor gets slower with it."),
            (_, None) => eprintln!("DFlash2 is on, but its file is not next to the model."),
            (_, Some(file)) => {
                let bytes = std::fs::metadata(&file).map_or(0, |file| file.len());
                draft_bytes = bytes.saturating_add(256 * MIB);
                config.draft_model = Some(file.to_path_buf());
            }
        }
    }
    let spec = ModelSpec {
        id: "primary".to_string(),
        role: ModelRole::Core,
        estimated_resident_bytes: bytes.saturating_add(256 * MIB),
        estimated_dedicated_vram_bytes: match &choice.gpu {
            Some(_) => bytes.saturating_add(512 * MIB).saturating_add(draft_bytes),
            None => 0,
        },
        estimated_shared_vram_bytes: 0,
        context_tokens: choice.context_tokens,
    };
    let provider = if attached {
        LlamaServerProvider::attached(config)
    } else {
        LlamaServerProvider::new(config)
    };
    Ok(Some((spec, provider)))
}

fn llama_model(
    options: &LlamaOptions,
    dflash2: bool,
    settings: &HostSettings,
    engines: &mut Vec<PathBuf>,
) -> Result<Option<(ModelSpec, LlamaServerProvider)>, String> {
    if options.server.is_none() && options.model.is_none() && options.key.is_none() {
        return llama_model_from_settings(dflash2, settings, engines);
    }
    let (server, model, key) = match (&options.server, &options.model, &options.key) {
        (Some(server), Some(model), Some(key)) => (server, model, key),
        _ => {
            return Err(
                "a language model needs --llama-server, --llama-model and --llama-key".to_string(),
            )
        }
    };
    engines.push(server.clone());
    llama_provider(
        LlamaChoice {
            server: server.clone(),
            model: model.clone(),
            key: key.clone(),
            port: options.port.unwrap_or(9931),
            threads: options.threads,
            gpu: options.gpu.clone(),
            context_tokens: 8192,
        },
        dflash2,
        false,
    )
}

/// No --llama-* flags: use the engine, model, key file and settings that the
/// Jarvis settings screen saved. The settings screen owns that engine, so the
/// host attaches to it instead of starting a second llama-server.
fn llama_model_from_settings(
    dflash2: bool,
    host: &HostSettings,
    engines: &mut Vec<PathBuf>,
) -> Result<Option<(ModelSpec, LlamaServerProvider)>, String> {
    let jarvis = &host.jarvis;
    let paths = &host.jarvis_paths;
    let Some(choice) = jarvis_settings::catalog::engine("llama.cpp") else {
        return Ok(None);
    };
    let server = jarvis
        .llama_server_path
        .clone()
        .filter(|path| path.is_file())
        .or_else(|| {
            jarvis_settings::catalog::find_installed(choice, &jarvis.models_dir, None)
                .map(|found| found.path)
        });
    let Some(server) = server else {
        eprintln!(
            "llama.cpp is not installed in Jarvis settings; no language model is started."
        );
        return Ok(None);
    };
    let model = match &jarvis.engine.model_path {
        Some(explicit) if explicit.is_file() => Some(explicit.clone()),
        Some(explicit) => {
            eprintln!(
                "The configured llama.cpp model was not found: {}; no language model is started.",
                explicit.display()
            );
            None
        }
        None => jarvis_settings::catalog::model(&jarvis.main_brain).and_then(|brain| {
            jarvis_settings::catalog::find_model_file(jarvis, brain)
        }),
    };
    let Some(model) = model else {
        eprintln!(
            "No .gguf model file for the main brain ({}) was found in {}; no language model is started.",
            jarvis.main_brain,
            jarvis.models_dir.display()
        );
        return Ok(None);
    };
    if let Err(error) = jarvis_settings::engine::ensure_api_key(&paths.api_key_file) {
        eprintln!("jarvis-host: cannot prepare the llama.cpp API key: {error}");
        return Ok(None);
    }
    engines.push(server.clone());
    llama_provider(
        LlamaChoice {
            server,
            model,
            key: paths.api_key_file.clone(),
            port: jarvis.engine.port,
            threads: jarvis.engine.threads,
            gpu: jarvis.engine.gpu_device.clone(),
            context_tokens: jarvis.engine.context_tokens as usize,
        },
        dflash2,
        true,
    )
}

#[cfg(feature = "native-audio")]
const TINYASR_WORKER: &str = "tinyasr-worker";
#[cfg(feature = "native-audio")]
const ESPEAK_WORKER: &str = "espeak-ng-worker";
#[cfg(feature = "native-audio")]
const TINYASR_MODEL: &str = "en-ru-uk.tzf";
#[cfg(feature = "native-audio")]
const TINYASR_VAD: &str = "silero_vad.onnx";

/// The `voice` folder next to the running program (`~/.local/bin/voice` when
/// installed, or the release zip root).
#[cfg(feature = "native-audio")]
fn installed_voice_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("voice"))
}

#[cfg(feature = "native-audio")]
fn voice_files_in(dir: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    (
        dir.join(TINYASR_WORKER),
        dir.join(TINYASR_MODEL),
        dir.join(TINYASR_VAD),
        dir.join(ESPEAK_WORKER),
    )
}

#[cfg(feature = "native-audio")]
fn validate_workers(
    paths: (PathBuf, PathBuf, PathBuf, PathBuf),
) -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
    for (label, path) in [
        ("TinyASR worker", &paths.0),
        ("TinyASR model", &paths.1),
        ("TinyASR VAD", &paths.2),
        ("eSpeak worker", &paths.3),
    ] {
        if !path.is_file() {
            return Err(format!("{label} is not a file: {}", path.display()));
        }
    }
    Ok(paths)
}

#[cfg(feature = "native-audio")]
fn discover_workers() -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
    let dir = installed_voice_dir().ok_or_else(|| {
        "cannot find the folder that holds jarvis-host. Pass --tinyasr-worker, --tinyasr-model, --tinyasr-vad and --espeak-worker.".to_string()
    })?;
    let paths = voice_files_in(&dir);
    let missing: Vec<&str> = [
        (TINYASR_WORKER, &paths.0),
        (TINYASR_MODEL, &paths.1),
        (TINYASR_VAD, &paths.2),
        (ESPEAK_WORKER, &paths.3),
    ]
    .into_iter()
    .filter(|(_, path)| !path.is_file())
    .map(|(name, _)| name)
    .collect();
    if !missing.is_empty() {
        return Err(format!(
            "JARVIS voice files are missing from {}: {}. Run install.sh again with the full Linux release zip (the voice folder holds the workers, en-ru-uk.tzf and silero_vad.onnx), or pass --tinyasr-worker, --tinyasr-model, --tinyasr-vad and --espeak-worker.",
            dir.display(),
            missing.join(", ")
        ));
    }
    validate_workers(paths)
}

#[cfg(feature = "native-audio")]
fn required_workers(options: &LiveOptions) -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
    match (
        &options.tinyasr_worker,
        &options.tinyasr_model,
        &options.tinyasr_vad,
        &options.espeak_worker,
    ) {
        (Some(worker), Some(model), Some(vad), Some(espeak)) => validate_workers((
            worker.clone(),
            model.clone(),
            vad.clone(),
            espeak.clone(),
        )),
        (None, None, None, None) => discover_workers(),
        _ => Err(concat!(
            "--enabled requires --tinyasr-worker, --tinyasr-model, ",
            "--tinyasr-vad and --espeak-worker"
        )
        .to_string()),
    }
}

const TRANSCRIBE_WORKER: &str = "transcribe-worker";
const SPEECH_VAD_GGUF: &str = "silero-vad-v6.2-F32.gguf";
const SPEECH_FALLBACK_FILE: &str = "speech-fallback.txt";
const SPEECH_THREADS: &str = "4";

struct SpeechPlan {
    /// The worker program to run, or None to use TinyASR.
    worker: Option<PathBuf>,
    args: Vec<String>,
    name: &'static str,
    /// Plain words when the saved choice cannot run and TinyASR stands in.
    fallback: Option<String>,
    drafts: bool,
}

/// Picks the speech worker from the saved choice. A missing, half-downloaded
/// or unknown model, or a worker or Silero VAD file that is not there, falls
/// back to TinyASR with a plain message. `--tinyasr-*` flags force TinyASR.
fn plan_speech(
    jarvis: &jarvis_settings::settings::JarvisSettings,
    tinyasr_override: bool,
    voice_dir: Option<&Path>,
) -> SpeechPlan {
    let tiny = |fallback: Option<String>| SpeechPlan {
        worker: None,
        args: Vec::new(),
        name: "tinyasr",
        fallback,
        drafts: true,
    };
    if tinyasr_override {
        return tiny(None);
    }
    let Some(choice) = jarvis_settings::catalog::speech_model(&jarvis.speech_model) else {
        return tiny(Some(format!(
            "The saved speech model \"{}\" is not in the list. Falling back to TinyASR.",
            jarvis.speech_model
        )));
    };
    let drafts = choice.memory_gb <= jarvis_settings::catalog::PAUSE_DRAFT_MAX_MEMORY_GB;
    if choice.included {
        return SpeechPlan {
            worker: None,
            args: Vec::new(),
            name: choice.id,
            fallback: None,
            drafts,
        };
    }
    if let Some(problem) = jarvis_settings::catalog::speech_model_problem(&jarvis.models_dir, choice) {
        return tiny(Some(format!("{problem} Falling back to TinyASR.")));
    }
    if !jarvis_settings::catalog::speech_model_ready(&jarvis.models_dir, choice) {
        return tiny(Some(format!(
            "{} is not downloaded yet. Falling back to TinyASR.",
            choice.name
        )));
    }
    let Some(dir) = voice_dir else {
        return tiny(Some(format!(
            "The voice folder was not found, so {} cannot start. Falling back to TinyASR.",
            choice.name
        )));
    };
    let worker = dir.join(TRANSCRIBE_WORKER);
    if !worker.is_file() {
        return tiny(Some(format!(
            "{TRANSCRIBE_WORKER} is missing from {}, so {} cannot start. Falling back to TinyASR.",
            dir.display(),
            choice.name
        )));
    }
    let vad = dir.join(SPEECH_VAD_GGUF);
    if !vad.is_file() {
        return tiny(Some(format!(
            "{SPEECH_VAD_GGUF} is missing from {}, so {} cannot run without a silence gate. Falling back to TinyASR.",
            dir.display(),
            choice.name
        )));
    }
    let Some(model) = jarvis_settings::catalog::speech_model_path(&jarvis.models_dir, choice) else {
        return tiny(Some(format!(
            "{} has no model file. Falling back to TinyASR.",
            choice.name
        )));
    };
    let args = vec![
        "--model".to_string(),
        model.to_string_lossy().into_owned(),
        "--vad".to_string(),
        vad.to_string_lossy().into_owned(),
        "--threads".to_string(),
        SPEECH_THREADS.to_string(),
        "--serve".to_string(),
    ];
    SpeechPlan {
        worker: Some(worker),
        args,
        name: choice.id,
        fallback: None,
        drafts,
    }
}

/// The chosen speech worker with TinyASR behind it. If the worker fails to
/// start or answer, JARVIS says so in the log and in Settings and listens
/// with TinyASR instead of going deaf.
struct HostSpeechAsr {
    primary: Option<Arc<ServedAsrProvider>>,
    tinyasr: Arc<ServedAsrProvider>,
    primary_name: &'static str,
    models_dir: PathBuf,
    failed: AtomicBool,
    drafts: bool,
}

impl HostSpeechAsr {
    fn fallback_path(&self) -> PathBuf {
        self.models_dir.join(SPEECH_FALLBACK_FILE)
    }

    fn note_fallback(&self, note: &str) {
        eprintln!("jarvis-host: {note}");
        let path = self.fallback_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, note);
    }

    fn clear_fallback_note(&self) {
        let _ = std::fs::remove_file(self.fallback_path());
    }

    fn primary_failed(&self, error: impl std::fmt::Display) {
        if !self.failed.swap(true, Ordering::SeqCst) {
            self.note_fallback(&format!(
                "{} failed ({error}). JARVIS listens with TinyASR until the next start.",
                self.primary_name
            ));
        }
    }

    fn primary_active(&self) -> Option<&Arc<ServedAsrProvider>> {
        self.primary
            .as_ref()
            .filter(|_| !self.failed.load(Ordering::SeqCst))
    }

    /// Starts the chosen worker, or TinyASR when the chosen one cannot run.
    fn warm_up(&self) -> VoiceResult<()> {
        if let Some(primary) = self.primary_active() {
            match primary.warm_up() {
                Ok(()) => {
                    self.clear_fallback_note();
                    return Ok(());
                }
                Err(error) => self.primary_failed(error),
            }
        }
        self.tinyasr.warm_up()
    }

    /// Ends the workers and frees their memory until the next sentence.
    fn rest(&self) {
        if let Some(primary) = &self.primary {
            primary.rest();
        }
        self.tinyasr.rest();
    }

    fn drafts_allowed(&self) -> bool {
        self.drafts
    }
}

impl AsrProvider for HostSpeechAsr {
    fn name(&self) -> &str {
        "jarvis-speech"
    }

    fn capabilities(&self) -> AsrCapabilities {
        match self.primary_active() {
            Some(primary) => primary.capabilities(),
            None => self.tinyasr.capabilities(),
        }
    }

    fn supported_languages(&self) -> Vec<Language> {
        self.tinyasr.supported_languages()
    }

    fn transcribe(
        &self,
        segment: &AudioSegment,
        language: Language,
        cancel: &CancellationToken,
        on_partial: &mut dyn FnMut(Transcription),
    ) -> VoiceResult<Transcription> {
        if let Some(primary) = self.primary_active() {
            match primary.transcribe(segment, language, cancel, on_partial) {
                Ok(transcription) => {
                    self.clear_fallback_note();
                    return Ok(transcription);
                }
                Err(error) => {
                    if cancel.is_cancelled() {
                        return Err(error);
                    }
                    self.primary_failed(error);
                }
            }
        }
        self.tinyasr.transcribe(segment, language, cancel, on_partial)
    }
}

fn make_asr(
    options: &LiveOptions,
    jarvis: &jarvis_settings::settings::JarvisSettings,
    worker: &Path,
    model: &Path,
    vad: &Path,
    voice_dir: Option<&Path>,
    engines: &mut Vec<PathBuf>,
) -> Arc<HostSpeechAsr> {
    let tinyasr_override = options.tinyasr_worker.is_some()
        || options.tinyasr_model.is_some()
        || options.tinyasr_vad.is_some()
        || options.tinyasr_french_model.is_some();
    let plan = plan_speech(jarvis, tinyasr_override, voice_dir);
    let mut args = vec![
        "--model".to_string(),
        model.to_string_lossy().into_owned(),
        "--vad".to_string(),
        vad.to_string_lossy().into_owned(),
        "--threads".to_string(),
        "2".to_string(),
        "--beam".to_string(),
        "4".to_string(),
        "--decode-mode".to_string(),
        "finished_recording".to_string(),
        "--serve".to_string(),
    ];
    if let Some(model) = &options.tinyasr_french_model {
        args.extend([
            "--french-model".to_string(),
            model.to_string_lossy().into_owned(),
        ]);
    }
    let tinyasr = Arc::new(ServedAsrProvider::new(
        "tinyasr-worker",
        worker,
        args,
        WORKER_TIMEOUT,
    ));
    let primary = plan.worker.as_ref().map(|path| {
        engines.push(path.clone());
        Arc::new(ServedAsrProvider::new(
            plan.name,
            path,
            plan.args.clone(),
            WORKER_TIMEOUT,
        ))
    });
    if let Some(note) = &plan.fallback {
        eprintln!("jarvis-host: {note}");
        let path = jarvis.models_dir.join(SPEECH_FALLBACK_FILE);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, note);
    } else {
        let _ = std::fs::remove_file(jarvis.models_dir.join(SPEECH_FALLBACK_FILE));
    }
    Arc::new(HostSpeechAsr {
        primary,
        tinyasr,
        primary_name: plan.name,
        models_dir: jarvis.models_dir.clone(),
        failed: AtomicBool::new(false),
        drafts: plan.drafts,
    })
}

#[cfg(feature = "native-audio")]
fn make_tts(worker: &Path) -> Result<Arc<dyn TtsProvider>, String> {
    let args = vec![
        "--one-shot".to_string(),
        "--text".to_string(),
        "{text}".to_string(),
        "--language".to_string(),
        "{language}".to_string(),
        "--output".to_string(),
        "{output}".to_string(),
    ];
    let provider = ProcessTtsProvider::new("espeak-ng-worker", worker, args, WORKER_TIMEOUT)
        .map_err(|error| error.to_string())?;
    Ok(Arc::new(RestartingTtsProvider::new(provider)))
}

/// JARVIS's own voice. eSpeak stays for when it is missing or at rest.
#[cfg(feature = "native-audio")]
fn pocket_tts(
    options: &LiveOptions,
    fallback: Arc<dyn TtsProvider>,
) -> Result<Option<Arc<PocketTtsProvider>>, String> {
    let (program, home) = match (&options.pocket_tts, &options.pocket_home) {
        (None, None) => return Ok(None),
        (Some(program), Some(home)) => (program, home),
        _ => return Err("--pocket-tts and --pocket-home belong together".to_string()),
    };
    if !program.is_file() {
        return Err(format!("Pocket TTS is not a file: {}", program.display()));
    }
    if !home.is_dir() {
        return Err(format!("Pocket TTS has no folder {}", home.display()));
    }
    let voice = options.voice.as_deref().unwrap_or("peter_yearsley");
    Ok(Some(Arc::new(PocketTtsProvider::new(
        program.clone(),
        home.clone(),
        voice.to_string(),
        fallback,
    ))))
}

fn make_wake_word(refs: &[PathBuf]) -> Result<Box<dyn WakeWordDetector>, String> {
    if refs.is_empty() {
        return Ok(Box::new(DisabledWakeWord));
    }
    Ok(Box::new(
        TemplateWakeWord::load("jarvis", refs, TemplateWakeWordConfig::default())
            .map_err(|error| error.to_string())?,
    ))
}

#[cfg(feature = "native-audio")]
fn live_audio() -> Result<AudioPair, String> {
    let input = CpalAudioInput;
    let output = CpalAudioOutput;
    if let Err(error) = input.check_available() {
        eprintln!("jarvis-host: microphone check failed: {error}");
        return Err(concat!(
            "No microphone was found. Connect a microphone and check that your sound card ",
            "and ALSA or PipeWire/PulseAudio are working (try 'arecord -l' and 'alsamixer'), ",
            "then start jarvis-host again."
        )
        .to_string());
    }
    if let Err(error) = output.check_available() {
        eprintln!("jarvis-host: speaker check failed: {error}");
        return Err(concat!(
            "No speaker was found. Connect speakers or headphones and check that your sound card ",
            "and ALSA or PipeWire/PulseAudio are working (try 'aplay -l' and 'alsamixer'), ",
            "then start jarvis-host again."
        )
        .to_string());
    }
    Ok((Arc::new(input), Arc::new(output)))
}

#[cfg(not(feature = "native-audio"))]
fn live_audio() -> Result<AudioPair, String> {
    Ok((Arc::new(SilentAudioInput), Arc::new(NullAudioOutput)))
}

#[cfg(windows)]
fn live_activity(
    allowlist: Option<&Path>,
    engines: &[PathBuf],
) -> Result<impl ActivityPoll, String> {
    let sensors = WindowsSensorSource::new(SensorOptions {
        game_allowlist: match allowlist {
            Some(path) => read_allowlist(path)?,
            None => Vec::new(),
        },
        ..SensorOptions::default()
    })?;
    // JARVIS's own models must not count as other programs taking memory.
    let engines = engines.to_vec();
    let sensors = OwnEngines::new(sensors, move || engines_memory(&engines));
    let memory = sensors.seen();
    let own = ResourceEngineActivity::new(PolicyConfig::default(), sensors)?;
    session_core::listen(|_| {});
    Ok(WithSession::new(own, session_core::gaming, session_core::performance).with_memory(memory))
}

#[cfg(not(windows))]
fn live_activity(_allowlist: Option<&Path>, _engines: &[PathBuf]) -> Result<FixedActivity, String> {
    // Windows-only sensors and Session. JARVIS still runs: quick answers,
    // models and typed console commands work, without game detection.
    Ok(FixedActivity::new(PolicyState::Normal))
}

#[cfg(windows)]
fn read_allowlist(path: &Path) -> Result<Vec<String>, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read game allowlist {}: {error}", path.display()))?;
    Ok(content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect())
}

fn run_frontend<A: ActivityPoll>(
    host: VoiceHost,
    activity: &mut A,
    hotkey: &mut dyn HotkeyBackend,
    pill_config: PillConfig,
    controls: mpsc::Receiver<HostControl>,
    initial_push_to_talk: bool,
    watch: Option<HostWatch>,
) -> Result<MetricsSnapshot, String> {
    #[cfg(windows)]
    let mut renderer = OverlayRenderer::new()?;
    #[cfg(not(windows))]
    let mut renderer = ConsoleRenderer::default();
    #[cfg(windows)]
    let presence = WindowsPresence;
    #[cfg(not(windows))]
    let presence = FixedPresence(SystemPresence::Available);
    run_host_watched(
        host,
        &mut renderer,
        activity,
        &presence,
        hotkey,
        pill_config,
        controls,
        initial_push_to_talk,
        watch,
    )
}

fn spawn_console_controls(sender: Sender<HostControl>, push_to_talk: bool) {
    std::thread::spawn(move || {
        if push_to_talk {
            eprintln!("Push-to-talk: Enter toggles; type Core commands; q then Enter quits.");
        } else {
            eprintln!("Wake word active; type Core commands; q then Enter quits.");
        }
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else {
                break;
            };
            let command = line.trim();
            if push_to_talk && command.is_empty() {
                if sender.send(HostControl::TogglePushToTalk).is_err() {
                    return;
                }
            } else if matches!(command, "q" | "quit" | "exit") {
                break;
            } else if !command.is_empty()
                && sender
                    .send(HostControl::SubmitText(command.to_string()))
                    .is_err()
            {
                return;
            }
        }
        let _ = sender.send(HostControl::Quit);
    });
}

#[cfg(not(windows))]
#[derive(Default)]
struct ConsoleRenderer {
    last: Option<String>,
}

#[cfg(not(windows))]
impl HostRenderer for ConsoleRenderer {
    fn show(&mut self, frame: &PillFrame) -> Result<(), String> {
        // One line per state: the microphone level and progress change many
        // times a second and would push the answer off the screen.
        let line = format!(
            "pill: {:?} with={} error={:?} notice={:?} dimmed={}",
            frame.state,
            frame.guest.unwrap_or("JARVIS"),
            frame.error,
            frame.notice,
            frame.dimmed
        );
        if self.last.as_deref() != Some(&line) {
            println!("{line}");
            self.last = Some(line);
        }
        Ok(())
    }

    fn heard(&mut self, text: &str) {
        println!("You: {text}");
    }

    fn hide(&mut self) -> Result<(), String> {
        if self.last.take().is_some() {
            println!("pill: Hidden");
        }
        Ok(())
    }
}

#[cfg(windows)]
struct OverlayRenderer(jarvis_pill::windows::Overlay);

#[cfg(windows)]
impl OverlayRenderer {
    fn new() -> Result<Self, String> {
        jarvis_pill::windows::Overlay::new()
            .map(Self)
            .map_err(|error| error.to_string())
    }
}

#[cfg(windows)]
impl HostRenderer for OverlayRenderer {
    fn show(&mut self, frame: &PillFrame) -> Result<(), String> {
        jarvis_pill::PillRenderer::show(&mut self.0, frame).map_err(|error| error.to_string())
    }

    fn hide(&mut self) -> Result<(), String> {
        jarvis_pill::PillRenderer::hide(&mut self.0).map_err(|error| error.to_string())
    }

    fn pump(&mut self) {
        self.0.pump();
    }
}

fn print_usage() {
    println!("{}", usage());
}

fn usage() -> &'static str {
    concat!(
        "Usage:\n",
        "  jarvis-host mic-test [--settings PATH]\n",
        "  jarvis-host run --enabled --tinyasr-worker PATH --tinyasr-model PATH ",
        "--tinyasr-vad PATH --espeak-worker PATH [--tinyasr-french-model PATH] ",
        "(--tinyasr-* flags force TinyASR and override the speech model saved in Settings) ",
        "[--game-allowlist FILE] [--vault-root DIR] [--wake-ref WAV ...] ",
        "[--language en|fr] [--settings PATH] ",
        "[--pocket-tts PATH --pocket-home DIR [--voice peter_yearsley]] ",
        "[--llama-server PATH --llama-model GGUF --llama-key FILE ",
        "[--llama-gpu Vulkan0] [--llama-port 9931] [--llama-threads N]]\n\n",
        "Without --features native-audio, run --enabled works in console mode: ",
        "answers print in the terminal and workers are not needed. With ",
        "--features native-audio, it needs the worker paths above. The pill overlay ",
        "window, global hotkey and game sensors are Windows-only; on Linux pill ",
        "states print in the terminal and Enter toggles push-to-talk. ",
        "No autostart, admin, or service installation is performed."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyfe_voice::CoreAdapter;

    fn fake_jarvis(port: u16, gpu: Option<&str>) -> (HostSettings, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("Jarvis/models");
        std::fs::create_dir_all(&models).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.resize(512, 0);
        std::fs::write(models.join("LFM3-1.7B-custom.gguf"), &bytes).unwrap();
        let server = dir.path().join("Jarvis/llama-server");
        std::fs::write(&server, "#!/bin/sh\n").unwrap();
        let path = dir.path().join("Jarvis/settings.json");
        let value = serde_json::json!({
            "version": 1,
            "main_brain": "lfm3-1.7b",
            "bigger_brain": "gemma4-12b",
            "models_dir": models,
            "llama_server_path": server,
            "engine": {
                "port": port,
                "context_tokens": 16384,
                "threads": 4,
                "gpu_device": gpu
            }
        });
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let settings = load_host_settings(Some(path)).unwrap();
        (settings, dir)
    }

    #[test]
    fn llama_model_without_flags_comes_from_jarvis_settings() {
        let (settings, _dir) = fake_jarvis(9944, Some("Vulkan0"));
        assert_eq!(settings.jarvis.engine.port, 9944);
        let mut engines = Vec::new();
        let (spec, _provider) = llama_model(
            &LlamaOptions::default(),
            false,
            &settings,
            &mut engines,
        )
        .unwrap()
        .expect("a model from Jarvis settings");
        assert_eq!(engines, vec![settings.jarvis.llama_server_path.clone().unwrap()]);
        assert_eq!(spec.context_tokens, 16384);
        assert!(spec.estimated_dedicated_vram_bytes > 0);
        assert_eq!(spec.estimated_shared_vram_bytes, 0);
        assert!(spec.estimated_resident_bytes >= 256 * 1024 * 1024);
        assert!(settings.jarvis_paths.api_key_file.is_file());
        let key = std::fs::read_to_string(&settings.jarvis_paths.api_key_file).unwrap();
        assert!(key.trim().len() >= 32);
    }

    #[test]
    fn llama_model_on_cpu_has_no_vram_estimate_and_missing_model_is_none() {
        let (settings, dir) = fake_jarvis(9944, None);
        let (spec, _provider) = llama_model(
            &LlamaOptions::default(),
            false,
            &settings,
            &mut Vec::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(spec.estimated_dedicated_vram_bytes, 0);
        std::fs::remove_file(dir.path().join("Jarvis/models/LFM3-1.7B-custom.gguf")).unwrap();
        assert!(llama_model(
            &LlamaOptions::default(),
            false,
            &settings,
            &mut Vec::new()
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn partial_llama_flags_are_still_an_error() {
        let (settings, _dir) = fake_jarvis(9944, None);
        let options = LlamaOptions {
            server: Some(PathBuf::from("/x/llama-server")),
            ..Default::default()
        };
        let error = llama_model(&options, false, &settings, &mut Vec::new()).unwrap_err();
        assert!(
            error.contains("--llama-server, --llama-model and --llama-key"),
            "{error}"
        );
    }

    fn speech_settings(dir: &Path, id: &str) -> jarvis_settings::settings::JarvisSettings {
        let path = dir.join("Jarvis/speech-settings.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let value = serde_json::json!({
            "version": 1,
            "speech_model": id,
            "models_dir": dir.join("Jarvis/models"),
        });
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        load_host_settings(Some(path)).unwrap().jarvis
    }

    fn ready_speech_file(settings: &jarvis_settings::settings::JarvisSettings, id: &str) -> PathBuf {
        let choice = jarvis_settings::catalog::speech_model(id).unwrap();
        let path = jarvis_settings::catalog::speech_model_path(&settings.models_dir, choice).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        #[cfg(unix)]
        {
            let file = std::fs::File::create(&path).unwrap();
            file.set_len(choice.size_bytes).unwrap();
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&path, b"x").unwrap();
        }
        path
    }

    fn voice_dir(dir: &Path, name: &str, worker: bool, vad: bool) -> PathBuf {
        let voice = dir.join(name);
        std::fs::create_dir_all(&voice).unwrap();
        if worker {
            std::fs::write(voice.join("transcribe-worker"), b"#!/bin/sh\n").unwrap();
        }
        if vad {
            std::fs::write(voice.join("silero-vad-v6.2-F32.gguf"), b"vad").unwrap();
        }
        voice
    }

    #[test]
    fn speech_choice_missing_or_half_downloaded_falls_back_to_tinyasr_with_plain_words() {
        let dir = tempfile::tempdir().unwrap();
        let settings = speech_settings(dir.path(), "cohere-transcribe-2-nano");
        let plan = plan_speech(&settings, false, None);
        assert!(plan.worker.is_none());
        assert!(plan.drafts);
        let note = plan.fallback.unwrap();
        assert!(note.contains("Cohere Transcribe 2 Nano is not downloaded yet"), "{note}");
        assert!(note.contains("TinyASR"), "{note}");

        // A half-downloaded file is never used.
        let path = ready_speech_file(&settings, "cohere-transcribe-2-nano");
        std::fs::File::options().write(true).open(&path).unwrap().set_len(100).unwrap();
        let plan = plan_speech(&settings, false, Some(&voice_dir(dir.path(), "voice-ok", true, true)));
        assert!(plan.worker.is_none());
        let note = plan.fallback.unwrap();
        assert!(note.contains("incomplete or damaged"), "{note}");
        assert!(note.contains("TinyASR"), "{note}");
    }

    #[test]
    fn speech_choice_without_worker_or_silero_vad_falls_back_to_tinyasr() {
        let dir = tempfile::tempdir().unwrap();
        let settings = speech_settings(dir.path(), "cohere-transcribe-2-nano");
        ready_speech_file(&settings, "cohere-transcribe-2-nano");
        let no_worker = voice_dir(dir.path(), "voice-no-worker", false, true);
        let plan = plan_speech(&settings, false, Some(&no_worker));
        assert!(plan.worker.is_none());
        let note = plan.fallback.unwrap();
        assert!(note.contains("transcribe-worker"), "{note}");
        assert!(note.contains("TinyASR"), "{note}");
        let no_vad = voice_dir(dir.path(), "voice-no-vad", true, false);
        let plan = plan_speech(&settings, false, Some(&no_vad));
        assert!(plan.worker.is_none());
        let note = plan.fallback.unwrap();
        assert!(note.contains("silero-vad-v6.2-F32.gguf"), "{note}");
        assert!(note.contains("TinyASR"), "{note}");
    }

    #[test]
    fn speech_unknown_choice_and_tinyasr_choice_are_handled() {
        let dir = tempfile::tempdir().unwrap();
        let settings = speech_settings(dir.path(), "nope");
        let plan = plan_speech(&settings, false, None);
        assert!(plan.worker.is_none());
        assert!(plan.fallback.unwrap().contains("not in the list"));
        let settings = speech_settings(dir.path(), "tinyasr");
        let plan = plan_speech(&settings, false, None);
        assert!(plan.worker.is_none());
        assert!(plan.fallback.is_none());
        assert!(plan.drafts);
    }

    #[cfg(unix)]
    #[test]
    fn ready_speech_model_uses_transcribe_worker_with_silero_and_big_models_skip_pause_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let settings = speech_settings(dir.path(), "parakeet-ultra");
        let model = ready_speech_file(&settings, "parakeet-ultra");
        let voice = voice_dir(dir.path(), "voice-ok", true, true);
        let options = LiveOptions::default();
        let mut engines = Vec::new();
        let asr = make_asr(
            &options,
            &settings,
            Path::new("/bin/true"),
            Path::new("/dev/null"),
            Path::new("/dev/null"),
            Some(&voice),
            &mut engines,
        );
        assert_eq!(engines, vec![voice.join("transcribe-worker")]);
        assert!(asr.primary.is_some());
        assert!(asr.drafts_allowed(), "Parakeet at 1.2 GB may still read drafts");
        let plan = plan_speech(&settings, false, Some(&voice));
        assert_eq!(plan.worker.unwrap(), voice.join("transcribe-worker"));
        assert_eq!(plan.name, "parakeet-ultra");
        assert!(plan.args.contains(&"--serve".to_string()));
        assert!(plan.args.contains(&model.to_string_lossy().into_owned()));
        assert!(plan.args.contains(&voice.join("silero-vad-v6.2-F32.gguf").to_string_lossy().into_owned()));
        assert!(plan.fallback.is_none());
        // Nano keeps pause drafts; Cohere 2 and Qwen 3 skip them.
        let nano = speech_settings(dir.path(), "cohere-transcribe-2-nano");
        ready_speech_file(&nano, "cohere-transcribe-2-nano");
        assert!(plan_speech(&nano, false, Some(&voice)).drafts);
        let cohere2 = speech_settings(dir.path(), "cohere-transcribe-2");
        ready_speech_file(&cohere2, "cohere-transcribe-2");
        let plan = plan_speech(&cohere2, false, Some(&voice));
        assert!(plan.worker.is_some());
        assert!(!plan.drafts);
        let qwen = speech_settings(dir.path(), "qwen3-asr-1.7b");
        ready_speech_file(&qwen, "qwen3-asr-1.7b");
        let plan = plan_speech(&qwen, false, Some(&voice));
        assert!(plan.worker.is_some());
        assert!(!plan.drafts);
        // --tinyasr-* flags override the saved choice.
        let forced = LiveOptions {
            tinyasr_worker: Some(PathBuf::from("/x/tinyasr-worker")),
            ..Default::default()
        };
        let mut engines = Vec::new();
        let asr = make_asr(
            &forced,
            &settings,
            Path::new("/bin/true"),
            Path::new("/dev/null"),
            Path::new("/dev/null"),
            Some(&voice),
            &mut engines,
        );
        assert!(asr.primary.is_none());
        assert!(engines.is_empty());
        assert!(!dir.path().join("Jarvis/models/speech-fallback.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn failing_speech_worker_falls_back_to_tinyasr_logs_and_writes_the_settings_note() {
        use lyfe_voice::vad::SegmentEndReason;
        let dir = tempfile::tempdir().unwrap();
        let settings = speech_settings(dir.path(), "cohere-transcribe-2-nano");
        let models = settings.models_dir.clone();
        let segment = AudioSegment {
            id: 7,
            samples: vec![0.1; 160],
            sample_rate: 16_000,
            start_sample: 0,
            end_sample: 160,
            reason: SegmentEndReason::EndOfStream,
        };
        let primary = ServedAsrProvider::new(
            "cohere-transcribe-2-nano",
            "/bin/sh",
            vec![
                "-c".to_string(),
                r#"while read -r line; do echo '{"error":"broken model"}'; done"#.to_string(),
            ],
            WORKER_TIMEOUT,
        );
        let tinyasr = ServedAsrProvider::new(
            "tinyasr-worker",
            "/bin/sh",
            vec![
                "-c".to_string(),
                r#"while read -r line; do echo '{"text":"hello from tiny"}'; done"#.to_string(),
            ],
            WORKER_TIMEOUT,
        );
        let asr = HostSpeechAsr {
            primary: Some(Arc::new(primary)),
            tinyasr: Arc::new(tinyasr),
            primary_name: "cohere-transcribe-2-nano",
            models_dir: models.clone(),
            failed: AtomicBool::new(false),
            drafts: true,
        };
        let cancel = CancellationToken::new();
        let heard = asr
            .transcribe(&segment, Language::English, &cancel, &mut |_| {})
            .unwrap();
        assert_eq!(heard.text, "hello from tiny");
        assert!(asr.failed.load(Ordering::SeqCst));
        let note = std::fs::read_to_string(models.join("speech-fallback.txt")).unwrap();
        assert!(note.contains("cohere-transcribe-2-nano failed"), "{note}");
        assert!(note.contains("broken model"), "{note}");
        assert!(note.contains("TinyASR"), "{note}");
        // The broken worker is not started again; TinyASR answers.
        let again = asr
            .transcribe(&segment, Language::French, &cancel, &mut |_| {})
            .unwrap();
        assert_eq!(again.text, "hello from tiny");
    }

    #[test]
    fn host_can_turn_pause_drafts_off() {
        let core = HostCoreAdapter::new().unwrap();
        assert!(core.wants_drafts());
        core.allow_drafts(false);
        assert!(!core.wants_drafts());
        core.allow_drafts(true);
        assert!(core.wants_drafts());
    }

    #[test]
    fn every_speech_choice_never_goes_deaf_when_its_model_is_missing() {
        for choice in jarvis_settings::catalog::SPEECH_MODELS {
            let dir = tempfile::tempdir().unwrap();
            let settings = speech_settings(dir.path(), choice.id);
            let plan = plan_speech(&settings, false, None);
            assert!(plan.worker.is_none(), "{} should not start without its file", choice.id);
            if choice.included {
                assert!(plan.fallback.is_none(), "{} is always available", choice.id);
            } else {
                let note = plan.fallback.unwrap_or_else(|| panic!("{} has no fallback note", choice.id));
                assert!(note.contains("TinyASR"), "{}: {note}", choice.id);
                assert!(note.contains("not downloaded yet") || note.contains("incomplete"), "{}: {note}", choice.id);
            }
        }
    }
}
