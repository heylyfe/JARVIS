//! Starts and stops managed local engines headless (no window, no web UI) and
//! keeps the last lines of each log so a failed start shows why. llama.cpp,
//! Strata and Magnitude all use the same process control.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

const LOG_TAIL_LINES: usize = 80;
const LOG_KEEP_LINES: usize = 400;
const MAX_LOG_LINE_CHARS: usize = 2000;
const MAX_LOG_FILE_BYTES: u64 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartRequest {
    pub program: PathBuf,
    pub model: PathBuf,
    pub api_key_file: PathBuf,
    /// Always loopback; the engine is never opened to the network.
    pub host: &'static str,
    pub port: u16,
    pub context_tokens: u32,
    pub threads: Option<usize>,
    /// A name from `llama-server --list-devices`, such as `Vulkan0`.
    pub gpu_device: Option<String>,
    /// KV cache type for `--cache-type-k` and `--cache-type-v`.
    pub kv_cache_type: String,
    /// `None` is Auto (all layers), `Some(0)` is CPU only, `Some(n)` is n layers.
    pub gpu_layers: Option<u32>,
    /// The name and preset file for a model that loads only when it is asked
    /// for, and can be unloaded again (llama.cpp's router).
    pub on_demand: Option<(String, PathBuf)>,
}

impl StartRequest {
    pub fn new(
        program: PathBuf,
        model: PathBuf,
        api_key_file: PathBuf,
        port: u16,
        context_tokens: u32,
        threads: Option<usize>,
        gpu_device: Option<String>,
    ) -> Self {
        Self {
            program,
            model,
            api_key_file,
            host: "127.0.0.1",
            port,
            context_tokens,
            threads,
            gpu_device,
            kv_cache_type: crate::settings::DEFAULT_KV_CACHE_TYPE.to_string(),
            gpu_layers: None,
            on_demand: None,
        }
    }
}

/// The same arguments as the Jarvis llama-server configuration: loopback
/// only, no web UI, no agent, metrics on, prompt cache on, fixed device.
pub fn llama_server_args(req: &StartRequest) -> Vec<String> {
    let mut args = match &req.on_demand {
        None => vec!["--model".to_string(), req.model.display().to_string()],
        Some((_, preset)) => vec!["--models-preset".to_string(), preset.display().to_string()],
    };
    args.extend([
        "--host".to_string(),
        req.host.to_string(),
        "--port".to_string(),
        req.port.to_string(),
        "--ctx-size".to_string(),
        req.context_tokens.to_string(),
        "--cache-type-k".to_string(),
        req.kv_cache_type.clone(),
        "--cache-type-v".to_string(),
        req.kv_cache_type.clone(),
        "--parallel".to_string(),
        "1".to_string(),
        "--threads-http".to_string(),
        "1".to_string(),
        "--api-key-file".to_string(),
        req.api_key_file.display().to_string(),
        "--metrics".to_string(),
        "--no-webui".to_string(),
        "--no-agent".to_string(),
        "--no-context-shift".to_string(),
        "--fit".to_string(),
        "off".to_string(),
        "--timeout".to_string(),
        "120".to_string(),
    ]);
    // Auto (None) asks llama.cpp to choose the device and offload all layers.
    // 0 layers is CPU only. A chosen GPU device pins the card.
    let layers = req.gpu_layers.unwrap_or(99);
    if layers == 0 {
        args.extend(
            ["--device", "none", "--n-gpu-layers", "0", "--no-op-offload"]
                .iter()
                .map(|part| part.to_string()),
        );
    } else {
        if let Some(device) = &req.gpu_device {
            args.push("--device".to_string());
            args.push(device.clone());
        }
        args.push("--n-gpu-layers".to_string());
        args.push(layers.to_string());
    }
    args.extend(
        ["--cache-prompt", "--cache-ram", "64"]
            .iter()
            .map(|part| part.to_string()),
    );
    if let Some(threads) = req.threads {
        args.push("--threads".to_string());
        args.push(threads.to_string());
    }
    args
}

/// Device name reported for a launch: CPU-only runs report none even when a
/// GPU name is still saved in settings.
fn effective_gpu_device(req: &StartRequest) -> Option<String> {
    if req.gpu_layers == Some(0) {
        None
    } else {
        req.gpu_device.clone()
    }
}

/// A headless engine start that is not llama.cpp. Strata and Magnitude only
/// need a program, arguments, a few environment variables and a folder.
#[derive(Clone, Debug)]
pub struct LaunchRequest {
    /// Short name used in log lines, such as `Strata`.
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
    pub port: u16,
    pub model: Option<String>,
    pub endpoint: Option<String>,
    pub missing_hint: String,
}

impl LaunchRequest {
    /// `strata serve --profile CONFIG --host 127.0.0.1 --port PORT --output jsonl`
    pub fn strata(program: PathBuf, profile: &Path, port: u16) -> Self {
        Self::strata_with_engine(program, profile, port, None)
    }

    /// Adds `--engine mock` only when explicitly chosen for a smoke test
    /// without Strata's real GPU engine. The default keeps Strata's own engine.
    pub fn strata_with_engine(
        program: PathBuf,
        profile: &Path,
        port: u16,
        engine: Option<String>,
    ) -> Self {
        let mut args = vec![
            "serve".to_string(),
            "--profile".to_string(),
            profile.display().to_string(),
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port.to_string(),
            "--output".to_string(),
            "jsonl".to_string(),
        ];
        if engine.as_deref() == Some("mock") {
            args.push("--engine".to_string());
            args.push("mock".to_string());
        }
        Self {
            label: "Strata".to_string(),
            program,
            args,
            env: Vec::new(),
            cwd: None,
            port,
            model: None,
            endpoint: Some(format!("http://127.0.0.1:{port}/v1")),
            missing_hint: "Download the Strata engine first.".to_string(),
        }
    }

