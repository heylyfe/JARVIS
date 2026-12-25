use desktop_agent::control::ControlClient;
use desktop_agent::EchoSettings;
use jarvis_core::llama_server::{LlamaDevice, LlamaServerConfig, LlamaServerProvider};
use jarvis_core::model::{ModelRole, ModelSpec};
use jarvis_host::{
    load_host_settings, look_for_engine_updates, platform_hotkey, run_host, ActivityPoll,
    FakeAudioInput, FixedActivity, HostControl, HostCoreAdapter, HostRenderer, HotkeyBackend,
    NoopHotkey, NoteVault, RestartingTtsProvider, VoiceAppTable, VoiceHost,
};
#[cfg(windows)]
use jarvis_host::{ResourceEngineActivity, WithSession};
use jarvis_pill::{PillConfig, PillFrame};
use lyfe_voice::asr::{MockAsrProvider, ServedAsrProvider};
use lyfe_voice::contract::Language;
#[cfg(feature = "native-audio")]
use lyfe_voice::cpal_io::{CpalAudioInput, CpalAudioOutput};
use lyfe_voice::io::{AudioInput, AudioOutput, NullAudioOutput};
use lyfe_voice::metrics::MetricsSnapshot;
use lyfe_voice::pipeline::{CaptureMode, PipelineConfig};
use lyfe_voice::pocket::PocketTtsProvider;
use lyfe_voice::tts::{MockTtsProvider, ProcessTtsProvider};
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
    )?;
    println!("mic-test complete: {metrics:?}");
    Ok(())
}

fn run_live(options: LiveOptions) -> Result<(), String> {
    if !options.enabled {
        println!("jarvis-host is off; pass --enabled to start Voice explicitly.");
        return Ok(());
    }
    let (tinyasr_worker, tinyasr_model, tinyasr_vad, espeak_worker) = required_workers(&options)?;
    let echo = EchoSettings::load(options.settings.path.as_deref())?;
    let settings = load_host_settings(options.settings.path.clone())?;
    let model = llama_model(&options.llama, settings.dflash2)?;
    if settings.engine_updates {
        look_for_engine_updates(options.llama.server.clone());
    }
    let hotkey = settings.push_to_talk_hotkey;
    let pill_config = settings.pill;
    let asr = make_asr(
        &tinyasr_worker,
        &tinyasr_model,
        &tinyasr_vad,
        options.tinyasr_french_model.as_deref(),
    );
    let espeak = make_tts(&espeak_worker)?;
    let pocket = pocket_tts(&options, Arc::clone(&espeak))?;
    let tts = match &pocket {
        Some(pocket) => Arc::clone(pocket) as Arc<dyn TtsProvider>,
        None => espeak,
    };
    let wake_word = make_wake_word(&options.wake_refs)?;
    let apps = VoiceAppTable::load_system()?;
    let notes = match &options.vault_root {
        Some(root) => NoteVault::new(root.clone()),
        None => NoteVault::from_user(),
    };
    let mut core = HostCoreAdapter::with_native_apps_and_notes(apps, notes)
        .map_err(|error| error.to_string())?;
    core.use_settings(options.settings.path.clone());
    match model {
        Some((spec, provider)) => core
            .attach_model(spec, Box::new(provider), options.language)
            .map_err(|error| error.to_string())?,
        None => eprintln!("No language model is set, so only known commands work."),
    }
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
    let speech = Arc::clone(&asr);
    core.on_screen_free(move |free| {
        if !free {
            speech.rest();
        } else if let Err(error) = speech.warm_up() {
            eprintln!("jarvis-host: {error}");
        }
    });
    let agent = ControlClient::from_env()?;
    // A wake word can be set off by a video, so only a held key gets hands-on.
    if echo.voice_drive && options.wake_refs.is_empty() {
        eprintln!("Voice control is on: say \"Echo, ...\". Esc twice or the talk key stops it.");
        core.attach_hands_on_agent(Arc::new(agent.with_voice_drive()))
    } else {
        core.attach_desktop_agent(Arc::new(agent))
    }
    .map_err(|error| error.to_string())?;
    let mut activity = live_activity(options.game_allowlist.as_deref())?;
    let (input, output) = live_audio()?;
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
        let backend = platform_hotkey(hotkey, sender.clone())?;
        eprintln!("Push-to-talk global hotkey: {}", hotkey.label());
        backend
    } else {
        Box::new(NoopHotkey)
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

fn llama_model(
    options: &LlamaOptions,
    dflash2: bool,
) -> Result<Option<(ModelSpec, LlamaServerProvider)>, String> {
    let (server, model, key) = match (&options.server, &options.model, &options.key) {
        (None, None, None) => return Ok(None),
        (Some(server), Some(model), Some(key)) => (server, model, key),
        _ => {
            return Err(
                "a language model needs --llama-server, --llama-model and --llama-key".to_string(),
            )
        }
    };
    let bytes = std::fs::metadata(model)
        .map_err(|error| format!("cannot read the model {}: {error}", model.display()))?
        .len();
    let mut config = LlamaServerConfig::new(
        server.clone(),
        model.clone(),
        key.clone(),
        options.port.unwrap_or(9931),
    );
    config.threads = options.threads;
    config.keep_on_cancel = true;
    if let Some(name) = &options.gpu {
        config.device = LlamaDevice::Gpu(name.clone());
    }
    const MIB: u64 = 1024 * 1024;
    let mut draft_bytes = 0;
    if dflash2 {
        let draft = drafter_beside(model);
        match (&options.gpu, &draft) {
            (None, _) => eprintln!("DFlash2 needs --llama-gpu: a processor gets slower with it."),
            (_, None) => eprintln!("DFlash2 is on, but its file is not next to the model."),
            (_, Some(file)) => {
                let bytes = std::fs::metadata(file).map_or(0, |file| file.len());
                draft_bytes = bytes.saturating_add(256 * MIB);
                config.draft_model = draft;
            }
        }
    }
    let spec = ModelSpec {
        id: "primary".to_string(),
        role: ModelRole::Core,
        estimated_resident_bytes: bytes.saturating_add(256 * MIB),
        estimated_dedicated_vram_bytes: match options.gpu {
            Some(_) => bytes.saturating_add(512 * MIB).saturating_add(draft_bytes),
            None => 0,
        },
        estimated_shared_vram_bytes: 0,
        context_tokens: 8192,
    };
    Ok(Some((spec, LlamaServerProvider::new(config))))
}

fn required_workers(options: &LiveOptions) -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
    let paths = match (
        &options.tinyasr_worker,
        &options.tinyasr_model,
        &options.tinyasr_vad,
        &options.espeak_worker,
    ) {
        (Some(worker), Some(model), Some(vad), Some(espeak)) => {
            (worker.clone(), model.clone(), vad.clone(), espeak.clone())
        }
        _ => {
            return Err(concat!(
                "--enabled requires --tinyasr-worker, --tinyasr-model, ",
                "--tinyasr-vad and --espeak-worker"
            )
            .to_string());
        }
    };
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

fn make_asr(
    worker: &Path,
    model: &Path,
    vad: &Path,
    french_model: Option<&Path>,
) -> Arc<ServedAsrProvider> {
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
    if let Some(model) = french_model {
        args.extend([
            "--french-model".to_string(),
            model.to_string_lossy().into_owned(),
        ]);
    }
    Arc::new(ServedAsrProvider::new(
        "tinyasr-worker",
        worker,
        args,
        WORKER_TIMEOUT,
    ))
}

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
    Ok((Arc::new(CpalAudioInput), Arc::new(CpalAudioOutput)))
}

