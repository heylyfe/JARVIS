use lyfe_voice::asr::MockAsrProvider;
use lyfe_voice::audio::{AudioData, CancellationToken};
use lyfe_voice::contract::{Language, TtsRequest};
use lyfe_voice::core_contract::{
    ContractSpeechToText, ContractTextToSpeech, run_asr_stdio_worker, run_tts_stdio_worker,
};
use lyfe_voice::error::{VoiceError, VoiceResult};
use lyfe_voice::tts::{TtsCapabilities, TtsProvider};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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

fn descendant_pid_file(base: &Path, depth: usize) -> PathBuf {
    let mut path = base.as_os_str().to_os_string();
    path.push(format!(".{depth}.pid"));
    PathBuf::from(path)
}

fn spawn_descendant(base: &Path, depth: usize) -> VoiceResult<Option<Child>> {
    if depth == 0 {
        return Ok(None);
    }
    let child = Command::new(std::env::current_exe()?)
        .arg("--descendant")
        .arg("--tree-depth")
        .arg((depth - 1).to_string())
        .arg("--pid-file")
        .arg(descendant_pid_file(base, depth))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(Some(child))
}

fn run() -> VoiceResult<()> {
    let mut mode = None;
    let mut delay_ms = 0;
    let mut startup_delay_ms = 0;
    let mut descendant = false;
    let mut tree_depth = 0_usize;
    let mut pid_file: Option<PathBuf> = None;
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
            "--startup-delay-ms" => {
                startup_delay_ms = args
                    .next()
                    .ok_or_else(|| VoiceError::InvalidConfig("missing startup delay".to_string()))?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid startup delay".to_string()))?;
            }
            "--descendant" => descendant = true,
            "--tree-depth" => {
                tree_depth = args
                    .next()
                    .ok_or_else(|| VoiceError::InvalidConfig("missing tree depth".to_string()))?
                    .parse()
                    .map_err(|_| VoiceError::InvalidConfig("invalid tree depth".to_string()))?;
            }
            "--pid-file" => {
                pid_file = Some(PathBuf::from(args.next().ok_or_else(|| {
                    VoiceError::InvalidConfig("missing PID file".to_string())
                })?));
            }
            "--input" | "--output" => {
                args.next().ok_or_else(|| {
                    VoiceError::InvalidConfig("missing adapter path".to_string())
                })?;
            }
            _ => return Err(VoiceError::InvalidConfig("unknown worker argument".to_string())),
        }
    }
    if tree_depth > 8
        || (tree_depth > 0 && pid_file.is_none())
        || (descendant && pid_file.is_none())
    {
        return Err(VoiceError::InvalidConfig(
            "tree depth must be at most 8 and require a PID file".to_string(),
        ));
    }
    if descendant {
        let pid_file = pid_file.expect("validated PID file");
        fs::write(&pid_file, format!("{}\n", std::process::id()))?;
        let _child = spawn_descendant(&pid_file, tree_depth)?;
        std::thread::sleep(Duration::from_secs(60));
        return Ok(());
    }
    let _tree_child = match &pid_file {
        Some(path) => {
            fs::write(path, format!("{}\n", std::process::id()))?;
            spawn_descendant(path, tree_depth)?
        }
        None => None,
    };
    std::thread::sleep(Duration::from_millis(startup_delay_ms));
    match mode {
        Some("asr") => {
            let provider = Arc::new(MockAsrProvider::new(
                "hello from worker",
                Language::English,
            ));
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
        eprintln!("voice-mock-worker: {error}");
        std::process::exit(1);
    }
}