    /// `magnitude serve` with MAGNITUDE_PORT; its own folder holds the service binary.
    pub fn magnitude(program: PathBuf, port: u16) -> Self {
        let cwd = program.parent().map(Path::to_path_buf);
        Self {
            label: "Magnitude".to_string(),
            program,
            args: vec!["serve".to_string()],
            env: vec![("MAGNITUDE_PORT".to_string(), port.to_string())],
            cwd,
            port,
            model: None,
            endpoint: Some(format!("http://127.0.0.1:{port}/inference/v1")),
            missing_hint: "Download the Magnitude engine first.".to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EngineStatus {
    /// `stopped`, `running` or `failed`.
    pub state: String,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    pub binary: Option<String>,
    pub model: Option<String>,
    pub port: u16,
    pub context_tokens: u32,
    pub gpu_device: Option<String>,
    pub api_key_file: Option<String>,
    pub endpoint: Option<String>,
    pub log_file: String,
    pub log_tail: Vec<String>,
}

#[derive(Clone)]
struct LaunchPlan {
    req: LaunchRequest,
    banner: Vec<String>,
    context_tokens: u32,
    gpu_device: Option<String>,
    api_key_file: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingExit {
    code: Option<i32>,
}

/// What the crash watchdog did after an engine exited on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchdogEvent {
    Restarted { label: String },
    GaveUp { label: String, reason: String },
}

struct Shared {
    status: EngineStatus,
    child: Option<Child>,
    log: VecDeque<String>,
    log_file: Option<File>,
    log_path: PathBuf,
    last_launch: Option<LaunchPlan>,
    /// True after the watchdog already used its one automatic restart.
    restart_used: bool,
    /// An exit that `status` saw and the watchdog has not handled yet.
    pending_exit: Option<PendingExit>,
}

impl Shared {
    fn log_line(&mut self, line: &str) {
        let mut clipped: String = line.chars().take(MAX_LOG_LINE_CHARS).collect();
        if line.chars().count() > MAX_LOG_LINE_CHARS {
            clipped.push_str("...");
        }
        if self.log_file.is_some() {
            let next_len = clipped.len() as u64 + 1;
            let rotate = fs::metadata(&self.log_path)
                .map(|meta| meta.len() > 0 && meta.len() + next_len > MAX_LOG_FILE_BYTES)
                .unwrap_or(false);
            if rotate {
                self.log_file = None;
                rotate_log_file(&self.log_path);
                self.log_file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.log_path)
                    .ok();
            }
            if let Some(file) = self.log_file.as_mut() {
                let _ = writeln!(file, "{clipped}");
            }
        }
        self.log.push_back(clipped);
        while self.log.len() > LOG_KEEP_LINES {
            self.log.pop_front();
        }
    }

    fn refresh_tail(&mut self) {
        self.status.log_tail = self
            .log
            .iter()
            .rev()
            .take(LOG_TAIL_LINES)
            .rev()
            .cloned()
            .collect();
    }
}

#[derive(Clone)]
pub struct HeadlessEngine {
    shared: Arc<Mutex<Shared>>,
    log_path: PathBuf,
}

fn push_log(shared: &Arc<Mutex<Shared>>, line: String) {
    if let Ok(mut guard) = shared.lock() {
        guard.log_line(&line);
    }
}

fn spawn_reader<R: Read + Send + 'static>(reader: R, shared: Arc<Mutex<Shared>>, prefix: &'static str) {
    thread::spawn(move || {
        let reader = BufReader::new(reader);
        for line in reader.lines() {
            match line {
                Ok(line) => push_log(&shared, format!("{prefix}{line}")),
                Err(_) => break,
            }
        }
    });
}

impl HeadlessEngine {
    pub fn new(log_path: PathBuf) -> Self {
        let status = EngineStatus {
            state: "stopped".to_string(),
            pid: None,
            exit_code: None,
            error: None,
            binary: None,
            model: None,
            port: 0,
            context_tokens: 0,
            gpu_device: None,
            api_key_file: None,
            endpoint: None,
            log_file: log_path.display().to_string(),
            log_tail: Vec::new(),
        };
        Self {
            shared: Arc::new(Mutex::new(Shared {
                status,
                child: None,
                log: VecDeque::new(),
                log_file: None,
                log_path: log_path.clone(),
                last_launch: None,
                restart_used: false,
                pending_exit: None,
            })),
            log_path,
        }
    }