#[cfg(not(feature = "native-audio"))]
fn live_audio() -> Result<AudioPair, String> {
    Err("live audio requires rebuilding with --features native-audio".to_string())
}

#[cfg(windows)]
fn live_activity(allowlist: Option<&Path>) -> Result<impl ActivityPoll, String> {
    let sensors = WindowsSensorSource::new(SensorOptions {
        game_allowlist: match allowlist {
            Some(path) => read_allowlist(path)?,
            None => Vec::new(),
        },
        ..SensorOptions::default()
    })?;
    let own = ResourceEngineActivity::new(PolicyConfig::default(), sensors)?;
    session_core::listen(|_| {});
    Ok(WithSession::new(
        own,
        session_core::gaming,
        session_core::performance,
    ))
}

#[cfg(not(windows))]
fn live_activity(_allowlist: Option<&Path>) -> Result<FixedActivity, String> {
    Err("live Resource Engine sensors require Windows; use mic-test for scripted audio".to_string())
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
) -> Result<MetricsSnapshot, String> {
    #[cfg(windows)]
    let mut renderer = OverlayRenderer::new()?;
    #[cfg(not(windows))]
    let mut renderer = ConsoleRenderer::default();
    #[cfg(windows)]
    let presence = WindowsPresence;
    #[cfg(not(windows))]
    let presence = FixedPresence(SystemPresence::Available);
    run_host(
        host,
        &mut renderer,
        activity,
        &presence,
        hotkey,
        pill_config,
        controls,
        initial_push_to_talk,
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
        let line = format!(
            "pill: {:?} with={} level={}/20 dots={} progress={:?} error={:?}",
            frame.state,
            frame.guest.unwrap_or("JARVIS"),
            (frame.level * 20.0).round() as u8,
            frame.dots,
            frame.progress.map(|value| (value * 20.0).round() as u8),
            frame.error
        );
        if self.last.as_deref() != Some(&line) {
            println!("{line}");
            self.last = Some(line);
        }
        Ok(())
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
        "[--game-allowlist FILE] [--vault-root DIR] [--wake-ref WAV ...] ",
        "[--language en|fr] [--settings PATH] ",
        "[--pocket-tts PATH --pocket-home DIR [--voice peter_yearsley]] ",
        "[--llama-server PATH --llama-model GGUF --llama-key FILE ",
        "[--llama-gpu Vulkan0] [--llama-port 9931] [--llama-threads N]]\n\n",
        "Live mode also requires Windows and --features native-audio. ",
        "No autostart, admin, or service installation is performed."
    )
}
