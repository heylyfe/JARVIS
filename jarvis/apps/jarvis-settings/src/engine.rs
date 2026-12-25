//! Starts and stops the local llama.cpp engine headless (no window, no web UI)
//! and keeps the last lines of its log so a failed start shows why.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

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
        }
    }
}

/// The same arguments as the Jarvis llama-server configuration: loopback
/// only, no web UI, no agent, metrics on, prompt cache on, fixed device.
pub fn llama_server_args(req: &StartRequest) -> Vec<String> {
    let mut args = vec![
        "--model".to_string(),
        req.model.display().to_string(),
        "--host".to_string(),
        req.host.to_string(),
        "--port".to_string(),
        req.port.to_string(),
        "--ctx-size".to_string(),
        req.context_tokens.to_string(),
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
    ];
    match &req.gpu_device {
        None => args.extend(
            ["--device", "none", "--gpu-layers", "0", "--no-op-offload"]
                .iter()
                .map(|part| part.to_string()),
        ),
        Some(device) => args.extend(
            ["--device", device.as_str(), "--gpu-layers", "99"]
                .iter()
                .map(|part| part.to_string()),
        ),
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

struct Shared {
    status: EngineStatus,
    child: Option<Child>,
    log: VecDeque<String>,
    log_file: Option<File>,
}

impl Shared {
    fn log_line(&mut self, line: &str) {
        let mut clipped: String = line.chars().take(MAX_LOG_LINE_CHARS).collect();
        if line.chars().count() > MAX_LOG_LINE_CHARS {
            clipped.push_str("...");
        }
        if let Some(file) = self.log_file.as_mut() {
            let _ = writeln!(file, "{clipped}");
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

    /// Starts `llama-server` with no window and piped output. A failed start
    /// keeps the reason in `status.error` and in the log.
    pub fn start(&self, req: StartRequest) -> Result<(), String> {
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

        let mut command = Command::new(&req.program);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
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
                self.fail(&message);
                return Err(message);
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let log_file = open_log_file(&self.log_path);
        let mut guard = self.shared.lock().unwrap();
        guard.log.clear();
        guard.log_file = log_file;
        guard.log_line(&format!(
            "[jarvis-settings] Starting {} headless on {}:{} ({} context tokens).",
            req.program.display(),
            req.host,
            req.port,
            req.context_tokens
        ));
        if let Some(threads) = req.threads {
            guard.log_line(&format!("[jarvis-settings] Threads: {threads}"));
        }
        match &req.gpu_device {
            Some(device) => guard.log_line(&format!(
                "[jarvis-settings] Graphics card: {device} (--gpu-layers 99)"
            )),
            None => guard.log_line("[jarvis-settings] Running on the processor (--device none)."),
        }
        guard.status = EngineStatus {
            state: "running".to_string(),
            pid: Some(child.id()),
            exit_code: None,
            error: None,
            binary: Some(req.program.display().to_string()),
            model: Some(req.model.display().to_string()),
            port: req.port,
            context_tokens: req.context_tokens,
            gpu_device: req.gpu_device.clone(),
            api_key_file: Some(req.api_key_file.display().to_string()),
            endpoint: Some(format!("http://{}:{}/v1", req.host, req.port)),
            log_file: self.log_path.display().to_string(),
            log_tail: Vec::new(),
        };
        guard.child = Some(child);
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

    /// Stops the engine. Safe to call when it is already stopped.
    pub fn stop(&self) -> Result<(), String> {
        let mut guard = self.shared.lock().unwrap();
        if let Some(mut child) = guard.child.take() {
            let _ = child.kill();
            if let Err(error) = child.wait() {
                guard.child = Some(child);
                return Err(format!("Could not stop the engine: {error}"));
            }
            guard.status.state = "stopped".to_string();
            guard.status.pid = None;
            guard.status.error = None;
            guard.log_line("[jarvis-settings] Engine stopped.");
        } else {
            guard.status.state = "stopped".to_string();
            guard.status.pid = None;
            guard.status.error = None;
        }
        guard.refresh_tail();
        Ok(())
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

fn open_log_file(path: &Path) -> Option<File> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::metadata(path).map(|meta| meta.len() > MAX_LOG_FILE_BYTES).unwrap_or(false) {
        let _ = fs::remove_file(path);
    }
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Makes sure the API-key file exists with a random 256-bit key. The key is
/// never written to the log.
fn ensure_api_key(path: &Path) -> Result<(), String> {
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
        assert!(joined.contains("--no-webui"));
        assert!(joined.contains("--no-agent"));
        assert!(joined.contains("--metrics"));
        assert!(joined.contains("--device none --gpu-layers 0 --no-op-offload"));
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
        assert!(joined.contains("--device Vulkan0 --gpu-layers 99"));
        assert!(!gpu_args.iter().any(|arg| arg == "--threads"));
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
    }

    #[cfg(unix)]
    fn fake_program(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-llama-server");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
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
                let error = status.error.unwrap();
                assert!(error.contains("exited with code 7"), "{error}");
                assert!(status
                    .log_tail
                    .iter()
                    .any(|line| line.contains("error: failed to load model")));
                break;
            }
            assert!(Instant::now() < deadline, "engine never failed: {status:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn stop_when_stopped_is_ok() {
        let dir = tempfile::tempdir().unwrap();
        let engine = HeadlessEngine::new(dir.path().join("engine.log"));
        engine.stop().unwrap();
        assert_eq!(engine.status().state, "stopped");
    }
}