    fn fail(&self, message: &str) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.status.state = "failed".to_string();
            guard.status.error = Some(message.to_string());
            guard.status.pid = None;
            guard.log_line(&format!("[jarvis-settings] {message}"));
            guard.refresh_tail();
        }
    }

    /// Refuses a start while the managed child is still running, before any
    /// validation can mark that running engine as failed or replace its key.
    fn reject_if_running(&self) -> Result<(), String> {
        let mut guard = self
            .shared
            .lock()
            .map_err(|_| "Engine state is unavailable.".to_string())?;
        if let Some(child) = guard.child.as_mut() {
            if matches!(child.try_wait(), Ok(None)) {
                return Err("The engine is already running.".to_string());
            }
        }
        Ok(())
    }

    /// Starts `llama-server` with no window and piped output. A failed start
    /// keeps the reason in `status.error` and in the log.
    pub fn start(&self, req: StartRequest) -> Result<(), String> {
        self.reject_if_running()?;
        if req.port == 0 {
            let message = "Engine port must not be 0.".to_string();
            self.fail(&message);
            return Err(message);
        }
        if !(256..=32_768).contains(&req.context_tokens) {
            let message = "Engine context size must be between 256 and 32768 tokens.".to_string();
            self.fail(&message);
            return Err(message);
        }
        if req.threads.is_some_and(|threads| !(1..=256).contains(&threads)) {
            let message = "Thread count must be between 1 and 256.".to_string();
            self.fail(&message);
            return Err(message);
        }
        if !crate::settings::valid_kv_cache_type(&req.kv_cache_type) {
            let message = "KV cache type must be f16, q8_0 or q4_0.".to_string();
            self.fail(&message);
            return Err(message);
        }
        if req.gpu_layers.is_some_and(|layers| layers > 999) {
            let message = "GPU layers must be empty (Auto) or between 0 (CPU) and 999.".to_string();
            self.fail(&message);
            return Err(message);
        }
        if let Some(device) = &req.gpu_device {
            if device.is_empty() || !device.chars().all(|ch| ch.is_ascii_alphanumeric()) {
                let message =
                    "The GPU device must be one name from llama-server --list-devices, such as Vulkan0."
                        .to_string();
                self.fail(&message);
                return Err(message);
            }
        }
        if !req.program.is_file() {
            let message = format!(
                "llama-server was not found at {}. Download the llama.cpp engine first.",
                req.program.display()
            );
            self.fail(&message);
            return Err(message);
        }
        if !req.model.is_file() {
            let message = format!("Model file not found: {}", req.model.display());
            self.fail(&message);
            return Err(message);
        }
        if !req
            .model
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("gguf"))
        {
            let message = format!(
                "The engine model must be a local .gguf file: {}",
                req.model.display()
            );
            self.fail(&message);
            return Err(message);
        }
        if let Err(error) = ensure_api_key(&req.api_key_file) {
            self.fail(&error);
            return Err(error);
        }

        if let Some((name, preset)) = &req.on_demand {
            // Forward slashes work on Windows too, and need no escaping.
            let model = req.model.display().to_string().replace('\\', if cfg!(windows) { "/" } else { "\\" });
            if let Err(error) = fs::write(preset, format!("version = 1\n\n[{name}]\nmodel = {model}\n")) {
                let message = format!("Could not write {}: {error}", preset.display());
                self.fail(&message);
                return Err(message);
            }
        }
        let args = llama_server_args(&req);
        if let Ok(mut guard) = self.shared.lock() {
            if let Some(child) = guard.child.as_mut() {
                if matches!(child.try_wait(), Ok(None)) {
                    return Err("The engine is already running.".to_string());
                }
                guard.child = None;
                guard.status.pid = None;
            }
        } else {
            return Err("Engine state is unavailable.".to_string());
        }

        let launch = LaunchRequest {
            label: "llama.cpp".to_string(),
            program: req.program.clone(),
            args,
            env: Vec::new(),
            cwd: None,
            port: req.port,
            model: Some(req.model.display().to_string()),
            endpoint: Some(format!("http://{}:{}/v1", req.host, req.port)),
            missing_hint: String::new(),
        };
        let mut extra = vec![format!(
            "[jarvis-settings] Starting {} headless on {}:{} ({} context tokens).",
            req.program.display(),
            req.host,
            req.port,
            req.context_tokens
        )];
        if let Some(threads) = req.threads {
            extra.push(format!("[jarvis-settings] Threads: {threads}"));
        }
        let layers = req.gpu_layers.unwrap_or(99);
        extra.push(format!(
            "[jarvis-settings] KV cache type: {} (--cache-type-k/--cache-type-v).",
            req.kv_cache_type
        ));
        let effective_device = effective_gpu_device(&req);
        if layers == 0 {
            extra.push("[jarvis-settings] Running on the processor (--n-gpu-layers 0).".to_string());
        } else {
            match &effective_device {
                Some(device) => extra.push(format!(
                    "[jarvis-settings] Graphics card: {device} (--n-gpu-layers {layers})"
                )),
                None => extra.push(format!(
                    "[jarvis-settings] Graphics card: automatic (--n-gpu-layers {layers})"
                )),
            }
        }
        self.launch(
            launch,
            extra,
            req.context_tokens,
            effective_device,
            Some(req.api_key_file),
        )
    }

    /// Starts a non-llama.cpp managed engine headless. A failed start keeps
    /// the reason in `status.error` and in the log.
    pub fn start_launch(&self, req: LaunchRequest) -> Result<(), String> {
        self.reject_if_running()?;
        if req.port == 0 {
            let message = "Engine port must not be 0.".to_string();
            self.fail(&message);
            return Err(message);
        }
        if !req.program.is_file() {
            let message = format!(
                "{} was not found at {}. {}",
                req.label,
                req.program.display(),
                req.missing_hint
            );
            self.fail(&message);
            return Err(message);
        }
        let banner = vec![format!(
            "[jarvis-settings] Starting {} headless on 127.0.0.1:{} ({}).",
            req.label,
            req.port,
            req.program.display()
        )];
        self.launch(req, banner, 0, None, None)
    }

    fn launch(
        &self,
        req: LaunchRequest,
        banner: Vec<String>,
        context_tokens: u32,
        gpu_device: Option<String>,
        api_key_file: Option<PathBuf>,
    ) -> Result<(), String> {
        self.launch_inner(req, banner, context_tokens, gpu_device, api_key_file, false)
    }

    fn launch_inner(
        &self,
        req: LaunchRequest,
        banner: Vec<String>,
        context_tokens: u32,
        gpu_device: Option<String>,
        api_key_file: Option<PathBuf>,
        auto_restart: bool,
    ) -> Result<(), String> {
        // Hold the lock from the running check through spawn so two Start
        // requests cannot both launch a child (and leak one of them).
        let mut guard = match self.shared.lock() {
            Ok(guard) => guard,
            Err(_) => return Err("Engine state is unavailable.".to_string()),
        };
        if let Some(child) = guard.child.as_mut() {
            if matches!(child.try_wait(), Ok(None)) {
                return Err("The engine is already running.".to_string());
            }
            guard.child = None;
            guard.status.pid = None;
        }
        if !auto_restart {
            guard.restart_used = false;
            guard.pending_exit = None;
        }
        if port_in_use(req.port) {
            let message = format!(
                "Port {} on 127.0.0.1 is already in use. Stop the program using it or choose another port in settings.",
                req.port
            );
            guard.status.state = "failed".to_string();
            guard.status.error = Some(message.clone());
            guard.status.pid = None;
            guard.log_line(&format!("[jarvis-settings] {message}"));
            guard.refresh_tail();
            return Err(message);
        }

        let mut command = Command::new(&req.program);
        command
            .args(&req.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in &req.env {
            command.env(key, value);
        }
        if let Some(cwd) = &req.cwd {
            command.current_dir(cwd);
        }
        // No console window on Windows. On Linux a piped child never opens a window.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let message = format!("Could not start {}: {error}", req.program.display());
                guard.status.state = "failed".to_string();
                guard.status.error = Some(message.clone());
                guard.status.pid = None;
                guard.log_line(&format!("[jarvis-settings] {message}"));
                guard.refresh_tail();
                return Err(message);
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let log_file = open_log_file(&self.log_path);
        if auto_restart {
            guard.log_line(&format!(
                "[jarvis-settings] Restarting {} headless on 127.0.0.1:{}.",
                req.label, req.port
            ));
        } else {
            guard.log.clear();
        }
        guard.log_file = log_file;
        let mut log_banner = banner.clone();
        if req.label != "llama.cpp" {
            log_banner.push(format!("[jarvis-settings] Command: {}", req.args.join(" ")));
        }
        for line in &log_banner {
            guard.log_line(line);
        }
        guard.status = EngineStatus {
            state: "running".to_string(),
            pid: Some(child.id()),
            exit_code: None,
            error: None,
            binary: Some(req.program.display().to_string()),
            model: req.model.clone(),
            port: req.port,
            context_tokens,
            gpu_device: gpu_device.clone(),
            api_key_file: api_key_file.as_ref().map(|path| path.display().to_string()),
            endpoint: req.endpoint.clone(),
            log_file: self.log_path.display().to_string(),
            log_tail: Vec::new(),
        };
        guard.last_launch = Some(LaunchPlan {
            req,
            banner,
            context_tokens,
            gpu_device,
            api_key_file,
        });
        guard.child = Some(child);
        guard.pending_exit = None;
        guard.refresh_tail();
        drop(guard);

        let shared = Arc::clone(&self.shared);
        if let Some(stdout) = stdout {
            spawn_reader(stdout, Arc::clone(&shared), "");
        }
        if let Some(stderr) = stderr {
            spawn_reader(stderr, shared, "[stderr] ");
        }
        Ok(())
    }

    /// Handles an engine process that exited on its own. With the watchdog on,
    /// the first exit gets one restart; a second exit stops retrying so it
    /// cannot loop. Manual starts reset the budget.
    pub fn watchdog_tick(&self, enabled: bool) -> Option<WatchdogEvent> {
        let _ = self.status();
        let pending = {
            let mut guard = self.shared.lock().unwrap();
            guard.pending_exit.take()
        };
        let Some(exit) = pending else {
            return None;
        };
        if !enabled {
            if let Ok(mut guard) = self.shared.lock() {
                guard.last_launch = None;
                guard.restart_used = false;
            }
            return None;
        }
        let code = exit
            .code
            .map(|code| code.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let (plan, already_restarted, label) = {
            let mut guard = self.shared.lock().unwrap();
            let plan = guard.last_launch.clone();
            let label = plan
                .as_ref()
                .map(|plan| plan.req.label.clone())
                .unwrap_or_else(|| "Engine".to_string());
            let already = guard.restart_used;
            if !already {
                guard.restart_used = true;
            }
            (plan, already, label)
        };
        if already_restarted {
            let message = format!(
                "Engine exited again on its own (code {code}). Jarvis stopped restarting it to avoid a loop."
            );
            if let Ok(mut guard) = self.shared.lock() {
                guard.last_launch = None;
                guard.status.state = "failed".to_string();
                guard.status.error = Some(message.clone());
                guard.status.pid = None;
                guard.log_line(&format!("[jarvis-settings] {message}"));
                guard.refresh_tail();
            }
            return Some(WatchdogEvent::GaveUp {
                label,
                reason: message,
            });
        }
        if let Ok(mut guard) = self.shared.lock() {
            guard.log_line(&format!(
                "[jarvis-settings] Engine exited on its own (code {code}). Restarting it once."
            ));
            guard.refresh_tail();
        }
        let Some(plan) = plan else {
            return Some(WatchdogEvent::GaveUp {
                label,
                reason: "The engine has no saved start command to restart.".to_string(),
            });
        };
        match self.launch_inner(
            plan.req,
            plan.banner,
            plan.context_tokens,
            plan.gpu_device,
            plan.api_key_file,
            true,
        ) {
            Ok(()) => Some(WatchdogEvent::Restarted { label }),
            Err(error) => {
                let message = format!("Jarvis could not restart the engine: {error}");
                if let Ok(mut guard) = self.shared.lock() {
                    guard.last_launch = None;
                    guard.status.state = "failed".to_string();
                    guard.status.error = Some(message.clone());
                    guard.status.pid = None;
                    guard.log_line(&format!("[jarvis-settings] {message}"));
                    guard.refresh_tail();
                }
                Some(WatchdogEvent::GaveUp {
                    label,
                    reason: message,
                })
            }
        }
    }

    /// Stops the engine. Safe to call when it is already stopped. On Linux
    /// the engine first gets SIGTERM so it can close its model and children;
    /// if it is still there after 1.5 s it is killed.
    pub fn stop(&self) -> Result<(), String> {
        let child = {
            let mut guard = self.shared.lock().unwrap();
            match guard.child.take() {
                Some(child) => child,
                None => {
                    guard.status.state = "stopped".to_string();
                    guard.status.pid = None;
                    guard.status.error = None;
                    guard.last_launch = None;
                    guard.restart_used = false;
                    guard.pending_exit = None;
                    guard.refresh_tail();
                    return Ok(());
                }
            }
        };
        match terminate_child(child) {
            Ok(()) => {
                let mut guard = self.shared.lock().unwrap();
                guard.status.state = "stopped".to_string();
                guard.status.pid = None;
                guard.status.error = None;
                guard.last_launch = None;
                guard.restart_used = false;
                guard.pending_exit = None;
                guard.log_line("[jarvis-settings] Engine stopped.");
                guard.refresh_tail();
                Ok(())
            }
            Err((child, error)) => {
                let mut guard = self.shared.lock().unwrap();
                guard.child = Some(child);
                Err(format!("Could not stop the engine: {error}"))
            }
        }
    }

    /// Current state, with a fresh check for an engine that has exited.
    pub fn status(&self) -> EngineStatus {
        let mut guard = self.shared.lock().unwrap();
        let mut exited: Option<std::process::ExitStatus> = None;
        if let Some(child) = guard.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => exited = Some(status),
                Ok(None) => {}
                Err(error) => {
                    let message = format!("Cannot read engine state: {error}");
                    guard.child = None;
                    guard.status.state = "failed".to_string();
                    guard.status.error = Some(message.clone());
                    guard.status.pid = None;
                    guard.log_line(&format!("[jarvis-settings] {message}"));
                }
            }
        }
        if let Some(exit) = exited {
            guard.child = None;
            guard.status.pid = None;
            guard.status.exit_code = exit.code();
            guard.pending_exit = Some(PendingExit { code: exit.code() });
            if exit.success() {
                guard.status.state = "stopped".to_string();
                guard.status.error = None;
                guard.log_line("[jarvis-settings] Engine exited (code 0).");
            } else {
                let code = exit
                    .code()
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                let message = format!("Engine exited with code {code}. See the log below.");
                guard.status.state = "failed".to_string();
                guard.status.error = Some(message.clone());
                guard.log_line(&format!("[jarvis-settings] {message}"));
            }
        }
        guard.refresh_tail();
        guard.status.clone()
    }
}

/// True when another program already listens on the loopback port. The bind
/// is released immediately; the engine child then takes it over.
fn port_in_use(port: u16) -> bool {
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            drop(listener);
            false
        }
        Err(error) => error.kind() == std::io::ErrorKind::AddrInUse,
    }
}

/// Asks the child to stop (SIGTERM on Unix), waits up to 1.5 s, then kills it.
fn terminate_child(mut child: Child) -> Result<(), (Child, std::io::Error)> {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(child.id().to_string())
            .status();
    }
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break,
        }
    }
    let _ = child.kill();
    match child.wait() {
        Ok(_) => Ok(()),
        Err(error) => Err((child, error)),
    }
}

/// One headless engine per managed engine, each with its own status and log.
/// Unsloth Studio is store-only and has no engine here.
#[derive(Clone)]
pub struct EngineManager {
    llama: HeadlessEngine,
    bigger: HeadlessEngine,
    strata: HeadlessEngine,
    magnitude: HeadlessEngine,
}

impl EngineManager {
    pub fn new(paths: &crate::settings::Paths) -> Self {
        Self {
            llama: HeadlessEngine::new(paths.engine_log_for("llama.cpp")),
            bigger: HeadlessEngine::new(paths.engine_log_for("bigger-brain")),
            strata: HeadlessEngine::new(paths.engine_log_for("strata")),
            magnitude: HeadlessEngine::new(paths.engine_log_for("magnitude")),
        }
    }

    pub fn engine(&self, id: &str) -> Option<&HeadlessEngine> {
        match id {
            "llama.cpp" => Some(&self.llama),
            "strata" => Some(&self.strata),
            "magnitude" => Some(&self.magnitude),
            _ => None,
        }
    }

    pub fn llama(&self) -> &HeadlessEngine {
        &self.llama
    }

    /// A second llama.cpp that loads the bigger brain only while it is needed.
    pub fn bigger(&self) -> &HeadlessEngine {
        &self.bigger
    }

    pub fn strata(&self) -> &HeadlessEngine {
        &self.strata
    }

    pub fn magnitude(&self) -> &HeadlessEngine {
        &self.magnitude
    }

    /// All managed engines in display order with their catalog ids.
    pub fn all(&self) -> [(&'static str, &HeadlessEngine); 4] {
        [
            ("llama.cpp", &self.llama),
            ("Bigger brain", &self.bigger),
            ("strata", &self.strata),
            ("magnitude", &self.magnitude),
        ]
    }
}

fn log_backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".1");
    path.with_file_name(name)
}

/// Rotates a log by moving the current file to its single `.1` backup. The
/// older backup is replaced, so disk use stays bounded near two caps.
fn rotate_log_file(path: &Path) {
    let backup = log_backup_path(path);
    let _ = fs::remove_file(&backup);
    let _ = fs::rename(path, &backup);
}

fn open_log_file(path: &Path) -> Option<File> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::metadata(path)
        .map(|meta| meta.len() > MAX_LOG_FILE_BYTES)
        .unwrap_or(false)
    {
        rotate_log_file(path);
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Makes sure the API-key file exists with a random 256-bit key. The key is
/// never written to the log.
pub fn ensure_api_key(path: &Path) -> Result<(), String> {
    if let Ok(existing) = fs::read_to_string(path) {
        if existing.trim().len() >= 32 {
            return Ok(());
        }
    }
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|error| {
        format!("Cannot create an API key for the engine: {error}")
    })?;
    let key: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
    }
    fs::write(path, format!("{key}\n"))
        .map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn temp_gguf(dir: &Path) -> PathBuf {
        let model = dir.join("brain.gguf");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.resize(512, 0);
        fs::write(&model, bytes).unwrap();
        model
    }

    #[test]
    fn the_bigger_brain_loads_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let mut req = StartRequest::new(
            dir.path().join("llama-server"),
            dir.path().join("gemma.gguf"),
            dir.path().join("key.txt"),
            9932,
            8192,
            None,
            None,
        );
        req.on_demand = Some(("Gemma 4 12B".into(), dir.path().join("bigger.ini")));
        let args = llama_server_args(&req);
        assert_eq!(args[0], "--models-preset");
        assert!(args[1].ends_with("bigger.ini"));
        assert!(!args.contains(&"--model".to_string()));
        assert!(args.windows(2).any(|w| w == ["--port", "9932"]));
    }

    #[test]
    fn args_are_headless_and_loopback_only() {
        let dir = tempfile::tempdir().unwrap();
        let req = StartRequest::new(
            dir.path().join("llama-server"),
            dir.path().join("m.gguf"),
            dir.path().join("key.txt"),
            9931,
            8192,
            Some(4),
            None,
        );
        let args = llama_server_args(&req);
        let joined = args.join(" ");
        assert!(joined.contains("--host 127.0.0.1"));
        assert!(joined.contains("--port 9931"));
        assert!(joined.contains("--ctx-size 8192"));
        assert!(joined.contains("--cache-type-k f16 --cache-type-v f16"));
        assert!(joined.contains("--no-webui"));
        assert!(joined.contains("--no-agent"));
        assert!(joined.contains("--metrics"));
        // Auto: no pinned device, offload all layers.
        assert!(joined.contains("--n-gpu-layers 99"));
        assert!(!joined.contains("--device"));
        assert!(joined.contains("--threads 4"));
        assert!(joined.contains("--cache-prompt --cache-ram 64"));
        assert!(!joined.contains("--mlock"));

        let gpu = StartRequest::new(
            dir.path().join("llama-server"),
            dir.path().join("m.gguf"),
            dir.path().join("key.txt"),
            9931,
            8192,
            None,
            Some("Vulkan0".to_string()),
        );
        let gpu_args = llama_server_args(&gpu);
        let joined = gpu_args.join(" ");
        assert!(joined.contains("--device Vulkan0 --n-gpu-layers 99"));
        assert!(!gpu_args.iter().any(|arg| arg == "--threads"));

        let cpu = StartRequest {
            gpu_layers: Some(0),
            kv_cache_type: "q8_0".to_string(),
            ..gpu.clone()
        };
        let cpu_args = llama_server_args(&cpu);
        let joined = cpu_args.join(" ");
        assert!(joined.contains("--device none --n-gpu-layers 0 --no-op-offload"));
        assert!(joined.contains("--cache-type-k q8_0 --cache-type-v q8_0"));
        assert!(!joined.contains("--gpu-layers"));

        let custom = StartRequest {
            gpu_layers: Some(12),
            kv_cache_type: "q4_0".to_string(),
            ..gpu.clone()
        };
        let custom_args = llama_server_args(&custom);
        let joined = custom_args.join(" ");
        assert!(joined.contains("--device Vulkan0 --n-gpu-layers 12"));
        assert!(joined.contains("--cache-type-k q4_0 --cache-type-v q4_0"));
    }

    #[test]
    fn engine_arguments_keep_paths_with_spaces_in_one_argument() {
        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("Nate Smith").join("Jarvis Models");
        fs::create_dir_all(&spaced).unwrap();
        let model = spaced.join("LFM 3 1.7B.gguf");
        fs::write(&model, b"GGUF").unwrap();
        let key = spaced.join("llama api key.txt");
        let binary = spaced.join("llama server.exe");
        let req = StartRequest::new(
            binary.clone(),
            model.clone(),
            key.clone(),
            9931,
            8192,
            None,
            None,
        );
        let args = llama_server_args(&req);
        assert!(args.windows(2).any(|pair| pair[0] == "--model" && pair[1] == model.display().to_string()));
        assert!(args.windows(2).any(|pair| pair[0] == "--api-key-file" && pair[1] == key.display().to_string()));

        let profile = spaced.join("strata run.json");
        let strata = LaunchRequest::strata(binary, &profile, 8080);
        assert!(strata.args.windows(2).any(|pair| pair[0] == "--profile" && pair[1] == profile.display().to_string()));
        assert_eq!(strata.program.display().to_string(), spaced.join("llama server.exe").display().to_string());
    }

    #[test]
    fn cpu_only_uses_no_gpu_device_for_its_status() {
        let dir = tempfile::tempdir().unwrap();
        let base = StartRequest::new(
            dir.path().join("llama-server"),
            dir.path().join("m.gguf"),
            dir.path().join("key.txt"),
            9931,
            8192,
            None,
            Some("Vulkan0".to_string()),
        );
        assert_eq!(effective_gpu_device(&base).as_deref(), Some("Vulkan0"));
        let cpu = StartRequest {
            gpu_layers: Some(0),
            ..base.clone()
        };
        assert_eq!(effective_gpu_device(&cpu), None);
        let small = StartRequest {
            gpu_layers: Some(12),
            ..base
        };
        assert_eq!(effective_gpu_device(&small).as_deref(), Some("Vulkan0"));
        let auto = StartRequest::new(
            dir.path().join("llama-server"),
            dir.path().join("m.gguf"),
            dir.path().join("key.txt"),
            9931,
            8192,
            None,
            None,
        );
        assert_eq!(effective_gpu_device(&auto), None);
    }

    #[test]
    fn missing_binary_and_bad_inputs_fail_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let engine = HeadlessEngine::new(dir.path().join("engine.log"));
        let req = StartRequest::new(
            dir.path().join("does-not-exist"),
            temp_gguf(dir.path()),
            dir.path().join("key.txt"),
            9931,
            8192,
            None,
            None,
        );
        let error = engine.start(req).unwrap_err();
        assert!(error.contains("was not found"), "{error}");
        let status = engine.status();
        assert_eq!(status.state, "failed");
        assert!(status.error.unwrap().contains("Download the llama.cpp engine first"));
        assert!(status.log_tail.iter().any(|line| line.contains("was not found")));

        let req = StartRequest::new(
            dir.path().join("does-not-exist"),
            dir.path().join("missing.gguf"),
            dir.path().join("key.txt"),
            9931,
            8192,
            None,
            Some("Vulkan 0; rm -rf".to_string()),
        );
        let error = engine.start(req).unwrap_err();
        assert!(error.contains("GPU device"), "{error}");
        let req = StartRequest::new(
            dir.path().join("does-not-exist"),
            dir.path().join("m.gguf"),
            dir.path().join("key.txt"),
            0,
            8192,
            None,
            None,
        );
        assert!(engine.start(req).unwrap_err().contains("port"));
        let req = StartRequest::new(
            dir.path().join("does-not-exist"),
            dir.path().join("m.gguf"),
            dir.path().join("key.txt"),
            9931,
            100,
            None,
            None,
        );
        assert!(engine.start(req).unwrap_err().contains("context size"));
        let bad_kv = StartRequest {
            kv_cache_type: "int4".to_string(),
            model: temp_gguf(dir.path()),
            ..StartRequest::new(
                dir.path().join("does-not-exist"),
                dir.path().join("m.gguf"),
                dir.path().join("key.txt"),
                9931,
                8192,
                None,
                None,
            )
        };
        assert!(engine.start(bad_kv).unwrap_err().contains("KV cache type"));
        let bad_layers = StartRequest {
            gpu_layers: Some(1000),
            model: temp_gguf(dir.path()),
            ..StartRequest::new(
                dir.path().join("does-not-exist"),
                dir.path().join("m.gguf"),
                dir.path().join("key.txt"),
                9931,
                8192,
                None,
                None,
            )
        };
        assert!(engine.start(bad_layers).unwrap_err().contains("GPU layers"));
    }

    /// Writes an executable script through a temp name and rename. Writing it
    /// in place can make a concurrent test's exec fail with ETXTBSY when a
    /// fork inherits the open write handle in a parallel test run.
    #[cfg(unix)]
    fn write_executable(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let name = path.file_name().unwrap().to_string_lossy();
        let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
        fs::write(&tmp, body).unwrap();
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&tmp, path).unwrap();
    }

    #[cfg(unix)]
    fn fake_program(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("fake-llama-server");
        write_executable(&path, &format!("#!/bin/sh\n{body}\n"));
        path
    }

    #[cfg(unix)]
    fn free_loopback_port() -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    #[cfg(unix)]
    #[test]
    fn starts_headless_reads_log_stops_and_refuses_a_second_start() {
        let dir = tempfile::tempdir().unwrap();
        let program = fake_program(
            dir.path(),
            "echo \"loading model $2\"\necho \"listening on 127.0.0.1\" >&2\nexec sleep 20",
        );
        let engine = HeadlessEngine::new(dir.path().join("engine.log"));
        let req = StartRequest::new(
            program,
            temp_gguf(dir.path()),
            dir.path().join("llama-api-key.txt"),
            9931,
            8192,
            None,
            None,
        );
        engine.start(req.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = engine.status();
            if status.log_tail.iter().any(|line| line.contains("listening on 127.0.0.1"))
                && status.log_tail.iter().any(|line| line.contains("loading model"))
            {
                break;
            }
            assert!(Instant::now() < deadline, "log never arrived: {status:?}");
            thread::sleep(Duration::from_millis(20));
        }
        let status = engine.status();
        assert_eq!(status.state, "running");
        assert!(status.pid.is_some());
        assert_eq!(status.port, 9931);
        assert!(status.gpu_device.is_none());
        assert_eq!(status.endpoint.as_deref(), Some("http://127.0.0.1:9931/v1"));
        assert!(status.log_tail.iter().any(|line| line.contains("[stderr] listening on 127.0.0.1")));
        assert!(status.log_tail.iter().any(|line| line.contains("Starting") && line.contains("headless")));
        let key = fs::read_to_string(dir.path().join("llama-api-key.txt")).unwrap();
        assert!(key.trim().len() >= 32);
        assert!(!status.log_tail.iter().any(|line| line.contains(key.trim())));

        let second = engine.start(req).unwrap_err();
        assert!(second.contains("already running"), "{second}");
        engine.stop().unwrap();
        let status = engine.status();
        assert_eq!(status.state, "stopped");
        assert!(status.pid.is_none());
        assert!(status.log_tail.last().unwrap().contains("Engine stopped"));
        // The log file also has the lines.
        let log_text = fs::read_to_string(dir.path().join("engine.log")).unwrap();
        assert!(log_text.contains("loading model"));
    }

    #[cfg(unix)]
    #[test]
    fn rejected_start_keeps_running_engine_status_and_key() {
        let dir = tempfile::tempdir().unwrap();
        let program = fake_program(
            dir.path(),
            "echo \"loading model $2\"\nexec sleep 20",
        );
        let engine = HeadlessEngine::new(dir.path().join("engine.log"));
        let key_path = dir.path().join("llama-api-key.txt");
        let model = temp_gguf(dir.path());
        let req = StartRequest::new(
            program.clone(),
            model.clone(),
            key_path.clone(),
            free_loopback_port(),
            8192,
            None,
            None,
        );
        engine.start(req.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if engine.status().state == "running" {
                break;
            }
            assert!(Instant::now() < deadline, "engine never started");
            thread::sleep(Duration::from_millis(20));
        }
        let running_pid = engine.status().pid;
        assert!(running_pid.is_some());

        // A second Start with bad settings is still refused for the running
        // engine, without changing its status or its API key.
        let bad_port = StartRequest {
            port: 0,
            ..req.clone()
        };
        let error = engine.start(bad_port).unwrap_err();
        assert!(error.contains("already running"), "{error}");
        assert_eq!(engine.status().state, "running");
        assert_eq!(engine.status().pid, running_pid);

        fs::remove_file(&key_path).unwrap();
        let error = engine.start(req.clone()).unwrap_err();
        assert!(error.contains("already running"), "{error}");
        assert!(!key_path.exists(), "API key was regenerated under the running engine");
        assert_eq!(engine.status().state, "running");
        assert_eq!(engine.status().pid, running_pid);

        let missing = LaunchRequest {
            label: "Test engine".to_string(),
            program: dir.path().join("missing-engine"),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            port: 19947,
            model: None,
            endpoint: None,
            missing_hint: String::new(),
        };
        let error = engine.start_launch(missing).unwrap_err();
        assert!(error.contains("already running"), "{error}");
        assert_eq!(engine.status().state, "running");
        assert_eq!(engine.status().pid, running_pid);
        engine.stop().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn fast_failure_reports_exit_code_and_last_log_lines() {
        let dir = tempfile::tempdir().unwrap();
        let program = fake_program(
            dir.path(),
            "echo \"error: failed to load model\" >&2\nexit 7",
        );
        let engine = HeadlessEngine::new(dir.path().join("logs/engine.log"));
        let req = StartRequest::new(
            program,
            temp_gguf(dir.path()),
            dir.path().join("key.txt"),
            9935,
            4096,
            None,
            None,
        );
        engine.start(req).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = engine.status();
            if status.state == "failed" {
                assert_eq!(status.exit_code, Some(7));
                let error = status.error.as_deref().unwrap_or("");
                assert!(error.contains("exited with code 7"), "{error}");
                // The stderr reader thread can append its last line just after
                // the process exit is noticed; wait for that line.
                if status
                    .log_tail
                    .iter()
                    .any(|line| line.contains("error: failed to load model"))
                {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "engine never failed with its log: {status:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn port_in_use_is_reported_before_starting() {
        let dir = tempfile::tempdir().unwrap();
        let program = fake_program(
            dir.path(),
            "trap 'exit 0' TERM\nwhile true; do sleep 0.05; done",
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let engine = HeadlessEngine::new(dir.path().join("engine.log"));
        let req = StartRequest::new(
            program,
            temp_gguf(dir.path()),
            dir.path().join("key.txt"),
            port,
            4096,
            None,
            None,
        );
        let error = engine.start(req.clone()).unwrap_err();
        assert!(error.contains("already in use"), "{error}");
        let status = engine.status();
        assert_eq!(status.state, "failed");
        assert!(status.pid.is_none());
        assert!(status.log_tail.iter().any(|line| line.contains("already in use")));
        drop(listener);
        // Another parallel test can briefly take the just-freed port. Retry
        // with a fresh port until the restart succeeds.
        let mut req = StartRequest {
            port: free_loopback_port(),
            ..req
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match engine.start(req.clone()) {
                Ok(()) => break,
                Err(error) if error.contains("already in use") && Instant::now() < deadline => {
                    req.port = free_loopback_port();
                }
                Err(error) => panic!("{error}"),
            }
        }
        assert_eq!(engine.status().state, "running");
        engine.stop().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn watchdog_restarts_once_then_stops_retrying() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.txt");
        let program = fake_program(
            dir.path(),
            &format!(
                "#!/bin/sh\necho run >> '{}'\necho started\nexit 3\n",
                runs.display()
            ),
        );
        let log_path = dir.path().join("engine-watchdog.log");
        let engine = HeadlessEngine::new(log_path.clone());
        let req = LaunchRequest {
            label: "Test engine".to_string(),
            program,
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            port: 19947,
            model: None,
            endpoint: None,
            missing_hint: String::new(),
        };
        engine.start_launch(req).unwrap();
        let wait_runs = |want: usize| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let count = fs::read_to_string(&runs)
                    .map(|text| text.lines().count())
                    .unwrap_or(0);
                if count >= want {
                    return count;
                }
                assert!(Instant::now() < deadline, "only {count} runs, wanted {want}");
                thread::sleep(Duration::from_millis(20));
            }
        };
        wait_runs(1);
        // Let the first process be reaped, then the watchdog restarts it once.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut restarted = false;
        while Instant::now() < deadline {
            if let Some(event) = engine.watchdog_tick(true) {
                match event {
                    WatchdogEvent::Restarted { label } => {
                        assert_eq!(label, "Test engine");
                        restarted = true;
                        break;
                    }
                    other => panic!("first exit should restart, got {other:?}"),
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(restarted, "watchdog never restarted the engine");
        wait_runs(2);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut gave_up = false;
        while Instant::now() < deadline {
            if let Some(event) = engine.watchdog_tick(true) {
                match event {
                    WatchdogEvent::GaveUp { reason, .. } => {
                        assert!(reason.contains("stopped restarting"), "{reason}");
                        gave_up = true;
                        break;
                    }
                    other => panic!("second exit should stop, got {other:?}"),
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(gave_up, "watchdog did not stop after the second crash");
        // More ticks never spawn a third process.
        thread::sleep(Duration::from_millis(80));
        assert_eq!(engine.watchdog_tick(true), None);
        assert_eq!(fs::read_to_string(&runs).unwrap().lines().count(), 2);
        let status = engine.status();
        assert_eq!(status.state, "failed");
        assert!(status.error.unwrap().contains("stopped restarting"));
        let text = fs::read_to_string(&log_path).unwrap();
        assert!(text.contains("Restarting it once"), "{text}");
        assert!(text.contains("stopped restarting it to avoid a loop"), "{text}");
        assert!(status.log_tail.iter().any(|line| line.contains("Restarting it once")));

        // With the watchdog off, an exit is left alone.
        let runs_off = dir.path().join("runs-off.txt");
        let program = fake_program(
            dir.path(),
            &format!(
                "#!/bin/sh\necho run >> '{}'\nexit 4\n",
                runs_off.display()
            ),
        );
        let off = HeadlessEngine::new(dir.path().join("engine-off.log"));
        off.start_launch(LaunchRequest {
            label: "Off engine".to_string(),
            program,
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            port: 19948,
            model: None,
            endpoint: None,
            missing_hint: String::new(),
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if fs::read_to_string(&runs_off).map(|t| t.lines().count()).unwrap_or(0) >= 1
                && off.status().state != "running"
            {
                break;
            }
            assert!(Instant::now() < deadline, "off engine never exited");
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(off.watchdog_tick(false), None);
        thread::sleep(Duration::from_millis(80));
        assert_eq!(off.watchdog_tick(false), None);
        assert_eq!(fs::read_to_string(&runs_off).unwrap().lines().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_start_spawns_only_one_process() {
        let dir = tempfile::tempdir().unwrap();
        let program = fake_program(
            dir.path(),
            "trap 'exit 0' TERM\nwhile true; do sleep 0.05; done",
        );
        let engine = HeadlessEngine::new(dir.path().join("engine.log"));
        let req = StartRequest::new(
            program,
            temp_gguf(dir.path()),
            dir.path().join("key.txt"),
            0,
            4096,
            None,
            None,
        );
        // Fixed non-ephemeral port: no other test picks this from the kernel's
        // random port pool while this start is in flight.
        let req = StartRequest { port: 19931, ..req };
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let engine = engine.clone();
                let req = req.clone();
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    engine.start(req)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
        let ok = results.iter().filter(|result| result.is_ok()).count();
        let errors: Vec<_> = results.iter().filter_map(|result| result.as_ref().err()).collect();
        assert_eq!(ok, 1, "{results:?}");
        assert_eq!(errors.len(), 1, "{results:?}");
        assert!(errors[0].contains("already running"), "{}", errors[0]);
        assert_eq!(engine.status().state, "running");
        engine.stop().unwrap();
    }

    #[test]
    fn stop_when_stopped_is_ok() {
        let dir = tempfile::tempdir().unwrap();
        let engine = HeadlessEngine::new(dir.path().join("engine.log"));
        engine.stop().unwrap();
        assert_eq!(engine.status().state, "stopped");
    }

    #[test]
    fn launch_requests_are_loopback_only_and_headless() {
        let strata = LaunchRequest::strata(
            PathBuf::from("/opt/strata/bin/strata"),
            Path::new("/home/u/.local/share/strata/install/strata-x.json"),
            8080,
        );
        assert_eq!(strata.args[0], "serve");
        assert!(strata.args.windows(2).any(|pair| pair == ["--host", "127.0.0.1"]));
        assert!(strata.args.windows(2).any(|pair| pair == ["--port", "8080"]));
        assert!(strata.args.windows(2).any(|pair| pair == ["--output", "jsonl"]));
        assert!(strata.args.iter().any(|arg| arg.contains("strata-x.json")));
        assert_eq!(strata.endpoint.as_deref(), Some("http://127.0.0.1:8080/v1"));
        assert!(!strata.args.iter().any(|arg| arg == "--engine"));
        let mock = LaunchRequest::strata_with_engine(
            PathBuf::from("/opt/strata/bin/strata"),
            Path::new("/home/u/.local/share/strata/install/strata-x.json"),
            8080,
            Some("mock".to_string()),
        );
        assert!(mock.args.windows(2).any(|pair| pair == ["--engine", "mock"]));

        let magnitude = LaunchRequest::magnitude(
            PathBuf::from("/models/engines/magnitude/cli/0.3.52/magnitude"),
            10100,
        );
        assert_eq!(magnitude.args, vec!["serve"]);
        assert_eq!(
            magnitude.env,
            vec![("MAGNITUDE_PORT".to_string(), "10100".to_string())]
        );
        assert_eq!(
            magnitude.cwd.as_deref(),
            Some(Path::new("/models/engines/magnitude/cli/0.3.52"))
        );
        assert_eq!(
            magnitude.endpoint.as_deref(),
            Some("http://127.0.0.1:10100/inference/v1")
        );
    }

    #[test]
    fn oversized_engine_log_is_rotated_not_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("engine.log");
        fs::write(&log_path, vec![b'a'; MAX_LOG_FILE_BYTES as usize + 1]).unwrap();
        let file = open_log_file(&log_path);
        assert!(file.is_some());
        drop(file);
        assert_eq!(fs::metadata(&log_path).unwrap().len(), 0);
        let backup = log_backup_path(&log_path);
        assert_eq!(fs::metadata(&backup).unwrap().len(), MAX_LOG_FILE_BYTES + 1);
    }

    #[test]
    fn engine_log_rotates_at_runtime_and_keeps_recent_history() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("engine.log");
        let backup = log_backup_path(&log_path);
        let engine = HeadlessEngine::new(log_path.clone());
        {
            let mut guard = engine.shared.lock().unwrap();
            guard.log_file = open_log_file(&log_path);
            let line = "x".repeat(1800);
            for index in 0..700 {
                guard.log_line(&format!("{index:04} {line}"));
            }
        }
        let current = fs::metadata(&log_path).unwrap().len();
        assert!(current > 0 && current <= MAX_LOG_FILE_BYTES, "{current}");
        assert!(backup.is_file(), "the previous part must be kept");
        let previous = fs::metadata(&backup).unwrap().len();
        assert!(previous > 0 && previous <= MAX_LOG_FILE_BYTES, "{previous}");
        let recent = fs::read_to_string(&log_path).unwrap();
        assert!(recent.contains("0699 "), "the newest lines stay in engine.log");
        assert!(!recent.contains("0000 "), "older lines moved to the backup");
        let previous_text = fs::read_to_string(&backup).unwrap();
        assert!(previous_text.contains("0000 "), "the backup keeps earlier history");
    }

    #[test]
    fn missing_managed_engine_names_the_download() {
        let dir = tempfile::tempdir().unwrap();
        let engine = HeadlessEngine::new(dir.path().join("engine-strata.log"));
        let req = LaunchRequest::strata(dir.path().join("missing-strata"), &dir.path().join("p.json"), 8080);
        let error = engine.start_launch(req).unwrap_err();
        assert!(error.contains("was not found"), "{error}");
        assert!(error.contains("Download the Strata engine first"), "{error}");
        assert_eq!(engine.status().state, "failed");
    }

    #[cfg(unix)]
    #[test]
    fn generic_launch_passes_args_env_cwd_and_stops_with_sigterm() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("cli/0.3.52");
        fs::create_dir_all(&work).unwrap();
        let program = work.join("fake-magnitude");
        write_executable(
            &program,
            "#!/bin/sh\necho \"args=$* pwd=$(pwd) port=$MAGNITUDE_PORT\"\ntrap 'echo got-term; exit 0' TERM\nwhile true; do sleep 0.05; done\n",
        );
        let log_path = dir.path().join("engine-magnitude.log");
        let engine = HeadlessEngine::new(log_path.clone());
        let req = LaunchRequest::magnitude(program, 10123);
        engine.start_launch(req).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = engine.status();
            if status.log_tail.iter().any(|line| line.contains("args=serve") && line.contains("port=10123")) {
                assert!(status.log_tail.iter().any(|line| line.contains("pwd=") && line.contains("cli/0.3.52")));
                assert_eq!(status.endpoint.as_deref(), Some("http://127.0.0.1:10123/inference/v1"));
                assert_eq!(status.state, "running");
                break;
            }
            assert!(Instant::now() < deadline, "log never arrived: {status:?}");
            thread::sleep(Duration::from_millis(20));
        }
        engine.stop().unwrap();
        let status = engine.status();
        assert_eq!(status.state, "stopped");
        assert!(status.pid.is_none());
        let text = fs::read_to_string(&log_path).unwrap();
        assert!(text.contains("Engine stopped"));
    }
}
