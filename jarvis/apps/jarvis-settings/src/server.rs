//! Local HTTP server for the Jarvis settings screen and its JSON API.
//! It binds to 127.0.0.1 by default; every change is saved in Jarvis's own
//! settings file.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::catalog::{self, Platform};
use crate::download::{DownloadClient, DownloadManager, DownloadRequest, UreqDownload, RESERVE_BYTES};
use crate::engine::{EngineManager, EngineStatus, LaunchRequest, StartRequest, WatchdogEvent};
use crate::monitor::{MonitoredEngine, MonitorService};
use crate::release::{self, GitHubSource, ReleaseSource};
use crate::scanner;
use crate::settings::{JarvisSettings, LoadStatus, MonitorConfig, Paths, PetConfig};
use crate::startup::{Autostart, SystemAutostart};
use crate::storage::{self, human_bytes};
use crate::update::{self, GitHubUpdateSource, UpdateSource};

const MAX_HEADER_BYTES: usize = 32 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Pill notices are short status lines; keep one rotated file so the file
/// cannot grow for the life of the install.
const MAX_PILL_EVENTS_BYTES: u64 = 64 * 1024;

fn pill_backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".1");
    path.with_file_name(name)
}

fn rotate_pill_events(path: &Path) {
    let backup = pill_backup_path(path);
    let _ = std::fs::remove_file(&backup);
    let _ = std::fs::rename(path, &backup);
}
#[cfg(test)]
const LOCAL_BUILD_LABEL: &str = "local build (not from a release)";

/// Checks that the About version, release tag and commit cannot disagree.
/// The crate version is the source of truth: a release tag must be exactly
/// `v<crate version>`, and a local build must use the plain local label.
#[cfg(test)]
fn check_about_identity(version: &str, release: &str, commit: &str) -> Result<(), String> {
    if release == LOCAL_BUILD_LABEL {
        if commit != "unknown"
            && !(commit.len() == 7
                && commit
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        {
            return Err(format!("commit {commit:?} is not a 7-character git hash"));
        }
        return Ok(());
    }
    let expected = format!("v{version}");
    if release != expected {
        return Err(format!(
            "release {release:?} does not match crate version {version:?} (expected {expected:?})"
        ));
    }
    if !(commit.len() == 7
        && commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Err(format!("commit {commit:?} is not a 7-character git hash"));
    }
    Ok(())
}

pub struct AppState {
    pub paths: Paths,
    pub settings: Mutex<JarvisSettings>,
    pub load_status: LoadStatus,
    pub source: Arc<dyn ReleaseSource>,
    pub downloads: Arc<DownloadManager>,
    pub engines: EngineManager,
    pub monitor: MonitorService,
    pub platform: Platform,
    pub autostart: Arc<dyn Autostart>,
    pub updates: Arc<dyn UpdateSource>,
    focus_handler: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    /// Called after any saved settings change, so the native window can update
    /// its tray icon when the pet changes.
    settings_changed_handler: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    watchdog_started: AtomicBool,
    /// Download jobs already announced on the pill, keyed by kind and id.
    notified_downloads: Mutex<std::collections::BTreeSet<String>>,
    /// Serialises pill notice appends and rotation.
    pill_events_lock: Mutex<()>,
    /// Where Echo's desktop agent control endpoint file lives.
    pub echo_endpoint: Mutex<PathBuf>,
    /// Test-only hook: pauses llama.cpp start while the settings lock is held,
    /// so a test can prove a settings save cannot slip into the middle of it.
    #[cfg(test)]
    pub(crate) start_pause: Mutex<Option<StartPause>>,
}

#[cfg(test)]
pub(crate) struct StartPause {
    pub entered: std::sync::mpsc::Sender<()>,
    pub release: std::sync::mpsc::Receiver<()>,
}

impl AppState {
    /// Production state: GitHub API and ureq downloads.
    pub fn new(paths: Paths) -> Result<Arc<Self>, String> {
        Self::with_client(
            paths,
            Arc::new(GitHubSource::new()),
            Arc::new(UreqDownload::new()),
        )
    }

    /// Testable state with injected release and download clients.
    pub fn with_client(
        paths: Paths,
        source: Arc<dyn ReleaseSource>,
        client: Arc<dyn DownloadClient>,
    ) -> Result<Arc<Self>, String> {
        Self::with_services(
            paths,
            source,
            client,
            Arc::new(SystemAutostart::current()),
            Arc::new(GitHubUpdateSource::new()),
        )
    }

    /// Full constructor with injectable Start-up and update services, so tests
    /// never touch the real Start-up entry or the network.
    pub fn with_services(
        paths: Paths,
        source: Arc<dyn ReleaseSource>,
        client: Arc<dyn DownloadClient>,
        autostart: Arc<dyn Autostart>,
        updates: Arc<dyn UpdateSource>,
    ) -> Result<Arc<Self>, String> {
        let (settings, load_status) = JarvisSettings::load(&paths)?;
        let downloads = Arc::new(DownloadManager::with_client(
            settings.models_dir.clone(),
            client,
        ));
        let engines = EngineManager::new(&paths);
        Ok(Arc::new(Self {
            platform: Platform::current(),
            paths,
            settings: Mutex::new(settings),
            load_status,
            source,
            downloads,
            engines,
            monitor: MonitorService::system(),
            autostart,
            updates,
            focus_handler: Mutex::new(None),
            settings_changed_handler: Mutex::new(None),
            watchdog_started: AtomicBool::new(false),
            notified_downloads: Mutex::new(std::collections::BTreeSet::new()),
            pill_events_lock: Mutex::new(()),
            echo_endpoint: Mutex::new(crate::echo_control::default_endpoint()),
            #[cfg(test)]
            start_pause: Mutex::new(None),
        }))
    }

    /// Registers what the native window does when another launch asks it to
    /// come to the front. The browser-only server leaves this unset.
    pub fn set_focus_handler(&self, handler: Option<Box<dyn Fn() + Send + Sync>>) {
        *self.focus_handler.lock().unwrap() = handler;
    }

    /// Registers what the native window does when settings are saved (the
    /// tray icon follows the chosen pet).
    pub fn set_settings_changed_handler(&self, handler: Option<Box<dyn Fn() + Send + Sync>>) {
        *self.settings_changed_handler.lock().unwrap() = handler;
    }

    /// Current pixel pet settings for the tray icon and window.
    pub fn pet_settings(&self) -> PetConfig {
        self.settings.lock().unwrap().pet.clone()
    }

    fn notify_settings_changed(&self) {
        let handler = self.settings_changed_handler.lock().unwrap();
        if let Some(handler) = handler.as_ref() {
            handler();
        }
    }

    /// Stops every running managed engine. Used by Quit from the tray, by
    /// closing the window when there is no tray, and by shutdown signals, so no
    /// engine is left behind.
    pub fn stop_running_engines(&self) -> Result<Vec<String>, String> {
        let mut stopped = Vec::new();
        for (id, engine) in self.engines.all() {
            if engine.status().state != "running" {
                continue;
            }
            engine.stop()?;
            stopped.push(
                catalog::engine(id)
                    .map(|choice| choice.name.to_string())
                    .unwrap_or_else(|| id.to_string()),
            );
        }
        Ok(stopped)
    }

    /// Writes a short notice for the wake pill host. One JSON object per line;
    /// the host reads only lines appended after it starts.
    pub fn publish_pill_text(&self, text: &str) {
        let path = &self.paths.pill_events;
        if let Some(parent) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                eprintln!(
                    "jarvis-settings: could not create the pill notices folder {}: {error}",
                    parent.display()
                );
                return;
            }
        }
        let line = json!({ "text": text }).to_string() + "\n";
        let _guard = self
            .pill_events_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.len() > 0
                && meta.len().saturating_add(line.len() as u64) > MAX_PILL_EVENTS_BYTES
            {
                rotate_pill_events(path);
            }
        }
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(line.as_bytes()) {
                    eprintln!(
                        "jarvis-settings: could not write the pill notice {}: {error}",
                        path.display()
                    );
                }
            }
            Err(error) => eprintln!(
                "jarvis-settings: could not open the pill notices file {}: {error}",
                path.display()
            ),
        }
    }

    /// Announces each finished download once on the pill. The settings server's
    /// background thread calls this; tests call it directly.
    pub fn notify_finished_downloads(&self) {
        let mut jobs = self.downloads.jobs();
        jobs.sort_by(|a, b| a.engine_id.cmp(&b.engine_id));
        for job in jobs {
            if job.phase != "done" {
                continue;
            }
            let key = format!("{:?}:{}", job.kind, job.engine_id);
            let first = {
                let mut seen = self.notified_downloads.lock().unwrap();
                seen.insert(key)
            };
            if first {
                if self.engines.llama().status().state == "running" {
                    start_bigger_engine(self);
                }
                self.publish_pill_text(&format!("{} downloaded", job.engine_name));
            }
        }
    }

    /// Checks every managed engine once. The background watchdog thread calls
    /// this every 500 ms; tests call it directly.
    pub fn watchdog_tick(&self) -> Vec<String> {
        self.notify_finished_downloads();
        let enabled = self.settings.lock().unwrap().watchdog.enabled;
        let downloads_active = self.downloads.has_active();
        let mut events = Vec::new();
        for (id, engine) in self.engines.all() {
            if downloads_active {
                // Do not restart an engine while a download is running: the
                // download may be replacing the engine or model files. Still
                // refresh the status so the exit is recorded, then restart on
                // the first tick after downloads finish.
                let _ = engine.status();
                continue;
            }
            let Some(event) = engine.watchdog_tick(enabled) else {
                continue;
            };
            let name = catalog::engine(id)
                .map(|choice| choice.name.to_string())
                .unwrap_or_else(|| id.to_string());
            let (pill_text, detail) = match event {
                WatchdogEvent::Restarted { .. } => (
                    format!("{name} restarted once"),
                    format!("{name} exited on its own and was restarted once. See the engine log."),
                ),
                WatchdogEvent::GaveUp { reason, .. } => (
                    format!("{name} keeps crashing"),
                    format!("{name} keeps crashing. Jarvis stopped restarting it. {reason}"),
                ),
            };
            eprintln!("jarvis-settings: {detail}");
            self.publish_pill_text(&pill_text);
            events.push(detail);
        }
        events
    }

    /// Starts the crash watchdog thread once. It holds only a weak reference,
    /// so it exits when the settings server does.
    pub fn start_watchdog(self: &Arc<Self>) {
        if self.watchdog_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(self);
        thread::spawn(move || loop {
            thread::sleep(Duration::from_millis(500));
            let Some(state) = weak.upgrade() else {
                break;
            };
            state.watchdog_tick();
        });
    }

    fn settings_snapshot(&self) -> JarvisSettings {
        let mut guard = self.settings.lock().unwrap();
        // Another settings screen, or a save from outside, may have changed
        // the file since this screen last read it. Show the newest values so
        // two open screens do not keep overwriting each other with old ones.
        if let Ok((fresh, _)) = JarvisSettings::load(&self.paths) {
            *guard = fresh.clone();
            return fresh;
        }
        guard.clone()
    }

    fn models_dir(&self) -> PathBuf {
        self.settings_snapshot().models_dir
    }

    /// Stops Echo's running screen task, then every managed engine. Tray Quit,
    /// closing the window when there is no tray, and browser-only shutdown use
    /// this so no click continues after Jarvis exits and no engine process is
    /// left behind.
    pub fn stop_for_quit(&self) {
        let endpoint = self
            .echo_endpoint
            .lock()
            .map(|path| path.clone())
            .unwrap_or_else(|_| crate::echo_control::default_endpoint());
        if let Err(error) = crate::echo_control::request_stop(&endpoint) {
            // No agent running is the normal case when nothing was asked of
            // Echo; only report a real failure.
            if !error.contains("not running") && !error.contains("No Echo") {
                eprintln!("jarvis-settings: could not stop Echo task on quit: {error}");
            }
        }
        if let Err(error) = self.stop_running_engines() {
            eprintln!("jarvis-settings: could not stop engines on quit: {error}");
        }
    }
}

/// Binds the loopback listener before anything prints a URL or opens a window.
pub fn bind_listener(host: &str, port: u16) -> Result<TcpListener, String> {
    TcpListener::bind((host, port)).map_err(|e| format!("Cannot listen on {host}:{port}: {e}"))
}

/// Serves on an already bound listener until the process ends. Prints the
/// address and paths, which is useful in `--open` mode and in a terminal.
pub fn serve_listener(listener: TcpListener, state: Arc<AppState>) -> Result<(), String> {
    state.start_watchdog();
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    println!("Jarvis settings: http://{addr}/");
    println!("Settings file: {}", state.paths.config_file.display());
    println!("Models folder: {}", state.models_dir().display());
    accept_loop(listener, state);
    Ok(())
}

/// Serves the browser settings page until `should_stop` returns true, then
/// stops the Echo task and every running engine before returning. Used by the
/// browser-only server so SIGTERM or SIGINT does not leave an engine behind.
pub fn serve_browser_listener(
    listener: TcpListener,
    state: Arc<AppState>,
    mut should_stop: impl FnMut() -> bool,
) -> Result<(), String> {
    state.start_watchdog();
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    println!("Jarvis settings: http://{addr}/");
    println!("Settings file: {}", state.paths.config_file.display());
    println!("Models folder: {}", state.models_dir().display());
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Cannot watch the settings server for shutdown: {e}"))?;
    loop {
        if should_stop() {
            state.stop_for_quit();
            return Ok(());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let state = Arc::clone(&state);
                thread::spawn(move || {
                    let _ = handle_connection(stream, state);
                });
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => thread::sleep(Duration::from_millis(25)),
        }
    }
}

/// Serves on an already bound listener in a background thread. Returns the
/// bound address, so the native window only loads the page after the server
/// is ready.
pub fn spawn_listener(listener: TcpListener, state: Arc<AppState>) -> Result<SocketAddr, String> {
    let local = listener.local_addr().map_err(|e| e.to_string())?;
    thread::spawn(move || accept_loop(listener, state));
    Ok(local)
}

/// Starts serving in a background thread (used by tests). Returns the base
/// URL and bound address.
pub fn spawn_server(state: Arc<AppState>, addr: &str) -> Result<(String, SocketAddr), String> {
    let listener = TcpListener::bind(addr).map_err(|e| format!("Cannot listen on {addr}: {e}"))?;
    let local = spawn_listener(listener, state)?;
    Ok((format!("http://{local}"), local))
}

/// Binds `host:port`, starts the background server thread and returns the base
/// URL. Used by the native window helper so the page is never loaded before
/// the server accepts connections.
pub fn start_server(
    state: Arc<AppState>,
    host: &str,
    port: u16,
) -> Result<(String, SocketAddr), String> {
    let listener = bind_listener(host, port)?;
    let local = spawn_listener(listener, Arc::clone(&state))?;
    state.start_watchdog();
    Ok((format!("http://{local}"), local))
}

/// Serves until the process ends.
pub fn serve(state: Arc<AppState>, host: &str, port: u16) -> Result<(), String> {
    let listener = bind_listener(host, port)?;
    serve_listener(listener, state)
}

fn accept_loop(listener: TcpListener, state: Arc<AppState>) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let state = Arc::clone(&state);
                thread::spawn(move || {
                    let _ = handle_connection(stream, state);
                });
            }
            Err(_) => continue,
        }
    }
}

struct ApiResponse {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

fn json_response(status: u16, value: Value) -> ApiResponse {
    ApiResponse {
        status,
        content_type: "application/json; charset=utf-8",
        body: serde_json::to_vec(&value).unwrap_or_else(|_| b"{\"error\":\"serialize failed\"}".to_vec()),
    }
}

fn ok(value: Value) -> ApiResponse {
    json_response(200, value)
}

fn fail(status: u16, message: impl Into<String>) -> ApiResponse {
    json_response(status, json!({ "error": message.into() }))
}

fn handle_connection(mut stream: TcpStream, state: Arc<AppState>) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    // One socket handle for both reading and writing: a second duplicate
    // handle can reset the connection on Windows when the request ends.
    let mut reader = BufReader::new(&stream);

    let mut request_line = String::new();
    reader.read_line(&mut request_line).map_err(|e| e.to_string())?;
    let mut words = request_line.split_whitespace();
    let method = words.next().unwrap_or("").to_string();
    let target = words.next().unwrap_or("/").to_string();
    if method.is_empty() || !target.starts_with('/') {
        write_response(&mut stream, fail(400, "Malformed request."))?;
        return Ok(());
    }

    let mut content_length = 0usize;
    let mut header_bytes = 0usize;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        header_bytes += read;
        if header_bytes > MAX_HEADER_BYTES {
            write_response(&mut stream, fail(431, "Headers are too large."))?;
            return Ok(());
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| "Invalid Content-Length.".to_string())?;
            }
        }
    }
    if content_length > MAX_BODY_BYTES {
        write_response(&mut stream, fail(413, "Request body is too large."))?;
        return Ok(());
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    }
    drop(reader);
    let path = target.split(['?', '#']).next().unwrap_or("/");
    let response = route(&state, &method, path, &body);
    write_response(&mut stream, response)?;
    Ok(())
}

fn write_response(stream: &mut TcpStream, response: ApiResponse) -> Result<(), String> {
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        response.status,
        reason,
        response.content_type,
        response.body.len()
    );
    stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(&response.body).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}

fn route(state: &AppState, method: &str, path: &str, body: &[u8]) -> ApiResponse {
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    match (method, segments.as_slice()) {
        ("GET", []) | ("GET", ["index.html"]) => ApiResponse {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: crate::ui::page().into_bytes(),
        },
        ("GET", ["assets", "app.js"]) => ApiResponse {
            status: 200,
            content_type: "text/javascript; charset=utf-8",
            body: crate::ui::script().as_bytes().to_vec(),
        },
        ("GET", ["favicon.ico"]) => ApiResponse {
            status: 204,
            content_type: "image/x-icon",
            body: Vec::new(),
        },
        ("GET", ["api", "health"]) => ok(json!({
            "ok": true,
            "name": "jarvis-settings",
            "version": env!("CARGO_PKG_VERSION"),
        })),
        ("GET", ["api", "state"]) => ok(snapshot(state)),
        ("GET", ["api", "about"]) => ok(about_snapshot(state)),
        ("POST", ["api", "updates", "check"]) => check_updates(state),
        ("GET", ["api", "startup"]) => ok(startup_snapshot(state)),
        ("POST", ["api", "startup"]) => set_startup(state, body),
        ("POST", ["api", "window", "focus"]) => focus_window(state),
        ("GET", ["api", "downloads"]) => ok(json!({ "jobs": state.downloads.jobs() })),
        ("POST", ["api", "downloads", "cancel"]) => download_cancel(state, body),
        ("POST", ["api", "setup", "start"]) => setup_start(state, body),
        ("POST", ["api", "setup", "complete"]) => setup_complete(state),
        ("POST", ["api", "setup", "cancel"]) => setup_cancel(state),
        ("POST", ["api", "echo", "settings"]) => set_echo(state, body),
        ("GET", ["api", "echo", "jobs"]) => ok(json!({ "jobs": crate::echo_jobs::load(&state.paths.echo_jobs) })),
        ("POST", ["api", "echo", "jobs", "undo"]) => echo_job_undo(state, body),
        ("POST", ["api", "pet", "settings"]) => pet_settings(state, body),
        ("POST", ["api", "engine", "watchdog"]) => set_watchdog(state, body),
        ("POST", ["api", "quiet-hours"]) => set_quiet_hours(state, body),
        ("POST", ["api", "brain"]) => set_brain(state, body),
        ("POST", ["api", "models-dir"]) => set_models_dir(state, body),
        ("POST", ["api", "scan"]) => scan_folder(state, body),
        ("POST", ["api", "import"]) => import_models(state, body),
        ("POST", ["api", "import", "remove"]) => forget_model(state, body),
        ("POST", ["api", "models", "remove"]) => remove_model(state, body),
        ("POST", ["api", "speech"]) => set_speech(state, body),
        ("POST", ["api", "speech", "remove"]) => speech_remove(state, body),
        ("POST", ["api", "speech", id, "download"]) => speech_download(state, id),
        ("GET", ["api", "engines", id, "release"]) => engine_release(state, id),
        ("POST", ["api", "engines", id, "download"]) => engine_download(state, id, body),
        ("POST", ["api", "engines", id, "remove"]) => engine_remove(state, id),
        ("POST", ["api", "engines", id, "start"]) => engine_start(state, id),
        ("POST", ["api", "engines", id, "stop"]) => engine_stop(state, id),
        ("POST", ["api", "engines", id, "settings"]) => match *id {
            "llama.cpp" => engine_settings(state, body),
            other => engine_config(state, other, body),
        },
        ("POST", ["api", "models", id, "download"]) => model_download(state, id, body),
        ("GET", ["api", "monitor"]) => ok(monitor_snapshot(state)),
        ("POST", ["api", "monitor", "settings"]) => monitor_settings(state, body),
        ("POST", ["api", "monitor", "unload"]) => monitor_unload(state),
        ("POST", ["api", "engine", "start"]) => engine_start(state, "llama.cpp"),
        ("POST", ["api", "engine", "stop"]) => engine_stop(state, "llama.cpp"),
        ("POST", ["api", "engine", "settings"]) => engine_settings(state, body),
        _ => fail(404, format!("No route for {method} {path}.")),
    }
}

fn body_json(body: &[u8]) -> Result<Value, String> {
    if body.is_empty() {
        Ok(json!({}))
    } else {
        serde_json::from_slice(body).map_err(|e| format!("Invalid JSON body: {e}"))
    }
}

fn body_text(body: &Value, key: &str) -> Result<String, String> {
    body.get(key)
        .and_then(Value::as_str)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .ok_or_else(|| format!("Missing or empty text field: {key}"))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Expands `~` and requires a full path, so the server's working directory
/// never decides where models go.
fn full_path(input: &str, field: &str) -> Result<PathBuf, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err(format!("Enter a folder path in {field}."));
    }
    let expanded = if text == "~" {
        home_dir().ok_or_else(|| "Cannot find your home folder.".to_string())?
    } else if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        home_dir()
            .ok_or_else(|| "Cannot find your home folder.".to_string())?
            .join(rest)
    } else {
        PathBuf::from(text)
    };
    if !expanded.is_absolute() {
        return Err(format!(
            "Use a full folder path (or ~ for your home folder): {text}"
        ));
    }
    Ok(expanded)
}

fn update_settings<F>(state: &AppState, change: F) -> Result<(), String>
where
    F: FnOnce(&mut JarvisSettings) -> Result<(), String>,
{
    {
        let mut guard = state.settings.lock().unwrap();
        let next = JarvisSettings::update(&state.paths, change)?;
        *guard = next;
    }
    state.notify_settings_changed();
    Ok(())
}

fn set_brain(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let slot = match body_text(&body, "slot") {
        Ok(slot) => slot,
        Err(error) => return fail(400, error),
    };
    let model_id = match body_text(&body, "model") {
        Ok(id) => id,
        Err(error) => return fail(400, error),
    };
    if catalog::model(&model_id).is_none() {
        return fail(400, format!("Unknown model: {model_id}"));
    }
    let before = state.settings_snapshot();
    let main_change = slot == "main" && before.main_brain != model_id;
    let mut candidate = before.clone();
    candidate.main_brain = model_id.clone();
    // Changing the main model of a running engine used to leave the engine on
    // the old GGUF, so the host refused every question. Check the new model
    // before saving, then stop and restart the engine on it.
    let restart_needed =
        main_change && state.engines.llama().status().state == "running";
    if restart_needed {
        if let Err(error) = resolve_llama_model(&candidate, &candidate.models_dir) {
            return fail(
                400,
                format!(
                    "The main brain was not changed because llama.cpp is running and cannot load the new model. {error}"
                ),
            );
        }
    }
    let result = update_settings(state, |settings| {
        match slot.as_str() {
            "main" => settings.main_brain = model_id.clone(),
            "bigger" => settings.bigger_brain = model_id.clone(),
            other => return Err(format!("Unknown brain slot: {other}")),
        }
        Ok(())
    });
    if let Err(error) = result {
        return fail(400, error);
    }
    let mut message: Option<String> = None;
    let mut engine_restarted = false;
    if restart_needed {
        let choice_name = catalog::model(&model_id)
            .map(|choice| choice.name)
            .unwrap_or(model_id.as_str());
        let engine = state.engines.llama();
        if let Err(error) = engine.stop() {
            message = Some(format!(
                "Saved the new main brain, but llama.cpp could not stop: {error} Stop and start it in Engines."
            ));
        } else {
            match start_llama_engine(state) {
                Ok(_) => {
                    engine_restarted = true;
                    message = Some(format!(
                        "Saved. llama.cpp restarted with {choice_name}."
                    ));
                }
                Err(error) => {
                    message = Some(format!(
                        "Saved the new main brain, but llama.cpp could not start with {choice_name}: {error} Start it again in Engines."
                    ));
                }
            }
        }
    }
    if before.bigger_brain != state.settings_snapshot().bigger_brain
        && state.engines.llama().status().state == "running"
    {
        let _ = state.engines.bigger().stop();
        start_bigger_engine(state);
    }
    let snapshot = state.settings_snapshot();
    ok(json!({
        "ok": true,
        "main_brain": snapshot.main_brain,
        "bigger_brain": snapshot.bigger_brain,
        "engine_restarted": engine_restarted,
        "message": message,
    }))
}

/// First-run setup: claim the wizard and save the engine, main brain and quant
/// picks in one step. `setup.completed` turns true immediately, so a second
/// window (or a reload) cannot open the wizard again while downloads finish.
fn setup_start(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let model_id = match body_text(&body, "model") {
        Ok(id) => id,
        Err(error) => return fail(400, error),
    };
    let engine_id = body
        .get("engine")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(crate::settings::DEFAULT_ACTIVE_ENGINE)
        .to_string();
    let Some(engine_choice) = catalog::engine(&engine_id) else {
        return fail(400, format!("Unknown engine: {engine_id}"));
    };
    if !matches!(engine_choice.id, "llama.cpp" | "strata" | "magnitude") {
        return fail(400, format!("{} is not available in first-run setup.", engine_choice.name));
    }
    let Some(choice) = catalog::model(&model_id) else {
        return fail(400, format!("Unknown model: {model_id}"));
    };
    let quant_id = body
        .get("quant")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string);
    let quant = match &quant_id {
        Some(name) => match choice.quant(name) {
            Some(quant) => quant,
            None => return fail(400, format!("{} has no {} quant.", choice.name, name)),
        },
        None => choice.default_quant(),
    };
    let mut guard = state.settings.lock().unwrap();
    let mut already_started = false;
    let updated = JarvisSettings::update(&state.paths, |next| {
        if next.setup.completed {
            already_started = true;
            return Err(
                "Jarvis setup was already started or finished in another window.".to_string(),
            );
        }
        next.main_brain = model_id.clone();
        next.main_quant = quant.quant.to_string();
        next.active_engine = engine_choice.id.to_string();
        next.setup.completed = true;
        Ok(())
    });
    let next = match updated {
        Ok(next) => next,
        Err(error) if already_started => return fail(409, error),
        Err(error) => return fail(500, error),
    };
    *guard = next;
    let settings = guard.clone();
    drop(guard);
    state.notify_settings_changed();
    let report = scanner::scan_models_folder(&settings.models_dir, &settings.imported_models, &settings.models_dir);
    let findings = report.map(|report| report.findings).unwrap_or_default();
    let model_ready = catalog::detect_quant(&settings, quant, &findings).is_some();
    let extra = if engine_choice.id == "llama.cpp" {
        settings.llama_server_path.as_deref()
    } else {
        None
    };
    let engine_installed = catalog::find_installed(engine_choice, &settings.models_dir, extra).is_some();
    ok(json!({
        "ok": true,
        "engine": { "id": engine_choice.id, "name": engine_choice.name, "needs": engine_choice.needs },
        "model": {
            "id": choice.id,
            "name": choice.name,
            "size_text": human_bytes(quant.size_bytes),
            "ram_gb": quant.ram_gb,
            "vram_gb": quant.vram_gb
        },
        "quant": {
            "quant": quant.quant,
            "file": quant.file,
            "size_bytes": quant.size_bytes,
            "size_text": human_bytes(quant.size_bytes),
            "ram_gb": quant.ram_gb,
            "vram_gb": quant.vram_gb,
            "sha256": quant.sha256
        },
        "model_ready": model_ready,
        "engine_installed": engine_installed,
        "message": format!("Setup started with {}, {} ({}). Setup is marked as started, so other windows will not open it again.", engine_choice.name, choice.name, quant.quant),
    }))
}

/// Saves the pixel pet settings read by the wake pill and the Windows tray.
fn pet_settings(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let Some(enabled) = body.get("enabled").and_then(Value::as_bool) else {
        return fail(400, "enabled must be true or false.");
    };
    let Some(pet) = body.get("pet").and_then(Value::as_str) else {
        return fail(400, "pet must be a pet id.");
    };
    let pet = pet.trim().to_string();
    let Some(size) = body.get("size").and_then(Value::as_u64) else {
        return fail(400, "size must be 1 (small), 2 (medium) or 3 (large).");
    };
    if !(u64::from(crate::settings::PET_SIZE_MIN)..=u64::from(crate::settings::PET_SIZE_MAX)).contains(&size) {
        return fail(400, "size must be 1 (small), 2 (medium) or 3 (large).");
    }
    let reactions = match body.get("reactions") {
        Some(Value::Bool(value)) => *value,
        Some(_) => return fail(400, "reactions must be true or false."),
        None => state.pet_settings().reactions,
    };
    let config = PetConfig {
        enabled,
        pet,
        size: size as u8,
        reactions,
    };
    if let Err(error) = config.validate() {
        return fail(400, error);
    }
    let name = design_tokens::pets::find(&config.pet)
        .map(|pet| pet.name.clone())
        .unwrap_or_else(|| "no pet".to_string());
    let size_label = match config.size {
        1 => "small",
        2 => "medium",
        _ => "large",
    };
    let restart = if cfg!(windows) {
        "The tray icon updates now. Restart jarvis-host to apply the change to the wake pill."
    } else {
        "Restart jarvis-host to apply the change to the wake pill."
    };
    match update_settings(state, |settings| {
        settings.pet = config.clone();
        Ok(())
    }) {
        Ok(()) => ok(json!({
            "ok": true,
            "pet": state.settings_snapshot().pet,
            "message": if config.enabled {
                format!(
                    "Pet saved: {name}, {size_label} size, reactions {}. {restart}",
                    if config.reactions { "on" } else { "off" }
                )
            } else {
                format!("Pet saved: off. {restart}")
            },
        })),
        Err(error) => fail(500, error),
    }
}

/// Engine crash watchdog on/off switch. On by default; off means Jarvis leaves
/// an engine that exits on its own stopped.
fn set_watchdog(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let enabled = match body.get("enabled") {
        Some(Value::Bool(value)) => *value,
        _ => return fail(400, "enabled must be true or false."),
    };
    match update_settings(state, |settings| {
        settings.watchdog.enabled = enabled;
        Ok(())
    }) {
        Ok(()) => ok(json!({
            "ok": true,
            "watchdog": state.settings_snapshot().watchdog,
            "message": if enabled {
                "Engine crash watchdog is on. Jarvis restarts a managed engine once if it exits on its own."
            } else {
                "Engine crash watchdog is off. Jarvis leaves an engine stopped when it exits on its own."
            },
        })),
        Err(error) => fail(500, error),
    }
}

/// Quiet hours: two local times. When on, Jarvis does not speak and the pill
/// dims inside the window. Off by default.
fn set_quiet_hours(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let enabled = match body.get("enabled") {
        Some(Value::Bool(value)) => *value,
        _ => return fail(400, "enabled must be true or false."),
    };
    let start = match body.get("start") {
        Some(Value::String(value)) => value.trim().to_string(),
        _ => return fail(400, "start must be a time like 22:00."),
    };
    let end = match body.get("end") {
        Some(Value::String(value)) => value.trim().to_string(),
        _ => return fail(400, "end must be a time like 07:00."),
    };
    let quiet = crate::settings::QuietHoursConfig {
        enabled,
        start: start.clone(),
        end: end.clone(),
    };
    if let Err(error) = quiet.validate() {
        return fail(400, error);
    }
    match update_settings(state, |settings| {
        settings.quiet_hours = quiet.clone();
        Ok(())
    }) {
        Ok(()) => ok(json!({
            "ok": true,
            "quiet_hours": state.settings_snapshot().quiet_hours,
            "message": if enabled {
                format!("Quiet hours are on: from {start} to {end}. Jarvis does not speak and the pill dims during this window.")
            } else {
                "Quiet hours are off. Jarvis speaks at all times.".to_string()
            },
        })),
        Err(error) => fail(500, error),
    }
}

/// Marks first-run setup as done (Skip, or Done after the last step).
fn setup_complete(state: &AppState) -> ApiResponse {
    match update_settings(state, |settings| {
        settings.setup.completed = true;
        Ok(())
    }) {
        Ok(()) => ok(json!({
            "ok": true,
            "setup": state.settings_snapshot().setup,
            "message": "Setup closed. You can change brains and engines in Settings at any time.",
        })),
        Err(error) => fail(500, error),
    }
}

/// Cancels first-run setup halfway: stops active downloads (removing partial
/// files), keeps the saved brain choice, and closes setup for later runs.
fn setup_cancel(state: &AppState) -> ApiResponse {
    match update_settings(state, |settings| {
        settings.setup.completed = true;
        Ok(())
    }) {
        Ok(()) => {
            let cancelled = state.downloads.cancel_active();
            ok(json!({
                "ok": true,
                "setup": state.settings_snapshot().setup,
                "cancelled": cancelled.len(),
                "message": "Setup cancelled. Downloads that were running have been stopped. Your brain choice is saved; finish downloads later in Model checker or Engines.",
            }))
        }
        Err(error) => fail(500, error),
    }
}

/// Echo on/off switch. Echo needs a picked brain whose model file is present,
/// so enabling without one fails clearly instead of starting a broken agent.
fn set_echo(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let enabled = match body.get("enabled") {
        Some(Value::Bool(value)) => *value,
        _ => return fail(400, "enabled must be true or false."),
    };
    let mut guard = state.settings.lock().unwrap();
    let mut message = "Echo is off.".to_string();
    let mut validation_error: Option<String> = None;
    let updated = JarvisSettings::update(&state.paths, |next| {
        if enabled {
            let Some(choice) = catalog::model(&next.main_brain) else {
                let error = "Echo cannot be turned on with no brain picked. Pick a main brain and download it first.".to_string();
                validation_error = Some(error.clone());
                return Err(error);
            };
            let report = scanner::scan_models_folder(&next.models_dir, &next.imported_models, &next.models_dir);
            let findings = report.map(|report| report.findings).unwrap_or_default();
            if catalog::detect_model(next, choice, &findings).is_none() {
                let error = format!(
                    "Echo cannot be turned on yet: the main brain file for {} is not in the models folder. Download it first, then turn Echo on.",
                    choice.name
                );
                validation_error = Some(error.clone());
                return Err(error);
            }
            message = format!(
                "Echo is on. It uses {} with llama.cpp on port {}. The desktop agent reads this file each time it starts.",
                choice.name, next.engine.port
            );
        }
        next.echo.enabled = enabled;
        Ok(())
    });
    let next = match updated {
        Ok(next) => next,
        Err(error) => {
            return match validation_error {
                Some(message) => fail(400, message),
                None => fail(500, error),
            }
        }
    };
    let echo = next.echo.clone();
    *guard = next;
    drop(guard);
    state.notify_settings_changed();
    ok(json!({
        "ok": true,
        "echo": echo,
        "message": message,
    }))
}

fn echo_job_undo(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let id = match body.get("id").and_then(Value::as_u64) {
        Some(id) => id,
        None => return fail(400, "id must be a number."),
    };
    let jobs = crate::echo_jobs::load(&state.paths.echo_jobs);
    let Some(job) = jobs.iter().find(|job| job.id == id).cloned() else {
        return fail(404, "No Echo job with that id.");
    };
    if job.undone {
        return fail(400, "The last action in this job was already undone.");
    }
    if job.undo != "available" {
        let message = if job.undo_note.starts_with("cannot undo this one") {
            job.undo_note.clone()
        } else {
            format!("cannot undo this one: {}", job.undo_note)
        };
        return fail(400, message);
    }
    let endpoint = state
        .echo_endpoint
        .lock()
        .map(|path| path.clone())
        .unwrap_or_else(|_| crate::echo_control::default_endpoint());
    match crate::echo_control::request_undo(&endpoint, job.task_id) {
        Ok(value) => {
            if let Err(error) = crate::echo_jobs::mark_undone(&state.paths.echo_jobs, id) {
                eprintln!("jarvis-settings: could not mark Echo job undone: {error}");
            }
            let message = value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Undid the last action.")
                .to_string();
            ok(json!({
                "message": message,
                "jobs": crate::echo_jobs::load(&state.paths.echo_jobs),
            }))
        }
        Err(error) => {
            let message = if error.starts_with("cannot undo this one") {
                error
            } else {
                format!("cannot undo this one: {error}")
            };
            fail(400, message)
        }
    }
}

fn set_models_dir(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let input = match body_text(&body, "path") {
        Ok(path) => path,
        Err(error) => return fail(400, error),
    };
    if state.downloads.has_active() {
        return fail(
            400,
            "A download is still running. Wait for it to finish before changing the models folder.",
        );
    }
    let path = match full_path(&input, "path") {
        Ok(path) => path,
        Err(error) => return fail(400, error),
    };
    if let Err(error) = std::fs::create_dir_all(&path) {
        return fail(
            400,
            format!("Cannot create the folder {}: {error}", path.display()),
        );
    }
    let canonical = match std::fs::canonicalize(&path) {
        Ok(path) => scanner::clean_path(&path),
        Err(error) => return fail(400, format!("Cannot open {}: {error}", path.display())),
    };
    if !canonical.is_dir() {
        return fail(400, format!("This is not a folder: {}", canonical.display()));
    }
    let result = update_settings(state, |settings| {
        settings.models_dir = canonical.clone();
        Ok(())
    });
    match result {
        Ok(()) => {
            state.downloads.set_models_dir(canonical.clone());
            ok(json!({
                "ok": true,
                "models_dir": canonical,
                "storage": storage::storage_info(&canonical),
            }))
        }
        Err(error) => fail(500, error),
    }
}

fn scan_folder(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let input = match body_text(&body, "folder") {
        Ok(folder) => folder,
        Err(error) => return fail(400, error),
    };
    let folder = match full_path(&input, "folder") {
        Ok(folder) => folder,
        Err(error) => return fail(400, error),
    };
    let settings = state.settings_snapshot();
    match scanner::scan_folder(&folder, &settings.imported_models, &settings.models_dir) {
        Ok(report) => ok(serde_json::to_value(report).unwrap_or(Value::Null)),
        Err(error) => fail(400, error),
    }
}

fn import_models(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let folder_input = match body_text(&body, "folder") {
        Ok(folder) => folder,
        Err(error) => return fail(400, error),
    };
    let folder = match full_path(&folder_input, "folder") {
        Ok(folder) => folder,
        Err(error) => return fail(400, error),
    };
    let Some(items) = body.get("paths").and_then(Value::as_array) else {
        return fail(400, "Missing list of model files: paths");
    };
    let mut paths = Vec::new();
    for item in items {
        match item.as_str() {
            Some(path) => paths.push(PathBuf::from(path)),
            None => return fail(400, "Every path must be text."),
        }
    }
    if paths.is_empty() {
        return fail(400, "No model files selected.");
    }
    let mut added = Vec::new();
    let result = update_settings(state, |settings| {
        added = scanner::add_imported(settings, &folder, &paths)?;
        Ok(())
    });
    match result {
        Ok(()) => ok(json!({
            "ok": true,
            "added": added,
            "count": added.len(),
            "message": if added.is_empty() { "Those models were already added.".to_string() } else { format!("Added {} model{} to Jarvis.", added.len(), if added.len() == 1 { "" } else { "s" }) },
        })),
        Err(error) => fail(400, error),
    }
}

fn forget_model(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let raw = match body_text(&body, "path") {
        Ok(path) => path,
        Err(error) => return fail(400, error),
    };
    let target = scanner::clean_path(&PathBuf::from(&raw));
    let result = update_settings(state, |settings| {
        let before = settings.imported_models.len();
        settings.imported_models.retain(|model| {
            let stored = scanner::clean_path(&model.path);
            stored != target && !scanner::is_inside(&stored, &target) && stored != scanner::clean_path(Path::new(&raw))
        });
        if settings.imported_models.len() == before {
            return Err("That model is not in the imported list.".to_string());
        }
        Ok(())
    });
    match result {
        Ok(()) => ok(json!({ "ok": true })),
        Err(error) => fail(400, error),
    }
}

fn download_cancel(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let key = if let Some(key) = body.get("key").and_then(Value::as_str) {
        key.to_string()
    } else {
        let kind = match body.get("kind").and_then(Value::as_str) {
            Some("model") => crate::download::DownloadKind::Model,
            Some("speech") => crate::download::DownloadKind::Speech,
            Some("engine") | None => crate::download::DownloadKind::Engine,
            Some(other) => return fail(400, format!("Unknown download kind: {other}")),
        };
        let id = match body_text(&body, "id") {
            Ok(id) => id,
            Err(error) => return fail(400, error),
        };
        crate::download::DownloadManager::job_key(kind, &id)
    };
    match state.downloads.cancel(&key) {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(error) => fail(400, error),
    }
}

/// Returns the engineered name of the running engine that has `file` open as
/// its model, if any. Paths are compared after canonicalizing when possible.
fn loaded_model_engine(state: &AppState, file: &Path) -> Option<String> {
    let target = std::fs::canonicalize(file)
        .map(|path| scanner::clean_path(&path))
        .unwrap_or_else(|_| scanner::clean_path(file));
    for (id, engine) in state.engines.all() {
        let status = engine.status();
        if status.state != "running" {
            continue;
        }
        let Some(model) = status.model else { continue };
        let loaded = std::fs::canonicalize(Path::new(&model))
            .map(|path| scanner::clean_path(&path))
            .unwrap_or_else(|_| scanner::clean_path(Path::new(&model)));
        if loaded == target {
            return Some(
                catalog::engine(id)
                    .map(|choice| choice.name.to_string())
                    .unwrap_or_else(|| id.to_string()),
            );
        }
    }
    None
}

fn remove_model(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let raw = match body_text(&body, "path") {
        Ok(path) => path,
        Err(error) => return fail(400, error),
    };
    let path = PathBuf::from(&raw);
    let models_dir = state.models_dir();
    let models_clean = std::fs::canonicalize(&models_dir)
        .map(|path| scanner::clean_path(&path))
        .unwrap_or_else(|_| scanner::clean_path(&models_dir));
    let file_clean = std::fs::canonicalize(&path)
        .map(|path| scanner::clean_path(&path))
        .unwrap_or_else(|_| scanner::clean_path(&path));
    let engines = models_clean.join("engines");
    let downloads = models_clean.join("downloads");
    if !file_clean.starts_with(&models_clean)
        || file_clean.starts_with(&engines)
        || file_clean.starts_with(&downloads)
    {
        return fail(
            400,
            "Jarvis only removes model files inside its models folder. Use Forget for files in other folders.",
        );
    }
    if !file_clean
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"))
    {
        return fail(400, "Jarvis only removes .gguf model files.");
    }
    let metadata = match std::fs::metadata(&file_clean) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => return fail(400, format!("File not found: {}", file_clean.display())),
    };
    if let Some(engine_name) = loaded_model_engine(state, &file_clean) {
        return fail(
            400,
            format!("{} is using this model file. Stop {} before removing it.", engine_name, engine_name),
        );
    }
    let freed = metadata.len();
    if let Err(error) = std::fs::remove_file(&file_clean) {
        return fail(500, format!("Cannot remove {}: {error}", file_clean.display()));
    }
    let result = update_settings(state, |settings| {
        settings.imported_models.retain(|model| {
            let stored = scanner::clean_path(&model.path);
            stored != file_clean && !(stored == path && path == file_clean)
        });
        Ok(())
    });
    match result {
        Ok(()) => ok(json!({
            "ok": true,
            "freed_bytes": freed,
            "freed_text": human_bytes(freed),
        })),
        Err(error) => fail(500, error),
    }
}

fn engine_release(state: &AppState, engine_id: &str) -> ApiResponse {
    let Some(choice) = catalog::engine(engine_id) else {
        return fail(404, format!("Unknown engine: {engine_id}"));
    };
    let releases = match state.source.releases(choice.repo) {
        Ok(releases) => releases,
        Err(error) => return fail(502, error),
    };
    match release::resolve_engine_release(choice, &releases, &state.platform) {
        Ok(info) => {
            let storage_info = storage::storage_info(&state.models_dir());
            ok(json!({
                "release": info,
                "disk_free_bytes": storage_info.available_bytes,
                "disk_free_text": storage_info.available_text,
                "reserve_bytes": RESERVE_BYTES,
                "reserve_text": human_bytes(RESERVE_BYTES),
                "platform": state.platform.label(),
            }))
        }
        Err(error) => fail(502, error),
    }
}

fn engine_download(state: &AppState, engine_id: &str, body: &[u8]) -> ApiResponse {
    let Some(choice) = catalog::engine(engine_id) else {
        return fail(404, format!("Unknown engine: {engine_id}"));
    };
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let asset_name = match body_text(&body, "asset_name") {
        Ok(name) => name,
        Err(error) => return fail(400, error),
    };
    let releases = match state.source.releases(choice.repo) {
        Ok(releases) => releases,
        Err(error) => return fail(502, error),
    };
    let info = match release::resolve_engine_release(choice, &releases, &state.platform) {
        Ok(info) => info,
        Err(error) => return fail(502, error),
    };
    let Some(variant) = info.variants.iter().find(|variant| variant.asset_name == asset_name) else {
        return fail(
            400,
            format!(
                "The file {asset_name} is not part of the newest {} release for this PC. Reload the download window and try again.",
                choice.name
            ),
        );
    };
    if !variant.url.starts_with("https://github.com/") || !variant.url.contains("/releases/download/") {
        return fail(
            400,
            "Refusing to download a file that is not a GitHub release asset.",
        );
    }
    let request = DownloadRequest {
        engine_id: choice.id.to_string(),
        kind: crate::download::DownloadKind::Engine,
        tag: info.tag.clone(),
        asset_name: variant.asset_name.clone(),
        url: variant.url.clone(),
        size: variant.size,
        digest: variant.digest.clone(),
    };
    match state.downloads.start(request) {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(error) => fail(400, error),
    }
}

fn engine_remove(state: &AppState, engine_id: &str) -> ApiResponse {
    let Some(choice) = catalog::engine(engine_id) else {
        return fail(404, format!("Unknown engine: {engine_id}"));
    };
    let models_dir = state.models_dir();
    let root = catalog::engine_root(&models_dir, choice.id);
    if !root.is_dir() {
        return fail(
            400,
            format!(
                "{} is not in Jarvis's models folder ({}), so Jarvis cannot remove it. Use its own uninstaller if it is installed elsewhere.",
                choice.name,
                root.display()
            ),
        );
    }
    if let Some(job) = state.downloads.job(choice.id) {
        if job.active() {
            return fail(
                400,
                format!("{} is still downloading. Wait for it to finish.", choice.name),
            );
        }
    }
    if let Some(engine) = state.engines.engine(choice.id) {
        if engine.status().state == "running" {
            return fail(400, format!("Stop {} before removing it.", choice.name));
        }
    }
    match std::fs::remove_dir_all(&root) {
        Ok(()) => ok(json!({ "ok": true, "removed": root })),
        Err(error) => fail(500, format!("Cannot remove {}: {error}", root.display())),
    }
}

/// What Settings shows in the Listening card and what JARVIS will use now.
/// A missing, half-downloaded or damaged pick falls back to TinyASR in plain
/// words, so the app never goes deaf.
fn speech_snapshot(state: &AppState) -> Value {
    let settings = state.settings_snapshot();
    let models_dir = settings.models_dir.clone();
    let chosen = catalog::speech_model(&settings.speech_model);
    let chosen_ready = chosen.is_some_and(|choice| catalog::speech_model_ready(&models_dir, choice));
    // The host writes this file when its worker fails at runtime, so Settings
    // tells the same plain story as the log.
    let host_note = std::fs::read_to_string(models_dir.join("speech-fallback.txt"))
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());
    let (uses, message) = match chosen {
        None => (
            "tinyasr",
            Some(format!(
                "The saved speech model \"{}\" is not in the list. JARVIS listens with TinyASR until you pick another model.",
                settings.speech_model
            )),
        ),
        Some(choice) if choice.included => (choice.id, None),
        Some(choice) if chosen_ready => match host_note {
            Some(note) => ("tinyasr", Some(note)),
            None => (choice.id, None),
        },
        Some(choice) => match catalog::speech_model_problem(&models_dir, choice) {
            Some(problem) => (
                "tinyasr",
                Some(format!(
                    "{problem} JARVIS listens with TinyASR until then."
                )),
            ),
            None => (
                "tinyasr",
                Some(format!(
                    "{} is not downloaded yet. Download it to use it. JARVIS listens with TinyASR until then.",
                    choice.name
                )),
            ),
        },
    };
    let models: Vec<Value> = catalog::SPEECH_MODELS
        .iter()
        .map(|choice| {
            let ready = catalog::speech_model_ready(&models_dir, choice);
            let problem = catalog::speech_model_problem(&models_dir, choice);
            let path = catalog::speech_model_path(&models_dir, choice);
            let file_exists = path.as_ref().is_some_and(|path| path.is_file());
            let job = state.downloads.speech_job(choice.id);
            let mut value = serde_json::to_value(choice).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "size_text".to_string(),
                    json!(if choice.included {
                        "Included".to_string()
                    } else {
                        human_bytes(choice.size_bytes)
                    }),
                );
                object.insert("downloaded".to_string(), json!(ready));
                object.insert("selected".to_string(), json!(settings.speech_model == choice.id));
                object.insert("problem".to_string(), json!(problem));
                object.insert("path".to_string(), json!(path));
                object.insert(
                    "removable".to_string(),
                    json!(!choice.included && file_exists && !job.as_ref().is_some_and(|job| job.active())),
                );
                object.insert(
                    "download_job".to_string(),
                    job.map(|job| serde_json::to_value(job).unwrap_or(Value::Null))
                        .unwrap_or(Value::Null),
                );
            }
            value
        })
        .collect();
    let uses_name = catalog::speech_model(uses).map(|choice| choice.name).unwrap_or("TinyASR");
    json!({
        "model": settings.speech_model,
        "uses": uses,
        "uses_name": uses_name,
        "fallback": uses != settings.speech_model.as_str() || message.is_some(),
        "message": message,
        "models": models,
        "vad": catalog::SILERO_VAD,
        "folder": models_dir.join("speech"),
    })
}

fn set_speech(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let model_id = match body_text(&body, "model") {
        Ok(id) => id,
        Err(error) => return fail(400, error),
    };
    let Some(choice) = catalog::speech_model(&model_id) else {
        return fail(400, format!("Unknown speech model: {model_id}"));
    };
    let result = update_settings(state, |settings| {
        settings.speech_model = choice.id.to_string();
        Ok(())
    });
    if let Err(error) = result {
        return fail(400, error);
    }
    let _ = std::fs::remove_file(state.models_dir().join("speech-fallback.txt"));
    let speech = speech_snapshot(state);
    let message = if let Some(note) = speech.get("message").and_then(Value::as_str) {
        format!("Saved {}. {note}", choice.name)
    } else if choice.included {
        format!("Saved {}. JARVIS listens with {} after the next start.", choice.name, choice.name)
    } else {
        format!("Saved {}. JARVIS uses it from the next start.", choice.name)
    };
    ok(json!({
        "ok": true,
        "speech_model": choice.id,
        "speech": speech,
        "message": message,
    }))
}

fn speech_download(state: &AppState, model_id: &str) -> ApiResponse {
    let Some(choice) = catalog::speech_model(model_id) else {
        return fail(404, format!("Unknown speech model: {model_id}"));
    };
    let request = match DownloadRequest::for_speech_model(choice.id) {
        Ok(request) => request,
        Err(error) => return fail(400, error),
    };
    match state.downloads.start(request) {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(error) => fail(400, error),
    }
}

fn speech_remove(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let model_id = match body_text(&body, "model") {
        Ok(id) => id,
        Err(error) => return fail(400, error),
    };
    let Some(choice) = catalog::speech_model(&model_id) else {
        return fail(404, format!("Unknown speech model: {model_id}"));
    };
    if choice.included {
        return fail(
            400,
            format!("{} comes with JARVIS and has no separate file in the models folder.", choice.name),
        );
    }
    if let Some(job) = state.downloads.speech_job(choice.id) {
        if job.active() {
            return fail(
                400,
                format!("{} is still downloading. Wait for it to finish or cancel the download first.", choice.name),
            );
        }
    }
    let models_dir = state.models_dir();
    let Some(path) = catalog::speech_model_path(&models_dir, choice) else {
        return fail(400, format!("{} has no file to remove.", choice.name));
    };
    let freed = match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => meta.len(),
        _ => return fail(400, format!("{} is not downloaded.", choice.name)),
    };
    if let Err(error) = std::fs::remove_file(&path) {
        return fail(500, format!("Cannot remove {}: {error}", path.display()));
    }
    let _ = std::fs::remove_file(models_dir.join("speech-fallback.txt"));
    let speech = speech_snapshot(state);
    let message = if let Some(note) = speech.get("message").and_then(Value::as_str) {
        format!("Removed {}. {note}", choice.name)
    } else {
        format!("Removed {}. Freed {}.", choice.name, human_bytes(freed))
    };
    ok(json!({
        "ok": true,
        "freed_bytes": freed,
        "freed_text": human_bytes(freed),
        "speech": speech,
        "message": message,
    }))
}

fn snapshot(state: &AppState) -> Value {
    let settings = state.settings_snapshot();
    let models_dir = settings.models_dir.clone();
    let folder_report = scanner::scan_models_folder(&models_dir, &settings.imported_models, &models_dir);
    let (folder_findings, folder_note): (Vec<scanner::ScanFinding>, String) = match &folder_report {
        Ok(report) => (report.findings.clone(), report.note.clone()),
        Err(error) => (Vec::new(), error.clone()),
    };

    let detected_vram = state.monitor.vram_total_bytes();
    let models: Vec<Value> = catalog::MODELS
        .iter()
        .map(|choice| {
            let default_quant = choice.default_quant();
            let main_quant = if settings.main_brain == choice.id {
                choice.quant(&settings.main_quant).unwrap_or(default_quant)
            } else {
                default_quant
            };
            let detected = catalog::detect_quant(&settings, main_quant, &folder_findings)
                .or_else(|| catalog::detect_model(&settings, choice, &folder_findings));
            let repo = choice.source_url.trim_start_matches("https://huggingface.co/");
            let vram_pick = catalog::recommend_quant(choice.quants, detected_vram);
            let quants: Vec<Value> = choice
                .quants
                .iter()
                .enumerate()
                .map(|(index, quant)| {
                    let mut value = serde_json::to_value(quant).unwrap_or(Value::Null);
                    if let Some(object) = value.as_object_mut() {
                        object.insert("size_text".to_string(), json!(human_bytes(quant.size_bytes)));
                        object.insert("repo".to_string(), json!(repo));
                        object.insert("selected".to_string(), json!(quant.quant == main_quant.quant));
                        let picked = vram_pick.as_ref().is_some_and(|(best, _)| *best == index);
                        object.insert("vram_recommended".to_string(), json!(picked));
                        object.insert(
                            "vram_reason".to_string(),
                            json!(vram_pick
                                .as_ref()
                                .filter(|(best, _)| *best == index)
                                .map(|(_, reason)| reason.clone())),
                        );
                        object.insert(
                            "downloaded".to_string(),
                            json!(catalog::detect_quant(&settings, quant, &folder_findings).is_some()),
                        );
                    }
                    value
                })
                .collect();
            let mut value = serde_json::to_value(choice).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.insert("quants".to_string(), json!(quants));
                // Top-level defaults keep the Brain and Model checker cards
                // simple; the quant step reads the full `quants` list above.
                object.insert("quant".to_string(), json!(default_quant.quant));
                object.insert("size_bytes".to_string(), json!(default_quant.size_bytes));
                object.insert("size_text".to_string(), json!(human_bytes(default_quant.size_bytes)));
                object.insert("ram_gb".to_string(), json!(default_quant.ram_gb));
                object.insert("vram_gb".to_string(), json!(default_quant.vram_gb));
                object.insert("default_quant".to_string(), json!(default_quant.quant));
                object.insert("selected_quant".to_string(), json!(main_quant.quant));
                object.insert(
                    "vram_recommended_quant".to_string(),
                    json!(vram_pick.as_ref().map(|(index, _)| choice.quants[*index].quant)),
                );
                object.insert(
                    "vram_reason".to_string(),
                    json!(vram_pick.as_ref().map(|(_, reason)| reason.clone())),
                );
                object.insert(
                    "download".to_string(),
                    json!({
                        "repo": repo,
                        "file": default_quant.file,
                        "url": default_quant.url,
                        "size_bytes": default_quant.size_bytes,
                        "sha256": default_quant.sha256,
                    }),
                );
                object.insert(
                    "detected".to_string(),
                    match detected {
                        Some((path, imported, size)) => json!({
                            "in_models_folder": scanner::is_inside(Path::new(&path), &models_dir),
                            "path": path,
                            "name": Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                            "imported": imported,
                            "size_bytes": size,
                            "size_text": human_bytes(size),
                        }),
                        None => Value::Null,
                    },
                );
                let selected = if settings.main_brain == choice.id {
                    "main"
                } else if settings.bigger_brain == choice.id {
                    "bigger"
                } else {
                    ""
                };
                object.insert("selected".to_string(), json!(selected));
                object.insert(
                    "download_job".to_string(),
                    state
                        .downloads
                        .model_job(choice.id)
                        .map(|job| serde_json::to_value(job).unwrap_or(Value::Null))
                        .unwrap_or(Value::Null),
                );
            }
            value
        })
        .collect();

    let engines: Vec<Value> = catalog::ENGINES
        .iter()
        .map(|choice| {
            let extra = if choice.id == "llama.cpp" {
                settings.llama_server_path.as_deref()
            } else {
                None
            };
            let installed = catalog::find_installed(choice, &models_dir, extra);
            let job = state.downloads.job(choice.id);
            let mut value = serde_json::to_value(choice).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "installed".to_string(),
                    match installed {
                        Some(found) => json!({
                            "path": found.path,
                            "version": found.version,
                            "in_models_folder": found.in_models_folder,
                        }),
                        None => Value::Null,
                    },
                );
                object.insert(
                    "download".to_string(),
                    job.map(|job| serde_json::to_value(job).unwrap_or(Value::Null))
                        .unwrap_or(Value::Null),
                );
                object.insert("can_manage_start".to_string(), json!(choice.managed_headless));
                object.insert("start_supported".to_string(), json!(choice.managed_headless));
                let process = state
                    .engines
                    .engine(choice.id)
                    .map(|engine| engine.status())
                    .map(|status| serde_json::to_value(status).unwrap_or(Value::Null))
                    .unwrap_or(Value::Null);
                object.insert("process".to_string(), process);
            }
            value
        })
        .collect();

    let imported: Vec<Value> = settings
        .imported_models
        .iter()
        .map(|model| {
            let mut value = serde_json::to_value(model).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.insert(
                    "size_text".to_string(),
                    json!(human_bytes(model.size_bytes)),
                );
                object.insert(
                    "in_models_folder".to_string(),
                    json!(scanner::is_inside(&model.path, &models_dir)),
                );
                object.insert(
                    "exists".to_string(),
                    json!(Path::new(&model.path).is_file()),
                );
            }
            value
        })
        .collect();

    let storage = storage::storage_info(&models_dir);
    let engine_status = state.engines.llama().status();
    let legacy_keys: Vec<&String> = settings.legacy_lyfeos.keys().collect();

    json!({
        "platform": {
            "label": state.platform.label(),
            "os": state.platform.os,
            "arch": state.platform.arch,
        },
        "paths": {
            "settings_file": state.paths.config_file,
            "models_dir": models_dir,
            "api_key_file": state.paths.api_key_file,
            "engine_log": state.paths.engine_log,
            "legacy_lyfeos": state.paths.legacy_lyfeos,
        },
        "load_status": state.load_status,
        "setup": {
            "completed": settings.setup.completed,
            // Not only on the first run: a server in the background, or the
            // host, can make the file before anyone sees a window.
            "needed": !settings.setup.completed,
        },
        "echo": {
            "enabled": settings.echo.enabled,
            "brain_id": settings.main_brain,
            "brain": catalog::model(&settings.main_brain).map(|choice| choice.name).unwrap_or(""),
            "engine_url": format!("http://127.0.0.1:{}", settings.engine.port),
        },
        "brains": {
            "main": settings.main_brain,
            "bigger": settings.bigger_brain,
            "main_quant": settings.main_quant
        },
        "active_engine": settings.active_engine,
        "speech_model": settings.speech_model,
        "speech": speech_snapshot(state),
        "watchdog": settings.watchdog,
        "quiet_hours": settings.quiet_hours,
        "vram_total_bytes": detected_vram,
        "pet": settings.pet,
        "pets": crate::pet::list(),
        "models": models,
        "engines": engines,
        "downloads": state.downloads.jobs(),
        "models_folder": {
            "path": models_dir,
            "exists": models_dir.is_dir(),
            "scanned_files": folder_report.as_ref().map(|report| report.scanned_files).unwrap_or(0),
            "note": folder_note,
            "findings": folder_findings,
        },
        "imported_models": imported,
        "storage": storage,
        "engine": engine_status,
        "settings": {
            "engine": settings.engine,
            "strata": settings.strata,
            "magnitude": settings.magnitude,
            "monitor": settings.monitor,
            "echo": settings.echo,
            "watchdog": settings.watchdog,
            "quiet_hours": settings.quiet_hours,
            "setup": settings.setup,
            "startup": settings.startup,
            "pet": settings.pet,
            "main_quant": settings.main_quant,
            "active_engine": settings.active_engine,
            "llama_server_path": settings.llama_server_path,
            "imported_count": settings.imported_models.len(),
            "legacy_keys": legacy_keys,
        },
        "startup": startup_snapshot(state),
        "about": about_snapshot(state),
        "reserve_bytes": RESERVE_BYTES,
        "reserve_text": human_bytes(RESERVE_BYTES),
    })
}

fn startup_snapshot(state: &AppState) -> Value {
    let settings = state.settings_snapshot();
    json!({
        "enabled": settings.startup.enabled,
        "entry": state.autostart.entry_label(),
    })
}

fn set_startup(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let Some(enabled) = body.get("enabled").and_then(Value::as_bool) else {
        return fail(400, "enabled must be true or false.");
    };
    let previous = state.settings_snapshot().startup.enabled;
    // Save first. If the settings file is read-only, the Start-up entry is not
    // touched at all.
    if let Err(error) = update_settings(state, |settings| {
        settings.startup.enabled = enabled;
        Ok(())
    }) {
        return fail(500, error);
    }
    if let Err(error) = state.autostart.apply(enabled) {
        // Roll the saved value back so the switch matches the real entry.
        let message = match update_settings(state, |settings| {
            settings.startup.enabled = previous;
            Ok(())
        }) {
            Ok(()) => format!("Could not update the Start-up entry: {error}"),
            Err(rollback) => format!(
                "Could not update the Start-up entry: {error}. The saved switch could not be put back: {rollback}"
            ),
        };
        return fail(500, message);
    }
    let message = if enabled {
        "Jarvis will start when you sign in."
    } else {
        "Jarvis will no longer start when you sign in."
    };
    ok(json!({
        "ok": true,
        "startup": startup_snapshot(state),
        "message": message,
    }))
}

fn focus_window(state: &AppState) -> ApiResponse {
    let handler = state.focus_handler.lock().unwrap();
    match handler.as_ref() {
        Some(handler) => {
            handler();
            ok(json!({ "ok": true, "window": true }))
        }
        None => ok(json!({ "ok": true, "window": false })),
    }
}

fn check_updates(state: &AppState) -> ApiResponse {
    match update::check_update(state.updates.as_ref(), env!("CARGO_PKG_VERSION")) {
        Ok(info) => ok(json!(info)),
        Err(error) => fail(502, error),
    }
}

fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string())
}

fn about_snapshot(state: &AppState) -> Value {
    let settings = state.settings_snapshot();
    let mut running_engines: Vec<String> = Vec::new();
    let mut loaded_model: Option<String> = None;
    for (id, engine) in state.engines.all() {
        let status = engine.status();
        if status.state != "running" {
            continue;
        }
        running_engines.push(
            catalog::engine(id)
                .map(|choice| choice.name.to_string())
                .unwrap_or_else(|| id.to_string()),
        );
        if loaded_model.is_none() {
            if let Some(model) = status.model {
                loaded_model = Some(file_name_of(&model));
            }
        }
    }
    let main_brain = catalog::model(&settings.main_brain)
        .map(|choice| choice.name.to_string())
        .unwrap_or_else(|| settings.main_brain.clone());
    let (engine, model) = if running_engines.is_empty() {
        (
            "llama.cpp (stopped)".to_string(),
            format!("{main_brain} (not loaded)"),
        )
    } else {
        (
            running_engines.join(", "),
            loaded_model.unwrap_or_else(|| "No model reported".to_string()),
        )
    };
    let commit = env!("JARVIS_COMMIT");
    let release = env!("JARVIS_RELEASE");
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "release": release,
        "commit": commit,
        "engine": engine,
        "model": model,
        "settings_file": state.paths.config_file,
        "models_dir": settings.models_dir,
        "startup_entry": state.autostart.entry_label(),
        "repo_url": format!("https://github.com/{}", update::REPO),
        "releases_url": update::RELEASES_URL,
    })
}

fn engine_start(state: &AppState, engine_id: &str) -> ApiResponse {
    match engine_id {
        "llama.cpp" => engine_start_llama(state),
        "strata" => engine_start_strata(state),
        "magnitude" => engine_start_magnitude(state),
        "unsloth-studio" => fail(
            400,
            "Unsloth Studio is store-only and is never started by Jarvis.",
        ),
        other => match catalog::engine(other) {
            Some(choice) => fail(
                400,
                format!("{} cannot be started by Jarvis.", choice.name),
            ),
            None => fail(404, format!("Unknown engine: {other}")),
        },
    }
}

/// Finds the model file for the main brain and checks a known catalog file's
/// exact size. Returns a plain error that names a missing, cut-off or damaged
/// file instead of starting llama.cpp on a file it cannot load.
fn resolve_llama_model(settings: &JarvisSettings, models_dir: &Path) -> Result<PathBuf, String> {
    if let Some(explicit) = &settings.engine.model_path {
        if explicit.is_file() {
            return Ok(explicit.clone());
        }
        return Err(format!(
            "The configured engine model was not found: {}",
            explicit.display()
        ));
    }
    let Some((choice, quant)) = catalog::resolve_quant(&settings.main_brain, &settings.main_quant)
    else {
        return Err(format!("Unknown main brain: {}", settings.main_brain));
    };
    let report = scanner::scan_models_folder(models_dir, &settings.imported_models, models_dir);
    let findings = report.map(|report| report.findings).unwrap_or_default();
    let found = catalog::detect_quant(settings, quant, &findings)
        .or_else(|| catalog::detect_model(settings, choice, &findings));
    match found {
        Some((path, _, recorded_size)) => {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if let Some((expected_name, expected)) = catalog::catalog_file_size(name) {
                let actual = std::fs::metadata(&path)
                    .map(|meta| meta.len())
                    .unwrap_or(recorded_size);
                if actual != expected {
                    return Err(format!(
                        "{}: Wrong file size. Expected {} ({} bytes), found {} ({} bytes). The file is incomplete or damaged. Download the model again, or remove the bad file from the models folder.",
                        expected_name,
                        human_bytes(expected),
                        expected,
                        human_bytes(actual),
                        actual
                    ));
                }
            }
            Ok(path)
        }
        None => {
            if let Some(problem) = catalog::model_problem(settings, choice, &findings) {
                return Err(format!(
                    "{problem} Download the model again, or remove the bad file from the models folder."
                ));
            }
            Err(format!(
                "No model file for {} ({}) was found in {}. Add it to the models folder or import it in the Model checker.",
                settings.main_brain,
                choice.name,
                models_dir.display()
            ))
        }
    }
}

fn llama_binary(settings: &JarvisSettings) -> Result<PathBuf, String> {
    let Some(llama) = catalog::engine("llama.cpp") else {
        return Err("llama.cpp is missing from the engine catalogue.".to_string());
    };
    settings
        .llama_server_path
        .clone()
        .filter(|path| path.is_file())
        .or_else(|| {
            catalog::find_installed(llama, &settings.models_dir, None).map(|found| found.path)
        })
        .ok_or_else(|| {
            "llama.cpp is not installed. Open the Engines section and download it first."
                .to_string()
        })
}

/// Puts the bigger brain beside the main one, on the next port. It takes no
/// graphics memory until Gemma is called or Echo has a long job.
fn start_bigger_engine(state: &AppState) {
    let settings = state.settings_snapshot();
    let Some((name, model)) = settings.bigger_on_llama() else {
        return;
    };
    let Ok(binary) = llama_binary(&settings) else {
        return;
    };
    let mut request = StartRequest::new(
        binary,
        model,
        state.paths.api_key_file.clone(),
        settings.bigger_port(),
        settings.engine.context_tokens.max(8192),
        settings.engine.threads,
        settings.engine.gpu_device.clone(),
    );
    request.kv_cache_type = settings.engine.kv_cache_type.clone();
    request.gpu_layers = settings.engine.gpu_layers;
    request.on_demand = Some((
        name,
        state.paths.api_key_file.with_file_name("bigger-brain.ini"),
    ));
    if let Err(error) = state.engines.bigger().start(request) {
        eprintln!("jarvis-settings: the bigger brain did not start: {error}");
    }
}

fn start_llama_engine(state: &AppState) -> Result<EngineStatus, String> {
    // Hold the settings lock from snapshot through spawn, so a settings save
    // cannot land between reading the port/model and starting the engine.
    let settings_guard = state.settings.lock().unwrap();
    let settings = settings_guard.clone();
    let models_dir = settings.models_dir.clone();
    let binary = llama_binary(&settings)?;
    let model = resolve_llama_model(&settings, &models_dir)?;
    let mut request = StartRequest::new(
        binary,
        model,
        state.paths.api_key_file.clone(),
        settings.engine.port,
        settings.engine.context_tokens,
        settings.engine.threads,
        settings.engine.gpu_device.clone(),
    );
    request.kv_cache_type = settings.engine.kv_cache_type.clone();
    request.gpu_layers = settings.engine.gpu_layers;
    #[cfg(test)]
    {
        let mut pause = state.start_pause.lock().unwrap().take();
        if let Some(pause) = pause.as_mut() {
            let _ = pause.entered.send(());
            let _ = pause.release.recv_timeout(Duration::from_secs(5));
        }
    }
    let engine = state.engines.llama();
    let result = engine.start(request);
    drop(settings_guard);
    result?;
    start_bigger_engine(state);
    Ok(engine.status())
}

fn engine_start_llama(state: &AppState) -> ApiResponse {
    match start_llama_engine(state) {
        Ok(status) => ok(json!({ "ok": true, "engine_id": "llama.cpp", "engine": status })),
        Err(error) => fail(400, error),
    }
}

fn engine_start_strata(state: &AppState) -> ApiResponse {
    let settings_guard = state.settings.lock().unwrap();
    let settings = settings_guard.clone();
    let Some(choice) = catalog::engine("strata") else {
        return fail(500, "Strata is missing from the engine catalogue.");
    };
    let Some(found) = catalog::find_installed(choice, &settings.models_dir, None) else {
        return fail(
            400,
            "Strata is not installed. Open the Engines section and download it first.",
        );
    };
    let profile = match &settings.strata.profile {
        Some(path) if path.is_file() => path.clone(),
        Some(path) => {
            return fail(
                400,
                format!(
                    "The Strata run config was not found: {}. Set a new profile path in Monitor settings, or clear it to find the newest strata-*.json automatically.",
                    path.display()
                ),
            )
        }
        None => match find_strata_profile() {
            Some(path) => path,
            None => {
                let dirs: Vec<String> = strata_install_dirs()
                    .iter()
                    .map(|dir| dir.display().to_string())
                    .collect();
                return fail(
                    400,
                    format!(
                        "No Strata run config (strata-*.json) was found in {}. Open Strata once and load a model so it writes one, or set the profile path in Monitor settings.",
                        dirs.join(", ")
                    ),
                );
            }
        },
    };
    let request = LaunchRequest::strata_with_engine(
        found.path,
        &profile,
        settings.strata.port,
        settings.strata.engine.clone(),
    );
    let engine = state.engines.strata();
    let result = engine.start_launch(request);
    drop(settings_guard);
    match result {
        Ok(()) => ok(json!({ "ok": true, "engine_id": "strata", "engine": engine.status() })),
        Err(error) => fail(400, error),
    }
}

fn engine_start_magnitude(state: &AppState) -> ApiResponse {
    let settings_guard = state.settings.lock().unwrap();
    let settings = settings_guard.clone();
    let Some(choice) = catalog::engine("magnitude") else {
        return fail(500, "Magnitude is missing from the engine catalogue.");
    };
    let Some(found) = catalog::find_installed(choice, &settings.models_dir, None) else {
        return fail(
            400,
            "Magnitude is not installed. Open the Engines section and download it first.",
        );
    };
    let request = LaunchRequest::magnitude(found.path, settings.magnitude.port);
    let engine = state.engines.magnitude();
    let result = engine.start_launch(request);
    drop(settings_guard);
    match result {
        Ok(()) => ok(json!({ "ok": true, "engine_id": "magnitude", "engine": engine.status() })),
        Err(error) => fail(400, error),
    }
}

fn engine_stop(state: &AppState, engine_id: &str) -> ApiResponse {
    let Some(choice) = catalog::engine(engine_id) else {
        return fail(404, format!("Unknown engine: {engine_id}"));
    };
    if !choice.managed_headless {
        return fail(
            400,
            format!("{} is store-only and is never started by Jarvis.", choice.name),
        );
    }
    let Some(engine) = state.engines.engine(engine_id) else {
        return fail(400, format!("{} cannot be started by Jarvis.", choice.name));
    };
    if engine_id == "llama.cpp" {
        if let Err(error) = state.engines.bigger().stop() {
            return fail(500, error);
        }
    }
    match engine.stop() {
        Ok(()) => ok(json!({
            "ok": true,
            "engine_id": engine_id,
            "engine": engine.status(),
        })),
        Err(error) => fail(500, error),
    }
}

fn strata_install_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = std::env::var_os("STRATA_INSTALL_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("STRATA_DATA_DIR") {
        dirs.push(PathBuf::from(dir).join("install"));
    }
    if let Some(home) = home_dir() {
        dirs.push(home.join(".local/share/strata/install"));
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local).join("strata/strata/install"));
    }
    dirs
}

/// The newest Strata run config (`strata-*.json`) from Strata's install folder.
fn find_strata_profile() -> Option<PathBuf> {
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for dir in strata_install_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !path.is_file() || !name.starts_with("strata-") || !name.ends_with(".json") {
                continue;
            }
            if let Ok(modified) = entry.metadata().and_then(|meta| meta.modified()) {
                candidates.push((modified, path));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, path)| path)
}

fn engine_settings(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let Some(port) = body.get("port").and_then(Value::as_u64) else {
        return fail(400, "port must be a number between 1 and 65535.");
    };
    if !(1..=65535).contains(&port) {
        return fail(400, "port must be between 1 and 65535.");
    }
    let Some(context) = body.get("context_tokens").and_then(Value::as_u64) else {
        return fail(400, "context_tokens must be a number between 256 and 32768.");
    };
    if !(256..=32_768).contains(&context) {
        return fail(400, "context_tokens must be between 256 and 32768.");
    }
    let threads = match body.get("threads") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_u64() {
            Some(threads) if (1..=256).contains(&threads) => Some(threads as usize),
            _ => return fail(400, "threads must be empty or a number between 1 and 256."),
        },
    };
    let gpu_device = match body.get("gpu_device") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.trim().is_empty() => None,
        Some(Value::String(text)) => {
            let trimmed = text.trim().to_string();
            if !trimmed.chars().all(|ch| ch.is_ascii_alphanumeric()) {
                return fail(
                    400,
                    "gpu_device must be one name from llama-server --list-devices, such as Vulkan0.",
                );
            }
            Some(trimmed)
        }
        _ => return fail(400, "gpu_device must be empty or text."),
    };
    // New engine options are optional in the request so older settings saves
    // keep working; when present they must be valid and are saved.
    let kv_cache_type = match body.get("kv_cache_type") {
        None => None,
        Some(Value::String(text)) => {
            let value = text.trim().to_ascii_lowercase();
            if !crate::settings::valid_kv_cache_type(&value) {
                return fail(400, "kv_cache_type must be f16, q8_0 or q4_0.");
            }
            Some(value)
        }
        Some(_) => return fail(400, "kv_cache_type must be f16, q8_0 or q4_0."),
    };
    let gpu_layers: Option<Option<u32>> = match body.get("gpu_layers") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(text)) if text.trim().is_empty() => Some(None),
        Some(value) => match value.as_u64() {
            Some(layers) if layers <= 999 => Some(Some(layers as u32)),
            _ => return fail(400, "gpu_layers must be empty (Auto) or a number between 0 (CPU) and 999."),
        },
    };
    let result = update_settings(state, |settings| {
        settings.engine.port = port as u16;
        settings.engine.context_tokens = context as u32;
        settings.engine.threads = threads;
        settings.engine.gpu_device = gpu_device.clone();
        if let Some(kv) = &kv_cache_type {
            settings.engine.kv_cache_type = kv.clone();
        }
        if let Some(layers) = gpu_layers {
            settings.engine.gpu_layers = layers;
        }
        Ok(())
    });
    match result {
        Ok(()) => ok(json!({
            "ok": true,
            "engine_settings": state.settings_snapshot().engine,
            "message": if state.engines.llama().status().state == "running" {
                "Engine settings saved. Stop and start the engine to use them."
            } else {
                "Engine settings saved. They apply the next time the engine starts."
            },
        })),
        Err(error) => fail(500, error),
    }
}

fn monitored_engines(state: &AppState, settings: &JarvisSettings) -> Vec<MonitoredEngine> {
    state
        .engines
        .all()
        .iter()
        .map(|(id, engine)| {
            let status = engine.status();
            let name = catalog::engine(id)
                .map(|choice| choice.name.to_string())
                .unwrap_or_else(|| id.to_string());
            let default_endpoint = match *id {
                "llama.cpp" => format!("http://127.0.0.1:{}/v1", settings.engine.port),
                "strata" => format!("http://127.0.0.1:{}/v1", settings.strata.port),
                "magnitude" => format!("http://127.0.0.1:{}/inference/v1", settings.magnitude.port),
                _ => String::new(),
            };
            MonitoredEngine {
                id: id.to_string(),
                name,
                running: status.state == "running",
                pid: status.pid,
                endpoint: status
                    .endpoint
                    .clone()
                    .or_else(|| (!default_endpoint.is_empty()).then_some(default_endpoint)),
                api_key_file: matches!(*id, "llama.cpp" | "Bigger brain").then(|| state.paths.api_key_file.clone()),
                log_file: (!status.log_file.is_empty()).then(|| PathBuf::from(&status.log_file)),
            }
        })
        .collect()
}

/// Stops every running managed engine so its model memory is free for games.
fn monitor_unload(state: &AppState) -> ApiResponse {
    let stopped = match state.stop_running_engines() {
        Ok(stopped) => stopped,
        Err(error) => return fail(500, error),
    };
    let message = if stopped.is_empty() {
        "No engine was running.".to_string()
    } else {
        format!("Unloaded {}. Memory is free for games.", stopped.join(", "))
    };
    ok(json!({ "ok": true, "unloaded": stopped, "message": message }))
}

fn monitor_snapshot(state: &AppState) -> Value {
    let settings = state.settings_snapshot();
    let mut engines = monitored_engines(state, &settings);
    let mut snapshot = state.monitor.snapshot(&engines, &settings.monitor);
    // An engine can exit while its HTTP probe is running. Refresh the engine
    // state after probing so a dead process is never shown as still running.
    let any_exited = |before: &[crate::monitor::MonitoredEngine], after: &[crate::monitor::MonitoredEngine]| {
        before
            .iter()
            .zip(after)
            .any(|(old, new)| old.running && !new.running)
    };
    let mut refreshed = monitored_engines(state, &settings);
    let mut exited = any_exited(&engines, &refreshed);
    if !exited && snapshot.context.note.contains("did not answer") {
        // A dying engine can close its socket just before the OS reports the
        // process exit. Give it a short moment to settle, then check again.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(150);
        while std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let next = monitored_engines(state, &settings);
            if any_exited(&engines, &next) {
                refreshed = next;
                exited = true;
                break;
            }
            refreshed = next;
        }
    }
    if exited {
        engines = refreshed;
        snapshot = state.monitor.snapshot(&engines, &settings.monitor);
    }
    json!(snapshot)
}

fn monitor_settings(state: &AppState, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let read_mark = |key: &str| -> Result<u8, String> {
        let value = body.get(key).and_then(Value::as_u64).ok_or_else(|| {
            format!("{key} must be a number between 1 and 100 percent.")
        })?;
        if !(1..=100).contains(&value) {
            return Err(format!("{key} must be between 1 and 100 percent."));
        }
        Ok(value as u8)
    };
    let vram_warn_percent = match read_mark("vram_warn_percent") {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let context_warn_percent = match read_mark("context_warn_percent") {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let config = MonitorConfig {
        vram_warn_percent,
        context_warn_percent,
    };
    if let Err(error) = config.validate() {
        return fail(400, error);
    }
    match update_settings(state, |settings| {
        settings.monitor = config.clone();
        Ok(())
    }) {
        Ok(()) => ok(json!({
            "ok": true,
            "monitor": state.settings_snapshot().monitor,
            "message": "Warning marks saved.",
        })),
        Err(error) => fail(500, error),
    }
}

fn profile_path(input: &str) -> Result<PathBuf, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("Enter a Strata run config path in profile.".to_string());
    }
    let expanded = if text == "~" {
        home_dir().ok_or_else(|| "Cannot find your home folder.".to_string())?
    } else if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
        home_dir()
            .ok_or_else(|| "Cannot find your home folder.".to_string())?
            .join(rest)
    } else {
        PathBuf::from(text)
    };
    if !expanded.is_absolute() {
        return Err(format!(
            "Use a full file path (or ~ for your home folder): {text}"
        ));
    }
    Ok(expanded)
}

fn engine_config(state: &AppState, engine_id: &str, body: &[u8]) -> ApiResponse {
    let Some(choice) = catalog::engine(engine_id) else {
        return fail(404, format!("Unknown engine: {engine_id}"));
    };
    if !choice.managed_headless {
        return fail(
            400,
            format!("{} is store-only; it has no Jarvis start settings.", choice.name),
        );
    }
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let Some(port) = body.get("port").and_then(Value::as_u64) else {
        return fail(400, "port must be a number between 1 and 65535.");
    };
    if !(1..=65535).contains(&port) {
        return fail(400, "port must be between 1 and 65535.");
    }
    let message = |state: &AppState| {
        let running = state
            .engines
            .engine(engine_id)
            .is_some_and(|engine| engine.status().state == "running");
        if running {
            format!("{} settings saved. Stop and start it to use them.", choice.name)
        } else {
            format!("{} settings saved. They apply the next time it starts.", choice.name)
        }
    };
    match engine_id {
        "strata" => {
            // Fields left out of the request keep their saved value; null or an
            // empty string clears them. The settings form does not send `engine`,
            // so saving the port must not silently drop a chosen mock engine.
            let profile: Option<Option<PathBuf>> = match body.get("profile") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(Value::String(text)) if text.trim().is_empty() => Some(None),
                Some(Value::String(text)) => {
                    let path = match profile_path(text) {
                        Ok(path) => path,
                        Err(error) => return fail(400, error),
                    };
                    if !path.is_file() {
                        return fail(
                            400,
                            format!("Strata run config not found: {}", path.display()),
                        );
                    }
                    Some(Some(path))
                }
                _ => return fail(400, "profile must be empty or a full file path."),
            };
            let engine: Option<Option<String>> = match body.get("engine") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(Value::String(text)) if text.trim().is_empty() || text == "strata" => Some(None),
                Some(Value::String(text)) if text == "mock" => Some(Some("mock".to_string())),
                Some(Value::String(text)) => {
                    return fail(
                        400,
                        format!("Strata engine must be empty, \"strata\" or \"mock\", not {text:?}."),
                    )
                }
                _ => return fail(400, "Strata engine must be empty, \"strata\" or \"mock\"."),
            };
            let result = update_settings(state, |settings| {
                settings.strata.port = port as u16;
                if let Some(profile) = &profile {
                    settings.strata.profile = profile.clone();
                }
                if let Some(engine) = &engine {
                    settings.strata.engine = engine.clone();
                }
                Ok(())
            });
            match result {
                Ok(()) => ok(json!({
                    "ok": true,
                    "engine_id": "strata",
                    "engine_settings": state.settings_snapshot().strata,
                    "message": message(state),
                })),
                Err(error) => fail(500, error),
            }
        }
        "magnitude" => {
            let result = update_settings(state, |settings| {
                settings.magnitude.port = port as u16;
                Ok(())
            });
            match result {
                Ok(()) => ok(json!({
                    "ok": true,
                    "engine_id": "magnitude",
                    "engine_settings": state.settings_snapshot().magnitude,
                    "message": message(state),
                })),
                Err(error) => fail(500, error),
            }
        }
        other => fail(404, format!("Unknown managed engine: {other}")),
    }
}

fn model_download(state: &AppState, model_id: &str, body: &[u8]) -> ApiResponse {
    let body = match body_json(body) {
        Ok(value) => value,
        Err(error) => return fail(400, error),
    };
    let quant = match body.get("quant") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.trim().is_empty() => None,
        Some(Value::String(text)) => Some(text.trim().to_string()),
        _ => return fail(400, "quant must be text such as Q8_0."),
    };
    let request = match DownloadRequest::for_model_quant(model_id, quant.as_deref()) {
        Ok(request) => request,
        Err(error) => {
            let status = if catalog::model(model_id).is_some() { 400 } else { 404 };
            return fail(status, error);
        }
    };
    let models_dir = state.models_dir();
    let target = models_dir.join(catalog::safe_component(&request.asset_name));
    if let Some(engine_name) = loaded_model_engine(state, &target) {
        return fail(
            400,
            format!(
                "{} is using {}. Stop {} before downloading it again.",
                engine_name,
                target.display(),
                engine_name
            ),
        );
    }
    // A model already in the list from another folder is not downloaded a
    // second time into the models folder. That would make two copies.
    let settings = state.settings_snapshot();
    if let Some(choice) = catalog::model(model_id) {
        let report = scanner::scan_models_folder(&settings.models_dir, &settings.imported_models, &settings.models_dir);
        let findings = report.map(|report| report.findings).unwrap_or_default();
        if let Some((path, _, _)) = catalog::detect_model(&settings, choice, &findings) {
            if !scanner::is_inside(Path::new(&path), &models_dir) {
                return fail(
                    400,
                    format!(
                        "{} is already in your models list from {}. Forget it in the Model checker first if you want another copy in the models folder.",
                        choice.name,
                        path.display()
                    ),
                );
            }
        }
    }
    match state.downloads.start(request) {
        Ok(job) => ok(json!({ "ok": true, "job": job })),
        Err(error) => fail(400, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::{DownloadJob, DownloadKind, FetchError};
    use crate::release::{Asset, Release};
    use crate::update::LatestRelease;
    use std::io;

    struct FakeSource {
        llama: Vec<Release>,
    }

    impl ReleaseSource for FakeSource {
        fn releases(&self, repo: &str) -> Result<Vec<Release>, String> {
            match repo {
                "ggml-org/llama.cpp" => Ok(self.llama.clone()),
                other => Err(format!("fake source has no releases for {other}")),
            }
        }
    }

    /// Stays in the downloading phase until cancelled or five seconds pass.
    struct SlowClient;

    impl DownloadClient for SlowClient {
        fn fetch(
            &self,
            _url: &str,
            _expected_size: Option<u64>,
            _sink: &mut dyn io::Write,
            _progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<u64, String> {
            Err("unused".to_string())
        }

        fn fetch_resume(
            &self,
            _url: &str,
            expected_size: Option<u64>,
            offset: u64,
            sink: &mut dyn io::Write,
            progress: &mut dyn FnMut(u64, Option<u64>),
            cancel: &std::sync::atomic::AtomicBool,
        ) -> Result<u64, FetchError> {
            if offset > 0 {
                return Err(FetchError::ResumeNotSupported);
            }
            let bytes = b"partial-bytes";
            sink.write_all(bytes).map_err(|e| FetchError::Failed(e.to_string()))?;
            progress(bytes.len() as u64, expected_size);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(FetchError::Cancelled);
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(FetchError::Failed("slow test timed out".to_string()))
        }
    }

    /// Never touches the network: writes a few bytes and fails, to test the
    /// server flow and broken-file cleanup.
    struct FailingClient;

    impl DownloadClient for FailingClient {
        fn fetch(
            &self,
            _url: &str,
            _expected_size: Option<u64>,
            sink: &mut dyn io::Write,
            _progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<u64, String> {
            sink.write_all(b"partial-bytes").map_err(|e| e.to_string())?;
            Err("simulated network failure".to_string())
        }
    }

    fn asset(name: &str, size: u64) -> Asset {
        Asset {
            name: name.to_string(),
            size,
            digest: Some(format!("sha256:{}", "a".repeat(64))),
            browser_download_url: format!(
                "https://github.com/ggml-org/llama.cpp/releases/download/b13708/{name}"
            ),
        }
    }

    fn fake_releases() -> Vec<Release> {
        vec![
            Release {
                tag_name: "v1.2.0".to_string(),
                name: Some("v1.2.0".to_string()),
                draft: false,
                prerelease: false,
                html_url: None,
                published_at: None,
                assets: vec![asset("nightly-tag.txt", 12)],
            },
            Release {
                tag_name: "b13708".to_string(),
                name: Some("b13708".to_string()),
                draft: false,
                prerelease: true,
                html_url: None,
                published_at: None,
                assets: vec![
                    asset("llama-b13708-bin-ubuntu-x64.tar.gz", 24_832_111),
                    asset("llama-b13708-bin-ubuntu-vulkan-x64.tar.gz", 29_523_757),
                    asset("llama-b13708-bin-win-cpu-x64.zip", 27_791_800),
                    asset("llama-b13708-bin-win-vulkan-x64.zip", 31_191_653),
                ],
            },
        ]
    }

    fn fake_gguf(tensors: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&tensors.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.resize(1024 + tensors as usize * 32, 0x11);
        bytes
    }

    #[derive(Default)]
    struct FakeAutostart {
        calls: Mutex<Vec<bool>>,
        fail: std::sync::atomic::AtomicBool,
    }

    impl Autostart for FakeAutostart {
        fn apply(&self, enabled: bool) -> Result<(), String> {
            self.calls.lock().unwrap().push(enabled);
            if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                Err("simulated Start-up entry failure".to_string())
            } else {
                Ok(())
            }
        }

        fn entry_label(&self) -> String {
            "fake Start-up entry".to_string()
        }
    }

    struct FakeUpdates {
        release: Result<LatestRelease, String>,
    }

    impl FakeUpdates {
        fn newer() -> Self {
            Self {
                release: Ok(LatestRelease {
                    tag_name: "v9.9.9".to_string(),
                    html_url: Some("https://github.com/heylyfe/JARVIS/releases/tag/v9.9.9".to_string()),
                    published_at: Some("2026-12-25T00:00:00Z".to_string()),
                }),
            }
        }
    }

    impl UpdateSource for FakeUpdates {
        fn latest(&self) -> Result<LatestRelease, String> {
            self.release.clone()
        }
    }

    struct TestServer {
        base: String,
        state: Arc<AppState>,
        autostart: Arc<FakeAutostart>,
        _dir: tempfile::TempDir,
    }

    fn start_test_server(legacy: Option<&str>) -> TestServer {
        start_test_server_with(Arc::new(FailingClient), legacy)
    }

    fn start_test_server_with(client: Arc<dyn DownloadClient>, legacy: Option<&str>) -> TestServer {
        let dir = tempfile::tempdir().unwrap();
        let legacy_path = dir.path().join("LyfeOS/Settings/config.json");
        if let Some(text) = legacy {
            std::fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
            std::fs::write(&legacy_path, text).unwrap();
        }
        let paths = Paths::custom(
            dir.path().join("Jarvis/settings.json"),
            dir.path().join("Jarvis/models"),
            Some(legacy_path),
        );
        let autostart = Arc::new(FakeAutostart::default());
        let state = AppState::with_services(
            paths,
            Arc::new(FakeSource {
                llama: fake_releases(),
            }),
            client,
            autostart.clone(),
            Arc::new(FakeUpdates::newer()),
        )
        .unwrap();
        let (base, _) = spawn_server(Arc::clone(&state), "127.0.0.1:0").unwrap();
        TestServer {
            base,
            state,
            autostart,
            _dir: dir,
        }
    }

    fn call(base: &str, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let url = format!("{base}{path}");
        let agent = ureq::AgentBuilder::new().build();
        let result = match (method, body) {
            ("GET", _) => agent.get(&url).call(),
            ("POST", Some(body)) => agent.post(&url).send_json(body),
            ("POST", None) => agent.post(&url).send_string(""),
            _ => unreachable!(),
        };
        let (status, response) = match result {
            Ok(response) => (response.status(), response),
            Err(ureq::Error::Status(status, response)) => (status, response),
            Err(other) => panic!("request failed: {other}"),
        };
        let text = response.into_string().unwrap_or_else(|e| panic!("cannot read body ({status}): {e}"));
        let value = serde_json::from_str::<Value>(&text).unwrap_or_else(|e| {
            panic!("invalid JSON body ({status}): {e}; first 160 bytes: {:?}", &text.as_bytes()[..text.len().min(160)])
        });
        (status, value)
    }

    fn wait_job_done(base: &str, engine_id: &str) -> DownloadJob {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (_, value) = call(base, "GET", "/api/downloads", None);
            let jobs = value["jobs"].as_array().cloned().unwrap_or_default();
            for job in jobs {
                if job["engine_id"].as_str() == Some(engine_id) {
                    let job: DownloadJob = serde_json::from_value(job).unwrap();
                    if !job.active() {
                        return job;
                    }
                }
            }
            assert!(std::time::Instant::now() < deadline, "download job never finished");
            thread::sleep(Duration::from_millis(15));
        }
    }

    #[test]
    fn health_and_state_expose_brains_engines_models_storage_and_engine() {
        let server = start_test_server(None);
        let (status, health) = call(&server.base, "GET", "/api/health", None);
        assert_eq!(status, 200);
        assert_eq!(health["ok"], true);
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200, "{state}");
        assert_eq!(state["brains"]["main"], "lfm3-1.7b");
        assert_eq!(state["brains"]["bigger"], "gemma4-12b");
        let models = state["models"].as_array().unwrap();
        assert_eq!(models.len(), 6);
        let lfm = models.iter().find(|m| m["id"] == "lfm3-1.7b").unwrap();
        assert!(lfm["tag"].as_str().unwrap().contains("Recommended main brain"));
        assert!(lfm["size_text"].is_string());
        assert_eq!(lfm["selected"], "main");
        assert!(lfm["detected"].is_null());
        let engines = state["engines"].as_array().unwrap();
        let llama = engines.iter().find(|e| e["id"] == "llama.cpp").unwrap();
        assert!(llama["installed"].is_null());
        assert_eq!(llama["managed_headless"], true);
        assert!(engines.iter().any(|e| e["id"] == "strata"));
        assert!(state["storage"]["available_bytes"].as_u64().unwrap() > 0);
        assert!(state["storage"]["available_text"].is_string());
        assert_eq!(state["engine"]["state"], "stopped");
        assert!(state["load_status"]["created"].as_bool().unwrap());
        // The settings file is the Jarvis one.
        assert!(server.state.paths.config_file.is_file());
    }

    #[test]
    fn first_run_imports_lyfeos_values_read_only_and_never_writes_it() {
        let legacy = serde_json::json!({
            "version": 2,
            "values": {
                "echo.model": {"type": "string", "value": "Qwen3 1.7B"},
                "jarvis.host.engine_updates": {"type": "boolean", "value": false}
            }
        })
        .to_string();
        let server = start_test_server(Some(&legacy));
        let legacy_path = server.state.paths.legacy_lyfeos.clone().unwrap();
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200);
        assert_eq!(state["brains"]["main"], "qwen3-1.7b");
        assert_eq!(state["load_status"]["migrated_keys"], 2);
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap())
                .unwrap();
        assert_eq!(saved["legacy_lyfeos"]["jarvis.host.engine_updates"], false);
        assert_eq!(std::fs::read_to_string(&legacy_path).unwrap(), legacy);
    }

    #[test]
    fn brain_choice_and_engine_settings_are_persisted_in_jarvis_file() {
        let server = start_test_server(None);
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/brain",
            Some(json!({"slot": "main", "model": "qwen3-1.7b"})),
        );
        assert_eq!(status, 200, "{value}");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/brain",
            Some(json!({"slot": "bigger", "model": "gemma4-12b"})),
        );
        assert_eq!(status, 200, "{value}");
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/brain",
            Some(json!({"slot": "main", "model": "not-a-model"})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("Unknown model"));
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/brain",
            Some(json!({"slot": "side", "model": "qwen3-1.7b"})),
        );
        assert_eq!(status, 400, "{value}");

        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9940, "context_tokens": 16384, "threads": 4, "gpu_device": "Vulkan0"})),
        );
        assert_eq!(status, 200, "{value}");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 70000, "context_tokens": 8192, "threads": null, "gpu_device": null})),
        );
        assert_eq!(status, 400, "{value}");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9940, "context_tokens": 8192, "threads": null, "gpu_device": "bad device"})),
        );
        assert_eq!(status, 400, "{value}");

        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap())
                .unwrap();
        assert_eq!(saved["main_brain"], "qwen3-1.7b");
        assert_eq!(saved["engine"]["port"], 9940);
        assert_eq!(saved["engine"]["context_tokens"], 16384);
        assert_eq!(saved["engine"]["threads"], 4);
        assert_eq!(saved["engine"]["gpu_device"], "Vulkan0");
    }

    #[test]
    fn release_lookup_skips_notes_release_and_bad_download_requests_are_clear() {
        let server = start_test_server(None);
        let (status, value) = call(&server.base, "GET", "/api/engines/llama.cpp/release", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["release"]["tag"], "b13708");
        assert_eq!(value["release"]["variants"].as_array().unwrap().len(), 2);
        assert_eq!(value["release"]["variants"][0]["label"], "Vulkan (recommended)");
        assert!(value["disk_free_bytes"].as_u64().unwrap() > 0);
        assert_eq!(value["reserve_bytes"], RESERVE_BYTES);
        let recommended = value["release"]["variants"][0]["asset_name"]
            .as_str()
            .unwrap()
            .to_string();

        let (status, error) = call(&server.base, "GET", "/api/engines/nope/release", None);
        assert_eq!(status, 404);
        assert!(error["error"].as_str().unwrap().contains("Unknown engine"));

        let (status, error) = call(&server.base, "GET", "/api/engines/strata/release", None);
        assert_eq!(status, 502);
        assert!(error["error"].as_str().unwrap().contains("fake source"));

        let (status, error) = call(
            &server.base,
            "POST",
            "/api/engines/llama.cpp/download",
            Some(json!({"asset_name": "evil.exe"})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("not part of the newest"));

        // A real variant starts a job (the fake download client fails at once).
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engines/llama.cpp/download",
            Some(json!({"asset_name": recommended})),
        );
        assert_eq!(status, 200, "{value}");
        let job = wait_job_done(&server.base, "llama.cpp");
        assert_eq!(job.phase, "error");
        assert!(job.can_retry);
        // The partial file from the failed transfer is kept for Retry to resume.
        assert!(!job.broken_file_removed);
        assert!(job.message.contains("simulated network failure"), "{}", job.message);
        assert!(job.message.contains("was kept"), "{}", job.message);
        let downloads = server.state.models_dir().join("downloads");
        let parts: Vec<_> = std::fs::read_dir(&downloads)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("part"))
            .collect();
        assert_eq!(parts.len(), 1, "{parts:?}");
    }

    #[test]
    fn scan_import_models_folder_change_and_remove_flow() {
        let server = start_test_server(None);
        let dir = server._dir.path();
        let scan_dir = dir.join("downloads-folder");
        std::fs::create_dir_all(scan_dir.join("sub")).unwrap();
        let good = scan_dir.join("sub/custom-Qwen3-1.7B-Q4_K_M.gguf");
        std::fs::write(&good, fake_gguf(3)).unwrap();
        let bad = scan_dir.join("broken.gguf");
        std::fs::write(&bad, b"this is not a model file at all, sorry!!").unwrap();
        let outside = dir.join("outside.gguf");
        std::fs::write(&outside, fake_gguf(2)).unwrap();

        let (status, value) = call(
            &server.base,
            "POST",
            "/api/scan",
            Some(json!({"folder": scan_dir.display().to_string()})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["scanned_files"], 2);
        let findings = value["findings"].as_array().unwrap();
        let found_good = findings.iter().find(|f| f["name"] == "custom-Qwen3-1.7B-Q4_K_M.gguf").unwrap();
        assert_eq!(found_good["ok"], true);
        assert_eq!(found_good["format"], "GGUF v3");
        assert_eq!(found_good["tensor_count"], 3);
        let found_bad = findings.iter().find(|f| f["name"] == "broken.gguf").unwrap();
        assert_eq!(found_bad["ok"], false);
        assert!(found_bad["problem"].as_str().unwrap().contains("Not a GGUF file"));

        let (status, error) = call(
            &server.base,
            "POST",
            "/api/scan",
            Some(json!({"folder": "relative/folder"})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("full folder path"));

        // Import rejects files outside the scanned folder and bad files.
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/import",
            Some(json!({"folder": scan_dir.display().to_string(), "paths": [outside.display().to_string()]})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("not inside the scanned folder"));
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/import",
            Some(json!({"folder": scan_dir.display().to_string(), "paths": [bad.display().to_string()]})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("Not a GGUF file"));
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/import",
            Some(json!({"folder": scan_dir.display().to_string(), "paths": [good.display().to_string()]})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["count"], 1);
        // Importing again is a no-op.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/import",
            Some(json!({"folder": scan_dir.display().to_string(), "paths": [good.display().to_string()]})),
        );
        assert_eq!(status, 200);
        assert_eq!(value["count"], 0);

        let (_, state) = call(&server.base, "GET", "/api/state", None);
        let qwen = state["models"].as_array().unwrap().iter().find(|m| m["id"] == "qwen3-1.7b").unwrap();
        assert_eq!(qwen["detected"]["imported"], true);
        assert!(qwen["detected"]["path"].as_str().unwrap().ends_with("custom-Qwen3-1.7B-Q4_K_M.gguf"));
        assert_eq!(state["imported_models"][0]["in_models_folder"], false);

        // Forget an imported model: the file stays on disk.
        let (status, _) = call(
            &server.base,
            "POST",
            "/api/import/remove",
            Some(json!({"path": good.display().to_string()})),
        );
        assert_eq!(status, 200);
        assert!(good.is_file());

        // Change the models folder.
        let new_models = dir.join("new-models");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/models-dir",
            Some(json!({"path": new_models.display().to_string()})),
        );
        assert_eq!(status, 200, "{value}");
        assert!(new_models.is_dir());
        assert_eq!(server.state.models_dir(), scanner::clean_path(&std::fs::canonicalize(&new_models).unwrap()));
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/models-dir",
            Some(json!({"path": "models"})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("full folder path"));

        // A model file in the models folder can be removed; files outside cannot.
        let model_in_folder = new_models.join("LFM3-1.7B-custom.gguf");
        std::fs::write(&model_in_folder, fake_gguf(4)).unwrap();
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        let lfm = state["models"].as_array().unwrap().iter().find(|m| m["id"] == "lfm3-1.7b").unwrap();
        assert!(lfm["detected"].is_object());
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/models/remove",
            Some(json!({"path": model_in_folder.display().to_string()})),
        );
        assert_eq!(status, 200, "{value}");
        assert!(value["freed_bytes"].as_u64().unwrap() > 0);
        assert!(!model_in_folder.exists());
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/models/remove",
            Some(json!({"path": outside.display().to_string()})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("inside its models folder"));
        assert!(outside.is_file());
    }

    #[test]
    fn engine_start_reports_why_it_cannot_start_and_stop_is_safe() {
        let server = start_test_server(None);
        let (status, error) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("llama.cpp is not installed"), "{error}");
        let (status, value) = call(&server.base, "POST", "/api/engine/stop", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine"]["state"], "stopped");

        // Install a fake llama.cpp and add a fake main-brain model, then start
        // through the API. The fake binary is a small shell script that exits
        // with an error, so the failed start must say why.
        #[cfg(unix)]
        {
            let models_dir = server.state.models_dir();
            let bin_dir = models_dir.join("engines/llama.cpp/b13708");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let bin = bin_dir.join("llama-server");
            write_test_script(&bin, "#!/bin/sh\necho \"error: unsupported model\" >&2\nexit 3\n");
            std::fs::create_dir_all(&models_dir).unwrap();
            std::fs::write(models_dir.join("LFM3-1.7B-custom.gguf"), fake_gguf(2)).unwrap();
            let (_, state) = call(&server.base, "GET", "/api/state", None);
            let llama = state["engines"].as_array().unwrap().iter().find(|e| e["id"] == "llama.cpp").unwrap();
            assert_eq!(llama["installed"]["version"], "b13708");
            assert_eq!(llama["installed"]["in_models_folder"], true);

            let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
            assert_eq!(status, 200, "{value}");
            // Wait for the failed state.
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let (_, state) = call(&server.base, "GET", "/api/state", None);
                if state["engine"]["state"] == "failed" {
                    assert_eq!(state["engine"]["exit_code"], 3);
                    let error = state["engine"]["error"].as_str().unwrap();
                    assert!(error.contains("exited with code 3"), "{error}");
                    let log = state["engine"]["log_tail"].as_array().unwrap();
                    // The stderr reader thread can log its last line just after
                    // the process exit is noticed; wait for that line.
                    if log.iter().any(|line| line.as_str().unwrap().contains("unsupported model")) {
                        break;
                    }
                }
                assert!(std::time::Instant::now() < deadline, "engine never failed with its log: {state}");
                thread::sleep(Duration::from_millis(20));
            }
            // The API key file exists with a random key.
            let key = std::fs::read_to_string(&server.state.paths.api_key_file).unwrap();
            assert!(key.trim().len() >= 32);

            // Remove the engine folder through the API.
            let (status, value) = call(
                &server.base,
                "POST",
                "/api/engines/llama.cpp/remove",
                None,
            );
            assert_eq!(status, 200, "{value}");
            assert!(!bin_dir.exists());
            let (status, error) = call(
                &server.base,
                "POST",
                "/api/engines/llama.cpp/remove",
                None,
            );
            assert_eq!(status, 400);
            assert!(error["error"].as_str().unwrap().contains("not in Jarvis's models folder"));
        }
    }

    #[test]
    fn unknown_routes_and_bad_bodies_are_rejected() {
        let server = start_test_server(None);
        let (status, _) = call(&server.base, "GET", "/api/nope", None);
        assert_eq!(status, 404);
        let (status, error) = call(&server.base, "POST", "/api/brain", Some(json!({"slot": "main"})));
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("Missing"));
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/import",
            Some(json!({"folder": server._dir.path().display().to_string(), "paths": []})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("No model files"));
    }

    #[test]
    fn missing_page_asset_route_is_a_clear_404_and_page_script_reports_load_failure() {
        let server = start_test_server(None);
        let (status, error) = call(&server.base, "GET", "/assets/missing.js", None);
        assert_eq!(status, 404, "{error}");
        assert!(error["error"].as_str().unwrap().contains("No route"), "{error}");
        let (status, _, html) = {
            let url = format!("{}/", server.base);
            let response = ureq::get(&url).call().unwrap();
            let status = response.status();
            let html = response.into_string().unwrap();
            (status, String::new(), html)
        };
        assert_eq!(status, 200);
        assert!(html.contains("load-failure"));
        assert!(html.contains("__jarvisReady"));
    }

    #[test]
    fn page_has_all_sections_and_uses_design_tokens() {
        let server = start_test_server(None);
        let url = format!("{}/", server.base);
        let html = ureq::get(&url).call().unwrap().into_string().unwrap();
        for id in [
            "id=\"brain\"",
            "id=\"listening\"",
            "id=\"speech-list\"",
            "Cohere Transcribe 2 Nano",
            "Parakeet Ultra",
            "cannot be told which language to expect",
            "id=\"echo\"",
            "id=\"echo-enabled\"",
            "id=\"echo-jobs\"",
            "id=\"setup-dialog\"",
            "id=\"engines\"",
            "id=\"models-folder\"",
            "id=\"model-checker\"",
            "id=\"storage\"",
            "id=\"engine\"",
            "id=\"engine-dialog\"",
            "id=\"engine-log\"",
            "id=\"monitor\"",
            "id=\"monitor-warnings\"",
            "id=\"monitor-error\"",
            "id=\"monitor-unload-btn\"",
            "id=\"monitor-marks-form\"",
            "id=\"mon-speed\"",
            "id=\"mon-speed-tps\"",
            "id=\"mon-speed-load\"",
            "id=\"mon-speed-latency\"",
            "id=\"engine-watchdog\"",
            "id=\"watchdog-enabled\"",
            "id=\"quiet-hours\"",
            "id=\"quiet-enabled\"",
            "id=\"quiet-start\"",
            "id=\"quiet-end\"",
            "id=\"quiet-save\"",
            "id=\"model-downloads\"",
            "id=\"strata-form\"",
            "id=\"magnitude-form\"",
            "id=\"pet\"",
            "id=\"pet-enabled\"",
            "id=\"pet-choices\"",
            "id=\"pet-size\"",
            "id=\"eng-kv-cache\"",
            "id=\"eng-gpu-layers\"",
            "id=\"setup-engines\"",
            "id=\"setup-engine-step\"",
            "id=\"setup-model-step\"",
            "id=\"setup-quant-step\"",
            "id=\"setup-back\"",
            "not supported by this engine",
            "--cache-type-k",
            "--n-gpu-layers",
            "id=\"startup\"",
            "id=\"startup-enabled\"",
            "id=\"startup-entry\"",
            "id=\"about\"",
            "id=\"about-version\"",
            "id=\"about-release\"",
            "id=\"about-commit\"",
            "id=\"about-engine\"",
            "id=\"about-model\"",
            "id=\"about-settings\"",
            "id=\"about-models\"",
            "id=\"about-update-btn\"",
            "id=\"about-update-link\"",
            "id=\"load-failure\"",
        ] {
            assert!(html.contains(id), "page is missing {id}");
        }
        // The page has an inline fallback if its script file fails to load.
        assert!(html.contains("__jarvisReady"), "missing page-load fallback");
        assert!(html.contains("could not load its page script"), "missing fallback text");
        // Every local asset the page names must answer while the server runs.
        assert!(html.contains("src=\"/assets/app.js\""));
        assert_eq!(ureq::get(&format!("{}/assets/app.js", server.base)).call().unwrap().status(), 200);
        // Colours come from the shared design tokens.
        let tokens = design_tokens::TokenSet::embedded();
        let cobalt = tokens.palette_color("cobalt").unwrap().to_hex();
        let paper = tokens.palette_color("paper").unwrap().to_hex();
        assert!(html.contains(&cobalt), "cobalt token {cobalt} missing");
        assert!(html.contains(&paper), "paper token {paper} missing");
        assert!(!html.contains("/*__TOKENS__*/"));
        assert!(html.contains("data-theme"));
        let js_url = format!("{}/assets/app.js", server.base);
        let js = ureq::get(&js_url).call().unwrap().into_string().unwrap();
        assert!(js.contains("/api/state"));
        assert!(js.contains("/api/engine/start"));
        assert!(js.contains("/api/monitor"));
        assert!(js.contains("/api/monitor/unload"));
        assert!(js.contains("/api/monitor/settings"));
        assert!(js.contains("/api/startup"));
        assert!(js.contains("/api/updates/check"));
        assert!(js.contains("/api/engines/"));
        assert!(js.contains("/api/pet/settings"));
        assert!(js.contains("/api/quiet-hours"));
        assert!(js.contains("setup-quant"));
        assert!(js.contains("{ engine: setup.selectedEngine, model: setup.selected, quant: quantId }"));
        assert!(js.contains("/download"));
        let css = ureq::get(&format!("{}/", server.base)).call().unwrap().into_string().unwrap();
        assert!(css.contains(".monitor-grid"));
        assert!(css.contains(".mon-fill.warn"));
    }

    #[test]
    fn state_exposes_managed_engine_processes_and_model_downloads() {
        let server = start_test_server(None);
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200, "{state}");
        let engines = state["engines"].as_array().unwrap();
        for id in ["llama.cpp", "strata", "magnitude"] {
            let engine = engines.iter().find(|e| e["id"] == id).unwrap();
            assert_eq!(engine["start_supported"], true, "{id}");
            assert_eq!(engine["process"]["state"], "stopped", "{id}");
            let log_file = engine["process"]["log_file"].as_str().unwrap();
            if id == "llama.cpp" {
                assert!(log_file.ends_with("engine.log"));
            } else {
                assert!(log_file.ends_with(&format!("engine-{id}.log")), "{log_file}");
            }
        }
        let unsloth = engines.iter().find(|e| e["id"] == "unsloth-studio").unwrap();
        assert_eq!(unsloth["start_supported"], false);
        assert!(unsloth["process"].is_null());
        for model in state["models"].as_array().unwrap() {
            let download = &model["download"];
            assert!(download["url"].as_str().unwrap().starts_with("https://huggingface.co/"));
            assert_eq!(download["sha256"].as_str().unwrap().len(), 64);
            assert_eq!(download["size_bytes"].as_u64().unwrap(), model["size_bytes"].as_u64().unwrap());
            assert!(model["download_job"].is_null());
        }
        assert_eq!(state["settings"]["monitor"]["vram_warn_percent"], 90);
        assert_eq!(state["settings"]["monitor"]["context_warn_percent"], 85);
        assert_eq!(state["settings"]["strata"]["port"], 8080);
        assert_eq!(state["settings"]["magnitude"]["port"], 10100);
    }

    #[test]
    fn monitor_route_degrades_to_not_reported_and_saves_warning_marks() {
        let server = start_test_server(None);
        let (status, monitor) = call(&server.base, "GET", "/api/monitor", None);
        assert_eq!(status, 200, "{monitor}");
        assert_eq!(monitor["context"]["reported"], false);
        assert!(monitor["context"]["note"]
            .as_str()
            .unwrap()
            .contains("No Jarvis engine is running"));
        #[cfg(not(windows))]
        assert_eq!(monitor["vram"]["reported"], false);
        if monitor["power"]["reported"] == false {
            assert!(monitor["power"]["watts"].is_null());
            assert!(monitor["power"]["note"]
                .as_str()
                .unwrap()
                .contains("not reported"));
        }
        assert_eq!(monitor["loaded_model"], Value::Null);
        assert_eq!(monitor["warnings"].as_array().unwrap().len(), 0);
        assert_eq!(monitor["thresholds"]["vram_warn_percent"], 90);
        assert_eq!(monitor["thresholds"]["context_warn_percent"], 85);
        #[cfg(target_os = "linux")]
        {
            assert_eq!(monitor["ram"]["reported"], true);
            assert!(monitor["ram"]["total_bytes"].as_u64().unwrap() > 0);
        }

        let (status, value) = call(
            &server.base,
            "POST",
            "/api/monitor/settings",
            Some(json!({"vram_warn_percent": 80, "context_warn_percent": 70})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["monitor"]["vram_warn_percent"], 80);
        assert_eq!(value["monitor"]["context_warn_percent"], 70);
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(&server.state.paths.config_file).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["monitor"]["vram_warn_percent"], 80);
        assert_eq!(saved["monitor"]["context_warn_percent"], 70);
        let (_, monitor) = call(&server.base, "GET", "/api/monitor", None);
        assert_eq!(monitor["thresholds"]["vram_warn_percent"], 80);
        assert_eq!(monitor["thresholds"]["context_warn_percent"], 70);
        for bad in [
            json!({"vram_warn_percent": 0, "context_warn_percent": 70}),
            json!({"vram_warn_percent": 80, "context_warn_percent": 101}),
            json!({"vram_warn_percent": "high", "context_warn_percent": 70}),
        ] {
            let (status, error) = call(&server.base, "POST", "/api/monitor/settings", Some(bad));
            assert_eq!(status, 400, "{error}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn strata_and_magnitude_start_stop_with_their_own_logs_and_unsloth_stays_store_only() {
        let server = start_test_server(None);
        let models_dir = server.state.models_dir();
        let strata_dir = models_dir.join("engines/strata/v0.2.42/bin");
        std::fs::create_dir_all(&strata_dir).unwrap();
        let strata_bin = strata_dir.join("strata");
        write_test_script(
            &strata_bin,
            "#!/bin/sh\necho \"strata args=$*\"\ntrap 'echo strata-term; exit 0' TERM\nwhile true; do sleep 0.05; done\n",
        );
        let mag_dir = models_dir.join("engines/magnitude/cli/0.3.52");
        std::fs::create_dir_all(&mag_dir).unwrap();
        let mag_bin = mag_dir.join("magnitude");
        write_test_script(
            &mag_bin,
            "#!/bin/sh\necho \"mag args=$* pwd=$(pwd) port=$MAGNITUDE_PORT\"\ntrap 'echo mag-term; exit 0' TERM\nwhile true; do sleep 0.05; done\n",
        );
        let profile = server._dir.path().join("strata-run.json");
        std::fs::write(&profile, "{}").unwrap();

        if find_strata_profile().is_none() {
            let (status, error) = call(&server.base, "POST", "/api/engines/strata/start", None);
            assert_eq!(status, 400, "{error}");
            assert!(
                error["error"].as_str().unwrap().contains("No Strata run config"),
                "{error}"
            );
        }
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engines/strata/settings",
            Some(json!({"port": 18080, "profile": profile.display().to_string()})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine_settings"]["port"], 18080);
        // Choosing mock and then saving only the port keeps both fields.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engines/strata/settings",
            Some(json!({"port": 18080, "profile": profile.display().to_string(), "engine": "mock"})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine_settings"]["engine"], "mock");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engines/strata/settings",
            Some(json!({"port": 18080})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine_settings"]["profile"], profile.display().to_string());
        assert_eq!(value["engine_settings"]["engine"], "mock");
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/engines/strata/settings",
            Some(json!({"port": 18080, "profile": "relative.json"})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("full file path"), "{error}");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engines/magnitude/settings",
            Some(json!({"port": 18081})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine_settings"]["port"], 18081);

        let (status, value) = call(&server.base, "POST", "/api/engines/strata/start", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine"]["state"], "running");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (_, state) = call(&server.base, "GET", "/api/state", None);
            let strata = state["engines"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["id"] == "strata")
                .unwrap()
                .clone();
            let log = strata["process"]["log_tail"].as_array().unwrap().clone();
            if log.iter().any(|line| {
                let line = line.as_str().unwrap();
                line.contains("strata args=serve --profile") && line.contains("--port 18080")
            }) {
                assert!(log
                    .iter()
                    .any(|line| line.as_str().unwrap().contains("--host 127.0.0.1")));
                assert!(strata["process"]["log_file"]
                    .as_str()
                    .unwrap()
                    .ends_with("engine-strata.log"));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "strata log never arrived: {strata}");
            thread::sleep(Duration::from_millis(20));
        }
        let (status, value) = call(&server.base, "POST", "/api/engines/strata/stop", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine"]["state"], "stopped");
        assert!(value["engine"]["log_tail"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str().unwrap().contains("Engine stopped")));
        assert!(server.state.paths.engine_log_for("strata").is_file());
        // Clearing both fields explicitly still works after the start check.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engines/strata/settings",
            Some(json!({"port": 18080, "profile": "", "engine": ""})),
        );
        assert_eq!(status, 200, "{value}");
        assert!(value["engine_settings"]["profile"].is_null());
        assert!(value["engine_settings"]["engine"].is_null());

        let (status, value) = call(&server.base, "POST", "/api/engines/magnitude/start", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine"]["state"], "running");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (_, state) = call(&server.base, "GET", "/api/state", None);
            let magnitude = state["engines"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["id"] == "magnitude")
                .unwrap()
                .clone();
            let log = magnitude["process"]["log_tail"].as_array().unwrap().clone();
            if log.iter().any(|line| {
                let line = line.as_str().unwrap();
                line.contains("mag args=serve") && line.contains("port=18081")
            }) {
                assert!(log.iter().any(|line| {
                    let line = line.as_str().unwrap();
                    line.contains("pwd=") && line.contains("cli/0.3.52")
                }));
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "magnitude log never arrived: {magnitude}"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let (status, value) = call(&server.base, "POST", "/api/monitor/unload", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["unloaded"], json!(["Magnitude"]));
        assert!(value["message"].as_str().unwrap().contains("Unloaded Magnitude"));
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        let magnitude = state["engines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == "magnitude")
            .unwrap();
        assert_eq!(magnitude["process"]["state"], "stopped");
        assert!(server.state.paths.engine_log_for("magnitude").is_file());
        let (status, value) = call(&server.base, "POST", "/api/monitor/unload", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["unloaded"], json!([]));
        assert!(value["message"].as_str().unwrap().contains("No engine was running"));

        let (status, error) = call(&server.base, "POST", "/api/engines/unsloth-studio/start", None);
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("store-only"));
        let (status, error) = call(&server.base, "POST", "/api/engines/unsloth-studio/stop", None);
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("store-only"));
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/engines/unsloth-studio/settings",
            Some(json!({"port": 1234})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("store-only"));
        let (status, error) = call(&server.base, "POST", "/api/engines/nope/start", None);
        assert_eq!(status, 404, "{error}");
    }

    #[test]
    fn model_download_route_uses_the_catalog_link_and_cleans_up_failed_files() {
        let server = start_test_server(None);
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/models/qwen3-0.6b/download",
            None,
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["job"]["kind"], "model");
        assert_eq!(value["job"]["engine_id"], "qwen3-0.6b");
        assert!(value["job"]["url"]
            .as_str()
            .unwrap()
            .contains("huggingface.co/unsloth/Qwen3-0.6B-GGUF"));
        let job = wait_job_done(&server.base, "qwen3-0.6b");
        assert_eq!(job.kind, DownloadKind::Model);
        assert_eq!(job.phase, "error");
        assert!(job.message.contains("simulated network failure"), "{}", job.message);
        // A partial file from a dropped connection is kept so Retry can resume.
        assert!(!job.broken_file_removed);
        assert!(job.message.contains("was kept"), "{}", job.message);
        let downloads = server.state.models_dir().join("downloads");
        let part = downloads.join("model-qwen3-0.6b-Qwen3-0.6B-Q4_K_M.gguf.part");
        assert!(part.is_file(), "partial missing at {}", part.display());
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/downloads/cancel",
            Some(json!({"kind": "model", "id": "no-such-download"})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("No download"));
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        let model = state["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "qwen3-0.6b")
            .unwrap();
        assert_eq!(model["download_job"]["phase"], "error");
        assert_eq!(model["download_job"]["kind"], "model");
        let (status, error) = call(&server.base, "POST", "/api/models/nope/download", None);
        assert_eq!(status, 404, "{error}");
        assert!(error["error"].as_str().unwrap().contains("Unknown model"));
    }

    /// Writes a test script through a temp name and rename so a parallel test's
    /// fork cannot inherit a write handle to the executable and cause ETXTBSY.
    #[cfg(unix)]
    fn write_test_script(path: &std::path::Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let name = path.file_name().unwrap().to_string_lossy();
        let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, body).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, path).unwrap();
    }

    #[cfg(unix)]
    fn install_fake_llama(server: &TestServer, script: &str) -> std::path::PathBuf {
        let models_dir = server.state.models_dir();
        let bin_dir = models_dir.join("engines/llama.cpp/b13708");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("llama-server");
        write_test_script(&bin, script);
        let model = models_dir.join("Qwen3-0.6B-Q4_K_M.gguf");
        std::fs::write(&model, fake_gguf(2)).unwrap();
        let mut settings = server.state.settings.lock().unwrap();
        settings.engine.model_path = Some(model.clone());
        settings.models_dir = models_dir;
        settings.save(&server.state.paths).unwrap();
        model
    }

    #[cfg(unix)]
    fn wait_engine_running(base: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (_, state) = call(base, "GET", "/api/state", None);
            if state["engine"]["state"] == "running" {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "engine never started: {state}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn pill_notices_rotate_and_keep_recent_history() {
        let server = start_test_server(None);
        let path = &server.state.paths.pill_events;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old_line = json!({ "text": "older notice" }).to_string() + "\n";
        let mut old_text = String::new();
        while old_text.len() < MAX_PILL_EVENTS_BYTES as usize + 512 {
            old_text.push_str(&old_line);
        }
        std::fs::write(path, &old_text).unwrap();
        server.state.publish_pill_text("latest notice");
        let current = std::fs::read_to_string(path).unwrap();
        assert!(current.contains("latest notice"), "{current}");
        assert!(
            current.len() as u64 <= MAX_PILL_EVENTS_BYTES,
            "current pill notices must stay under the cap: {}",
            current.len()
        );
        let backup = pill_backup_path(path);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), old_text);
        // Another notice still appends to the current small file.
        server.state.publish_pill_text("second notice");
        let current = std::fs::read_to_string(path).unwrap();
        assert!(current.contains("latest notice") && current.contains("second notice"));
    }

    #[cfg(unix)]
    #[test]
    fn engine_start_explains_a_wrong_size_catalog_model() {
        let server = start_test_server(None);
        install_fake_llama(&server, "#!/bin/sh\nexec sleep 30\n");
        let models_dir = server.state.models_dir();
        let wrong = models_dir.join("Qwen3-0.6B-Q4_K_M.gguf");
        std::fs::write(&wrong, fake_gguf(2)).unwrap();
        update_settings(&server.state, |settings| {
            settings.main_brain = "qwen3-0.6b".to_string();
            settings.main_quant = "Q4_K_M".to_string();
            settings.engine.model_path = None;
            Ok(())
        })
        .unwrap();
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 400, "{value}");
        let error = value["error"].as_str().unwrap_or("");
        assert!(error.contains("Wrong file size"), "{error}");
        assert!(error.contains("incomplete or damaged"), "{error}");
        assert!(error.contains("Download the model again"), "{error}");
        assert_eq!(server.state.engines.llama().status().state, "stopped");
    }

    #[cfg(unix)]
    #[test]
    fn switching_the_main_brain_restarts_a_running_engine_on_the_new_model() {
        let server = start_test_server(None);
        let runs = server._dir.path().join("engine-runs.log");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> {}\nexec sleep 30\n",
            runs.display()
        );
        install_fake_llama(&server, &script);
        let models_dir = server.state.models_dir();
        let _ = std::fs::remove_file(models_dir.join("Qwen3-0.6B-Q4_K_M.gguf"));
        std::fs::write(models_dir.join("LFM3-1.7B-custom.gguf"), fake_gguf(2)).unwrap();
        std::fs::write(models_dir.join("Qwen3-0.6B-custom.gguf"), fake_gguf(2)).unwrap();
        update_settings(&server.state, |settings| {
            settings.main_brain = "lfm3-1.7b".to_string();
            settings.main_quant = "Q4_K_M".to_string();
            settings.engine.model_path = None;
            Ok(())
        })
        .unwrap();
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        wait_engine_running(&server.base);
        let first_pid = server.state.engines.llama().status().pid.unwrap();
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/brain",
            Some(json!({"slot": "main", "model": "qwen3-0.6b"})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine_restarted"], true, "{value}");
        assert!(
            value["message"]
                .as_str()
                .unwrap_or("")
                .contains("restarted with"),
            "{value}"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let status = server.state.engines.llama().status();
            if status.state == "running"
                && status.pid.is_some()
                && status.pid != Some(first_pid)
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "engine never restarted on the new model: {status:?}"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["brains"]["main"], "qwen3-0.6b", "{state}");
        assert!(
            state["engine"]["model"]
                .as_str()
                .unwrap_or("")
                .ends_with("Qwen3-0.6B-custom.gguf"),
            "{state}"
        );
        assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 2);

        // A model that is not downloaded is refused before settings change.
        let pid_before = server.state.engines.llama().status().pid;
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/brain",
            Some(json!({"slot": "main", "model": "qwen3-1.7b"})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(
            error["error"].as_str().unwrap_or("").contains("not changed"),
            "{error}"
        );
        assert_eq!(server.state.settings_snapshot().main_brain, "qwen3-0.6b");
        assert_eq!(server.state.engines.llama().status().pid, pid_before);
        let _ = server.state.engines.llama().stop();
    }

    #[cfg(unix)]
    #[test]
    fn loaded_model_cannot_be_removed_or_downloaded_over() {
        let server = start_test_server(None);
        let model = install_fake_llama(&server, "#!/bin/sh\nexec sleep 30\n");
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        wait_engine_running(&server.base);
        let (status, error) = call(&server.base, "POST", "/api/models/qwen3-0.6b/download", None);
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("Stop llama.cpp"), "{error}");
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/models/remove",
            Some(json!({"path": model.display().to_string()})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("Stop llama.cpp"), "{error}");
        assert!(model.is_file());
        let (status, value) = call(&server.base, "POST", "/api/engine/stop", None);
        assert_eq!(status, 200, "{value}");
        let (status, value) = call(&server.base, "POST", "/api/models/qwen3-0.6b/download", None);
        assert_eq!(status, 200, "{value}");
        let job = wait_job_done(&server.base, "qwen3-0.6b");
        assert_eq!(job.phase, "error");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/models/remove",
            Some(json!({"path": model.display().to_string()})),
        );
        assert_eq!(status, 200, "{value}");
        assert!(!model.exists());
    }

    #[cfg(unix)]
    #[test]
    fn monitor_drops_an_engine_that_exits_during_its_probe() {
        let server = start_test_server(None);
        // Bind a port no other test uses, so the in-use check before starting
        // another test's fake engine cannot see this probe server.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 19932, "context_tokens": 8192, "threads": null, "gpu_device": null})),
        );
        assert_eq!(status, 200, "{value}");
        let script = r#"#!/usr/bin/env python3
import os, socket
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", 19932))
s.listen(1)
print("listening", flush=True)
c, _ = s.accept()
c.recv(4096)
c.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 1000\r\n\r\n[")
os._exit(0)
"#;
        install_fake_llama(&server, script);
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (_, state) = call(&server.base, "GET", "/api/state", None);
            let listening = state["engine"]["log_tail"]
                .as_array()
                .is_some_and(|lines| lines.iter().any(|line| line.as_str() == Some("listening")));
            if listening {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "fake server never listened: {state}");
            thread::sleep(Duration::from_millis(20));
        }
        let (status, monitor) = call(&server.base, "GET", "/api/monitor", None);
        assert_eq!(status, 200, "{monitor}");
        assert_eq!(monitor["context"]["reported"], false, "{monitor}");
        assert_eq!(monitor["running_engines"].as_array().unwrap().len(), 0, "{monitor}");
        assert!(monitor["loaded_model"].is_null(), "{monitor}");
        assert!(
            monitor["context"]["note"].as_str().unwrap().contains("No Jarvis engine is running"),
            "{monitor}"
        );
        // The death is also visible in engine state afterwards.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (_, state) = call(&server.base, "GET", "/api/state", None);
            if state["engine"]["state"] != "running" {
                assert!(state["engine"]["pid"].is_null(), "{state}");
                break;
            }
            assert!(std::time::Instant::now() < deadline, "engine still reported running: {state}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn downloading_a_model_already_imported_from_another_folder_is_refused() {
        let server = start_test_server(None);
        let outside = tempfile::tempdir().unwrap();
        let file = outside.path().join("LFM3-1.7B-Q4_K_M.gguf");
        std::fs::write(&file, fake_gguf(2)).unwrap();
        let body = json!({"folder": outside.path().display().to_string(), "paths": [file.display().to_string()]});
        let (status, value) = call(&server.base, "POST", "/api/import", Some(body.clone()));
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["count"], 1);
        // Importing the same file again does not make a second list entry.
        let (status, again) = call(&server.base, "POST", "/api/import", Some(body));
        assert_eq!(status, 200, "{again}");
        assert_eq!(again["count"], 0);

        let (status, error) = call(&server.base, "POST", "/api/models/lfm3-1.7b/download", None);
        assert_eq!(status, 400, "{error}");
        let text = error["error"].as_str().unwrap();
        assert!(text.contains("already in your models list from"), "{text}");
        assert!(text.contains("Forget it"), "{text}");
        // No duplicate copy was started in the models folder.
        let models_dir = server.state.models_dir();
        assert!(!models_dir.join("LFM3-1.7B-Q4_K_M.gguf").exists());
        let (_, jobs) = call(&server.base, "GET", "/api/downloads", None);
        assert!(jobs["jobs"].as_array().unwrap().is_empty(), "{jobs}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        let lfm = state["models"].as_array().unwrap().iter().find(|m| m["id"] == "lfm3-1.7b").unwrap();
        assert_eq!(lfm["detected"]["imported"], true);
        assert_eq!(lfm["detected"]["in_models_folder"], false);
    }

    #[test]
    fn first_run_setup_skip_keeps_defaults_and_never_reopens() {
        let server = start_test_server(None);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["setup"]["needed"], true);
        assert_eq!(state["setup"]["completed"], false);
        assert_eq!(state["echo"]["enabled"], false);
        assert_eq!(state["settings"]["echo"]["enabled"], false);
        assert_eq!(state["brains"]["main"], "lfm3-1.7b");
        assert_eq!(state["brains"]["bigger"], "gemma4-12b");
        let fresh: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(fresh["echo"]["enabled"], false);
        assert_eq!(fresh["setup"]["completed"], false);

        let (status, value) = call(&server.base, "POST", "/api/setup/complete", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["setup"]["completed"], true);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["setup"]["needed"], false);
        assert_eq!(state["setup"]["completed"], true);
        assert_eq!(state["brains"]["main"], "lfm3-1.7b");
        assert_eq!(state["brains"]["bigger"], "gemma4-12b");
        assert_eq!(state["echo"]["enabled"], false);
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["setup"]["completed"], true);
    }

    #[test]
    fn setup_start_claims_the_wizard_so_a_second_window_cannot_start_it() {
        let server = start_test_server(None);
        let (status, value) = call(&server.base, "POST", "/api/setup/start", Some(json!({"model": "lfm3-1.7b"})));
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["model"]["id"], "lfm3-1.7b");
        assert_eq!(value["model_ready"], false);
        assert_eq!(value["engine_installed"], false);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["setup"]["needed"], false);
        assert_eq!(state["setup"]["completed"], true);
        assert_eq!(state["brains"]["main"], "lfm3-1.7b");
        // A second window sees setup is done and cannot overwrite the choice.
        let (status, error) = call(&server.base, "POST", "/api/setup/start", Some(json!({"model": "gemma4-12b"})));
        assert_eq!(status, 409, "{error}");
        assert!(error["error"].as_str().unwrap().contains("already started"), "{error}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["brains"]["main"], "lfm3-1.7b");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["main_brain"], "lfm3-1.7b");
        assert_eq!(saved["setup"]["completed"], true);
    }

    #[test]
    fn cancelling_setup_halfway_stops_the_download_and_removes_the_partial_file() {
        let server = start_test_server_with(Arc::new(SlowClient), None);
        let (status, value) = call(&server.base, "POST", "/api/setup/start", Some(json!({"model": "lfm3-1.7b"})));
        assert_eq!(status, 200, "{value}");
        let (status, value) = call(&server.base, "POST", "/api/models/lfm3-1.7b/download", None);
        assert_eq!(status, 200, "{value}");
        // Wait until the partial file is being written.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (_, jobs) = call(&server.base, "GET", "/api/downloads", None);
            let job = jobs["jobs"].as_array().unwrap().iter().find(|j| j["engine_id"] == "lfm3-1.7b").cloned();
            if let Some(job) = job {
                if job["bytes"].as_u64().unwrap_or(0) > 0 {
                    break;
                }
            }
            assert!(std::time::Instant::now() < deadline, "download never started: {jobs}");
            thread::sleep(Duration::from_millis(15));
        }
        let (status, value) = call(&server.base, "POST", "/api/setup/cancel", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["cancelled"], 1, "{value}");
        assert_eq!(value["setup"]["completed"], true);
        let job = wait_job_done(&server.base, "lfm3-1.7b");
        assert_eq!(job.phase, "cancelled", "{job:?}");
        assert!(job.message.contains("partial file was removed"), "{}", job.message);
        let downloads = server.state.models_dir().join("downloads");
        let leftovers: Vec<_> = std::fs::read_dir(&downloads).map(|dir| dir.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        assert!(leftovers.is_empty(), "leftover files: {leftovers:?}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["setup"]["needed"], false);
        assert_eq!(state["brains"]["main"], "lfm3-1.7b");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["setup"]["completed"], true);
        assert_eq!(saved["main_brain"], "lfm3-1.7b");
    }

    #[test]
    fn settings_page_and_host_writes_keep_each_others_values() {
        use settings::{SettingValue, SettingsBackend};
        let server = start_test_server(None);
        // Host loads its own copy of the settings file, then writes performance.mode.
        let (mut host, _) = crate::backend::JarvisBackend::load(Some(&server.state.paths.config_file))
            .unwrap();
        host.write(
            "performance.mode",
            &SettingValue::String("saver".into()),
            false,
        )
        .unwrap();
        // The settings page already had its old copy in memory; saving the pet
        // must not drop the host's new value.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/pet/settings",
            Some(json!({"enabled": true, "pet": "owl", "size": 3})),
        );
        assert_eq!(status, 200, "{value}");
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(&server.state.paths.config_file).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["pet"]["pet"], "owl", "{saved}");
        assert_eq!(saved["legacy_lyfeos"]["performance.mode"], "saver", "{saved}");

        // Now the settings page saves engine options; the host's stale backend
        // writes performance.mode again and must keep the new engine port.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9955, "context_tokens": 8192, "threads": null, "gpu_device": null})),
        );
        assert_eq!(status, 200, "{value}");
        host.write(
            "performance.mode",
            &SettingValue::String("gaming".into()),
            false,
        )
        .unwrap();
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(&server.state.paths.config_file).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["engine"]["port"], 9955, "{saved}");
        assert_eq!(saved["pet"]["pet"], "owl", "{saved}");
        assert_eq!(saved["pet"]["size"], 3, "{saved}");
        assert_eq!(saved["legacy_lyfeos"]["performance.mode"], "gaming", "{saved}");
    }

    #[test]
    fn echo_switch_is_off_by_default_and_requires_a_downloaded_main_brain() {
        let server = start_test_server(None);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["echo"]["enabled"], false);
        // The default brain has no model file yet.
        let (status, error) = call(&server.base, "POST", "/api/echo/settings", Some(json!({"enabled": true})));
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("not in the models folder"), "{error}");
        // No brain picked at all.
        update_settings(&server.state, |settings| {
            settings.main_brain = String::new();
            Ok(())
        })
        .unwrap();
        let (status, error) = call(&server.base, "POST", "/api/echo/settings", Some(json!({"enabled": true})));
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("no brain picked"), "{error}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["echo"]["enabled"], false);

        update_settings(&server.state, |settings| {
            settings.main_brain = "lfm3-1.7b".to_string();
            Ok(())
        })
        .unwrap();
        let models_dir = server.state.models_dir();
        std::fs::create_dir_all(&models_dir).unwrap();
        std::fs::write(models_dir.join("LFM3-1.7B-custom.gguf"), fake_gguf(2)).unwrap();
        let (status, value) = call(&server.base, "POST", "/api/echo/settings", Some(json!({"enabled": true})));
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["echo"]["enabled"], true);
        assert!(value["message"].as_str().unwrap().contains("LFM 3 1.7B"), "{value}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["echo"]["enabled"], true);
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["echo"]["enabled"], true);
        // Turning Echo off is always allowed, even if the file is gone.
        std::fs::remove_file(models_dir.join("LFM3-1.7B-custom.gguf")).unwrap();
        let (status, value) = call(&server.base, "POST", "/api/echo/settings", Some(json!({"enabled": false})));
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["echo"]["enabled"], false);
        let (status, error) = call(&server.base, "POST", "/api/echo/settings", Some(json!({"enabled": "yes"})));
        assert_eq!(status, 400, "{error}");
    }

    #[test]
    fn echo_job_cards_list_and_undo_only_what_is_possible() {
        let server = start_test_server(None);
        let (status, value) = call(&server.base, "GET", "/api/echo/jobs", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["jobs"].as_array().unwrap().len(), 0);
        let undoable = crate::echo_jobs::record(
            &server.state.paths.echo_jobs,
            crate::echo_jobs::EchoJob {
                id: 0,
                task_id: 41,
                title: "Filled the form".into(),
                at_ms: 1_000,
                actions: vec!["Clicked \"Name\"".into(), "Typed \"Nate\"".into()],
                undo: "available".into(),
                undo_note: "This clears the typed text.".into(),
                undone: false,
            },
        )
        .unwrap();
        let stays = crate::echo_jobs::record(
            &server.state.paths.echo_jobs,
            crate::echo_jobs::EchoJob {
                id: 0,
                task_id: 42,
                title: "Opened Notepad".into(),
                at_ms: 2_000,
                actions: vec!["Opened \"Notepad\"".into()],
                undo: "cannot".into(),
                undo_note: "cannot undo this one: I opened Notepad.".into(),
                undone: false,
            },
        )
        .unwrap();
        let (status, value) = call(&server.base, "GET", "/api/echo/jobs", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["jobs"].as_array().unwrap().len(), 2);
        assert_eq!(value["jobs"][0]["title"], "Filled the form");

        let (status, error) = call(
            &server.base,
            "POST",
            "/api/echo/jobs/undo",
            Some(json!({"id": stays.id})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(
            error["error"].as_str().unwrap().contains("cannot undo this one"),
            "{error}"
        );
        let (status, _) = call(
            &server.base,
            "POST",
            "/api/echo/jobs/undo",
            Some(json!({"id": 9999})),
        );
        assert_eq!(status, 404);

        // No agent is running at this endpoint yet.
        *server.state.echo_endpoint.lock().unwrap() = server._dir.path().join("missing.json");
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/echo/jobs/undo",
            Some(json!({"id": undoable.id})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().starts_with("cannot undo this one"), "{error}");

        // A fake desktop agent endpoint answers the control request.
        let endpoint = server._dir.path().join("control.json");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(
            &endpoint,
            serde_json::json!({"port": port, "token": "fake-token"}).to_string(),
        )
        .unwrap();
        *server.state.echo_endpoint.lock().unwrap() = endpoint;
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(&stream), &mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["op"], "undo_job");
            assert_eq!(request["id"], 41);
            assert_eq!(request["token"], "fake-token");
            std::io::Write::write_all(
                &mut stream,
                b"{\"value\":{\"undo\":\"sent\",\"message\":\"This clears the typed text.\"}}\n",
            )
            .unwrap();
        });
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/echo/jobs/undo",
            Some(json!({"id": undoable.id})),
        );
        worker.join().unwrap();
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["message"], "This clears the typed text.");
        let (_, jobs) = call(&server.base, "GET", "/api/echo/jobs", None);
        assert_eq!(jobs["jobs"][0]["undone"], true);
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/echo/jobs/undo",
            Some(json!({"id": undoable.id})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("already undone"), "{error}");
    }

    #[test]
    fn two_settings_screens_see_each_others_saves() {
        let server = start_test_server(None);
        let paths = server.state.paths.clone();
        let second_state = AppState::with_services(
            paths.clone(),
            Arc::new(FakeSource {
                llama: fake_releases(),
            }),
            Arc::new(FailingClient),
            Arc::new(FakeAutostart::default()),
            Arc::new(FakeUpdates::newer()),
        )
        .unwrap();
        let (second_base, _) = spawn_server(Arc::clone(&second_state), "127.0.0.1:0").unwrap();

        // Screen one saves the pet; screen two has not saved or reloaded yet.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/pet/settings",
            Some(json!({"enabled": true, "pet": "owl", "size": 3})),
        );
        assert_eq!(status, 200, "{value}");
        let (_, state) = call(&second_base, "GET", "/api/state", None);
        assert_eq!(state["pet"]["pet"], "owl", "{state}");
        assert_eq!(state["pet"]["size"], 3, "{state}");

        // Screen two saves quiet hours; screen one sees them and keeps the pet.
        let (status, value) = call(
            &second_base,
            "POST",
            "/api/quiet-hours",
            Some(json!({"enabled": true, "start": "22:00", "end": "07:00"})),
        );
        assert_eq!(status, 200, "{value}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["settings"]["quiet_hours"]["enabled"], true, "{state}");
        assert_eq!(state["pet"]["pet"], "owl", "{state}");

        // A later save from either screen must keep the other screen's values.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/watchdog",
            Some(json!({"enabled": false})),
        );
        assert_eq!(status, 200, "{value}");
        let (status, value) = call(
            &second_base,
            "POST",
            "/api/pet/settings",
            Some(json!({"enabled": true, "pet": "panda", "size": 2})),
        );
        assert_eq!(status, 200, "{value}");
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(&paths.config_file).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["pet"]["pet"], "panda");
        assert_eq!(saved["quiet_hours"]["enabled"], true);
        assert_eq!(saved["watchdog"]["enabled"], false);
    }

    #[test]
    fn quit_stops_echo_task_before_exit_and_a_missing_agent_is_ignored() {
        let server = start_test_server(None);
        let endpoint = server._dir.path().join("control-8765.json");
        *server.state.echo_endpoint.lock().unwrap() = endpoint.clone();
        // No agent running is normal and must not panic or block quit.
        server.state.stop_for_quit();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(
            &endpoint,
            serde_json::json!({"port": port, "token": "quit-token"}).to_string(),
        )
        .unwrap();
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(&stream), &mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["op"], "stop");
            assert_eq!(request["token"], "quit-token");
            std::io::Write::write_all(&mut stream, b"{\"value\":{\"stopped\":true}}\n").unwrap();
        });
        server.state.stop_for_quit();
        worker.join().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn engine_that_dies_during_a_download_restarts_only_after_the_download_ends() {
        let server = start_test_server_with(Arc::new(SlowClient), None);
        // A port no other test uses: tests in this binary run in parallel.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 19957, "context_tokens": 8192, "threads": null, "gpu_device": null})),
        );
        assert_eq!(status, 200, "{value}");
        let runs = server._dir.path().join("download-watchdog-runs.txt");
        let script = format!(
            "#!/bin/sh\necho run >> '{}'\nsleep 1\nexit 3\n",
            runs.display()
        );
        install_fake_llama(&server, &script);
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        wait_engine_running(&server.base);
        let first_pid = server.state.engines.llama().status().pid;

        let (_, release) = call(&server.base, "GET", "/api/engines/llama.cpp/release", None);
        let asset = release["release"]["variants"][0]["asset_name"]
            .as_str()
            .unwrap()
            .to_string();
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engines/llama.cpp/download",
            Some(json!({"asset_name": asset})),
        );
        assert_eq!(status, 200, "{value}");

        // The fake engine exits while the slow download is still active.
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        while server.state.engines.llama().status().pid.is_some() {
            assert!(std::time::Instant::now() < deadline, "fake engine never exited");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(server.state.downloads.has_active(), "download was not active at engine exit");
        assert!(server.state.watchdog_tick().is_empty(), "watchdog restarted an engine during a download");
        assert_eq!(server.state.engines.llama().status().pid, None);
        assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 1);

        // Once the download ends, the recorded exit gets its one restart.
        let job = wait_job_done(&server.base, "llama.cpp");
        assert_eq!(job.phase, "error");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut events = Vec::new();
        while std::time::Instant::now() < deadline {
            events = server.state.watchdog_tick();
            if !events.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            events.iter().any(|line| line.contains("restarted once")),
            "watchdog never restarted the engine after the download: {events:?}"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::fs::read_to_string(&runs).map(|text| text.lines().count()).unwrap_or(0) < 2 {
            assert!(std::time::Instant::now() < deadline, "engine was not launched again");
            thread::sleep(Duration::from_millis(20));
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = server.state.engines.llama().status();
            if status.pid.is_some() && status.pid != first_pid {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "engine never came back: {status:?}");
            thread::sleep(Duration::from_millis(20));
        }
        let _ = server.state.engines.llama().stop();
    }

    #[cfg(unix)]
    #[test]
    fn saving_settings_while_an_engine_starts_waits_for_the_start() {
        let server = start_test_server(None);
        install_fake_llama(&server, "#!/bin/sh\nexec sleep 5\n");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        *server.state.start_pause.lock().unwrap() = Some(StartPause {
            entered: entered_tx,
            release: release_rx,
        });
        let base = server.base.clone();
        let start_thread = thread::spawn(move || call(&base, "POST", "/api/engine/start", None));
        entered_rx.recv_timeout(Duration::from_secs(5)).expect("start did not reach spawn");

        // While start holds the settings lock, a save must wait instead of
        // landing between the snapshot and the engine launch.
        let base = server.base.clone();
        let (saved_tx, saved_rx) = std::sync::mpsc::channel();
        let save_thread = thread::spawn(move || {
            let result = call(
                &base,
                "POST",
                "/api/engine/settings",
                Some(json!({"port": 9955, "context_tokens": 8192, "threads": null, "gpu_device": null})),
            );
            let _ = saved_tx.send(result);
        });
        assert!(
            saved_rx.recv_timeout(Duration::from_millis(250)).is_err(),
            "settings save finished while engine start held the settings lock"
        );
        release_tx.send(()).unwrap();
        let (status, value) = start_thread.join().unwrap();
        assert_eq!(status, 200, "{value}");
        let (status, value) = saved_rx.recv_timeout(Duration::from_secs(5)).expect("save did not finish after start");
        assert_eq!(status, 200, "{value}");
        save_thread.join().unwrap();
        wait_engine_running(&server.base);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["settings"]["engine"]["port"], 9955);
        // The start that ran first uses the old port; the saved port applies
        // to the next start. No half-old, half-new launch happened.
        assert!(state["engine"]["endpoint"].as_str().unwrap().contains(":9931"), "{state}");
        let log = state["engine"]["log_tail"].as_array().unwrap();
        assert!(log.iter().any(|line| line.as_str().unwrap().contains("on 127.0.0.1:9931")), "{state}");
        let (status, value) = call(&server.base, "POST", "/api/engine/stop", None);
        assert_eq!(status, 200, "{value}");
    }

    #[test]
    fn startup_switch_is_saved_and_applied_to_the_entry_and_readonly_settings_are_safe() {
        let server = start_test_server(None);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["startup"]["enabled"], false);
        assert_eq!(state["startup"]["entry"], "fake Start-up entry");

        let (status, value) = call(&server.base, "POST", "/api/startup", Some(json!({"enabled": true})));
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["startup"]["enabled"], true);
        assert_eq!(*server.autostart.calls.lock().unwrap(), vec![true]);
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(&server.state.paths.config_file).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["startup"]["enabled"], true);

        let (status, value) = call(&server.base, "POST", "/api/startup", Some(json!({"enabled": false})));
        assert_eq!(status, 200, "{value}");
        assert_eq!(*server.autostart.calls.lock().unwrap(), vec![true, false]);

        // An OS failure rolls the setting back and reports why.
        server.autostart.fail.store(true, std::sync::atomic::Ordering::SeqCst);
        let (status, error) = call(&server.base, "POST", "/api/startup", Some(json!({"enabled": true})));
        assert_eq!(status, 500, "{error}");
        assert!(error["error"].as_str().unwrap().contains("simulated Start-up entry failure"), "{error}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["startup"]["enabled"], false);
        server.autostart.fail.store(false, std::sync::atomic::Ordering::SeqCst);

        // A read-only settings file refuses the change before touching the entry.
        let file = &server.state.paths.config_file;
        let mut permissions = std::fs::metadata(file).unwrap().permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o444);
        }
        #[cfg(windows)]
        {
            permissions.set_readonly(true);
        }
        std::fs::set_permissions(file, permissions).unwrap();
        let before = server.autostart.calls.lock().unwrap().len();
        let (status, error) = call(&server.base, "POST", "/api/startup", Some(json!({"enabled": true})));
        assert_eq!(status, 500, "{error}");
        let message = error["error"].as_str().unwrap();
        assert!(message.contains("read-only"), "{message}");
        assert_eq!(server.autostart.calls.lock().unwrap().len(), before);
        let (status, _) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200, "server must still answer with a read-only settings file");
        // Restore write permission for tempdir cleanup.
        let mut permissions = std::fs::metadata(file).unwrap().permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(0o644);
        }
        #[cfg(windows)]
        {
            permissions.set_readonly(false);
        }
        std::fs::set_permissions(file, permissions).unwrap();
    }

    #[test]
    fn finished_download_publishes_one_pill_notice() {
        let server = start_test_server(None);
        server.state.downloads.mark_done_for_test(crate::download::DownloadJob {
            engine_id: "qwen3-0.6b".to_string(),
            kind: crate::download::DownloadKind::Model,
            engine_name: "Qwen3 0.6B".to_string(),
            tag: "test".to_string(),
            asset_name: "Qwen3-0.6B-Q4_K_M.gguf".to_string(),
            url: "https://example.invalid/model".to_string(),
            digest: None,
            size: 10,
            phase: "done".to_string(),
            bytes: 10,
            total: 10,
            percent: 100.0,
            message: "Downloaded.".to_string(),
            broken_file_removed: false,
            can_retry: false,
            install_path: None,
        });
        server.state.notify_finished_downloads();
        server.state.notify_finished_downloads();
        let notices = std::fs::read_to_string(&server.state.paths.pill_events).unwrap();
        assert_eq!(notices.matches("Qwen3 0.6B downloaded").count(), 1, "{notices}");
    }

    #[test]
    fn quiet_hours_are_off_by_default_and_save_with_validation() {
        let server = start_test_server(None);
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200);
        assert_eq!(state["quiet_hours"]["enabled"], false);
        assert_eq!(state["quiet_hours"]["start"], "22:00");
        assert_eq!(state["quiet_hours"]["end"], "07:00");
        assert_eq!(state["settings"]["quiet_hours"]["enabled"], false);

        let (status, value) = call(
            &server.base,
            "POST",
            "/api/quiet-hours",
            Some(json!({"enabled": true, "start": "23:15", "end": "06:45"})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["quiet_hours"]["enabled"], true);
        assert_eq!(value["quiet_hours"]["start"], "23:15");
        assert_eq!(value["quiet_hours"]["end"], "06:45");
        assert_eq!(
            value["message"],
            "Quiet hours are on: from 23:15 to 06:45. Jarvis does not speak and the pill dims during this window."
        );
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["quiet_hours"]["start"], "23:15");
        assert_eq!(state["settings"]["quiet_hours"]["end"], "06:45");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["quiet_hours"]["enabled"], true);
        assert_eq!(saved["quiet_hours"]["start"], "23:15");

        let (status, error) = call(
            &server.base,
            "POST",
            "/api/quiet-hours",
            Some(json!({"enabled": true, "start": "25:00", "end": "07:00"})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("22:00"));
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/quiet-hours",
            Some(json!({"enabled": true, "start": "08:00", "end": "08:00"})),
        );
        assert_eq!(status, 400, "{error}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["quiet_hours"]["start"], "23:15", "bad input leaves the saved window alone");

        let (status, value) = call(
            &server.base,
            "POST",
            "/api/quiet-hours",
            Some(json!({"enabled": false, "start": "23:15", "end": "06:45"})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["quiet_hours"]["enabled"], false);
        assert_eq!(value["message"], "Quiet hours are off. Jarvis speaks at all times.");
    }

    #[test]
    fn watchdog_waits_for_the_settings_listener_to_bind() {
        let server = start_test_server(None);
        let blocker = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = blocker.local_addr().unwrap().port();
        let error = start_server(Arc::clone(&server.state), "127.0.0.1", port).unwrap_err();
        assert!(error.contains("Cannot listen"), "{error}");
        assert!(
            !server
                .state
                .watchdog_started
                .load(std::sync::atomic::Ordering::SeqCst),
            "the watchdog started although the settings port was already in use"
        );
        drop(blocker);
        let (base, _) = start_server(Arc::clone(&server.state), "127.0.0.1", port).unwrap();
        assert!(
            server
                .state
                .watchdog_started
                .load(std::sync::atomic::Ordering::SeqCst),
            "the watchdog did not start after the bind succeeded"
        );
        let (status, value) = call(&base, "GET", "/api/state", None);
        assert_eq!(status, 200, "{value}");
    }

    #[test]
    fn watchdog_setting_is_on_by_default_and_saves() {
        let server = start_test_server(None);
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200, "{state}");
        assert_eq!(state["watchdog"]["enabled"], true);
        assert_eq!(state["settings"]["watchdog"]["enabled"], true);

        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/watchdog",
            Some(json!({"enabled": false})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["watchdog"]["enabled"], false);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["settings"]["watchdog"]["enabled"], false);
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(&server.state.paths.config_file).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["watchdog"]["enabled"], false);

        let (status, _) = call(
            &server.base,
            "POST",
            "/api/engine/watchdog",
            Some(json!({"enabled": "nope"})),
        );
        assert_eq!(status, 400);
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/watchdog",
            Some(json!({"enabled": true})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["watchdog"]["enabled"], true);
    }

    #[cfg(unix)]
    #[test]
    fn watchdog_restarts_once_publishes_pill_text_and_stops_on_repeat_crash() {
        let server = start_test_server(None);
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 19949, "context_tokens": 8192, "threads": null, "gpu_device": null})),
        );
        assert_eq!(status, 200, "{value}");
        let runs = server._dir.path().join("watchdog-runs.txt");
        let script = format!(
            "#!/bin/sh\necho run >> '{}'\nexit 5\n",
            runs.display()
        );
        install_fake_llama(&server, &script);
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        let wait_runs = |want: usize| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let count = std::fs::read_to_string(&runs)
                    .map(|text| text.lines().count())
                    .unwrap_or(0);
                if count >= want {
                    return count;
                }
                assert!(std::time::Instant::now() < deadline, "only {count} runs, wanted {want}");
                thread::sleep(Duration::from_millis(20));
            }
        };
        wait_runs(1);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut restarted = false;
        while std::time::Instant::now() < deadline {
            if !server.state.watchdog_tick().is_empty() {
                restarted = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(restarted, "watchdog never reported a restart");
        wait_runs(2);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut stopped = false;
        while std::time::Instant::now() < deadline {
            if server
                .state
                .watchdog_tick()
                .iter()
                .any(|line| line.contains("keeps crashing"))
            {
                stopped = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(stopped, "watchdog never stopped after the second crash");
        thread::sleep(Duration::from_millis(100));
        assert!(server.state.watchdog_tick().is_empty());
        assert_eq!(std::fs::read_to_string(&runs).unwrap().lines().count(), 2);

        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["engine"]["state"], "failed", "{state}");
        let log = state["engine"]["log_tail"].as_array().unwrap();
        assert!(log.iter().any(|line| line.as_str().unwrap_or("").contains("Restarting it once")), "{state}");
        assert!(log.iter().any(|line| line.as_str().unwrap_or("").contains("stopped restarting")), "{state}");
        let notices = std::fs::read_to_string(&server.state.paths.pill_events).unwrap();
        assert!(notices.contains("llama.cpp restarted once"), "{notices}");
        assert!(notices.contains("llama.cpp keeps crashing"), "{notices}");
    }

    #[test]
    fn about_lists_version_commit_engine_model_paths_and_update_link() {
        let server = start_test_server(None);
        let (status, about) = call(&server.base, "GET", "/api/about", None);
        assert_eq!(status, 200, "{about}");
        assert_eq!(about["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(about["release"], env!("JARVIS_RELEASE"));
        assert_eq!(
            check_about_identity(
                about["version"].as_str().unwrap(),
                about["release"].as_str().unwrap(),
                about["commit"].as_str().unwrap(),
            ),
            Ok(())
        );
        assert!(!about["release"].as_str().unwrap().is_empty());
        assert!(!about["commit"].as_str().unwrap().is_empty());
        assert_eq!(about["engine"], "llama.cpp (stopped)");
        assert!(about["model"].as_str().unwrap().contains("not loaded"), "{about}");
        assert!(about["settings_file"].as_str().unwrap().ends_with("settings.json"), "{about}");
        assert!(about["models_dir"].as_str().unwrap().contains("models"), "{about}");
        assert_eq!(about["startup_entry"], "fake Start-up entry");
        assert_eq!(about["releases_url"], update::RELEASES_URL);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["about"]["version"], about["version"]);

        let (status, info) = call(&server.base, "POST", "/api/updates/check", None);
        assert_eq!(status, 200, "{info}");
        assert_eq!(info["current_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(info["latest_version"], "9.9.9");
        assert_eq!(info["update_available"], true);
        assert_eq!(info["download_url"], "https://github.com/heylyfe/JARVIS/releases/tag/v9.9.9");
        assert!(info["note"].as_str().unwrap().contains("does not update itself"), "{info}");

    }

    #[test]
    fn about_identity_version_tag_and_commit_do_not_drift() {
        let version = env!("CARGO_PKG_VERSION");
        let release = env!("JARVIS_RELEASE");
        let commit = env!("JARVIS_COMMIT");
        check_about_identity(version, release, commit).unwrap();
        if release == LOCAL_BUILD_LABEL {
            assert_eq!(release, "local build (not from a release)");
        } else {
            assert_eq!(release, format!("v{version}"));
        }

        assert_eq!(
            check_about_identity("0.2.0", "v0.3.3", "08a9755"),
            Err("release \"v0.3.3\" does not match crate version \"0.2.0\" (expected \"v0.2.0\")".to_string())
        );
        assert_eq!(check_about_identity("0.3.3", "v0.3.3", "08a9755"), Ok(()));
        assert_eq!(check_about_identity("0.3.3", LOCAL_BUILD_LABEL, "08a9755"), Ok(()));
        assert_eq!(check_about_identity("0.3.3", LOCAL_BUILD_LABEL, "unknown"), Ok(()));
        assert!(check_about_identity("0.3.3", "v0.3.2", "08a9755").is_err());
        assert!(check_about_identity("0.3.3", "v0.3.3", "not-a-sha").is_err());
        assert!(check_about_identity("0.3.3", LOCAL_BUILD_LABEL, "not-a-sha").is_err());
    }

    #[test]
    fn every_jarvis_app_crate_has_the_same_version() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let apps_dir = manifest_dir.parent().expect("apps directory");
        let version = env!("CARGO_PKG_VERSION");
        for app in ["jarvis-settings", "jarvis-window", "jarvis-host", "jarvis-pill"] {
            let manifest = apps_dir.join(app).join("Cargo.toml");
            let text = std::fs::read_to_string(&manifest)
                .unwrap_or_else(|error| panic!("cannot read {}: {error}", manifest.display()));
            let line = text
                .lines()
                .find(|line| line.starts_with("version = "))
                .unwrap_or_else(|| panic!("no package version in {}", manifest.display()));
            assert_eq!(
                line.trim(),
                format!("version = \"{version}\""),
                "{app} must match jarvis-settings"
            );
        }
    }

    #[test]
    fn focus_endpoint_calls_the_window_focus_handler_and_reports_when_absent() {
        let server = start_test_server(None);
        let (status, value) = call(&server.base, "POST", "/api/window/focus", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["window"], false);

        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hit = Arc::clone(&count);
        server.state.set_focus_handler(Some(Box::new(move || {
            hit.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })));
        let (status, value) = call(&server.base, "POST", "/api/window/focus", None);
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["window"], true);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);

        // A second launch uses the same probe: it finds the first server and
        // asks its window to focus instead of binding a second one.
        let port = server
            .base
            .rsplit(':')
            .next()
            .unwrap()
            .trim_end_matches('/')
            .parse::<u16>()
            .unwrap();
        let existing = crate::app::find_existing("127.0.0.1", port).expect("existing server not found");
        assert!(existing.window_focused);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[cfg(unix)]
    #[test]
    fn quit_stops_a_running_engine_before_exit() {
        let server = start_test_server(None);
        let probe = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let free_port = probe.local_addr().unwrap().port();
        drop(probe);
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": free_port, "context_tokens": 8192, "threads": null, "gpu_device": null})),
        );
        assert_eq!(status, 200, "{value}");
        install_fake_llama(&server, "#!/bin/sh\nexec sleep 30\n");
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        wait_engine_running(&server.base);
        let stopped = server.state.stop_running_engines().unwrap();
        assert_eq!(stopped, vec!["llama.cpp".to_string()]);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["engine"]["state"], "stopped");
        // Nothing is left to stop on a second quit.
        assert!(server.state.stop_running_engines().unwrap().is_empty());
    }

    #[test]
    fn setup_start_saves_engine_model_and_quant() {
        let server = start_test_server(None);
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/setup/start",
            Some(json!({"engine": "strata", "model": "lfm3-1.7b", "quant": "Q4_K_M"})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["engine"]["id"], "strata");
        assert_eq!(value["model"]["id"], "lfm3-1.7b");
        assert_eq!(value["quant"]["quant"], "Q4_K_M");
        assert_eq!(value["quant"]["size_bytes"], 1_099_627_808);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["brains"]["main"], "lfm3-1.7b");
        assert_eq!(state["brains"]["main_quant"], "Q4_K_M");
        assert_eq!(state["active_engine"], "strata");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["active_engine"], "strata");
        assert_eq!(saved["main_quant"], "Q4_K_M");
        let lfm = state["models"].as_array().unwrap().iter().find(|m| m["id"] == "lfm3-1.7b").unwrap();
        assert_eq!(lfm["selected_quant"], "Q4_K_M", "snapshot keeps the chosen quant");

        // Invalid engine, quant or engine choice are refused without claiming setup.
        for (body, needle) in [
            (json!({"engine": "unsloth-studio", "model": "lfm3-1.7b"}), "not available in first-run setup"),
            (json!({"engine": "llama.cpp", "model": "lfm3-1.7b", "quant": "Q2_K"}), "has no Q2_K quant"),
            (json!({"engine": "nope", "model": "lfm3-1.7b"}), "Unknown engine"),
        ] {
            let fresh = start_test_server(None);
            let (status, error) = call(&fresh.base, "POST", "/api/setup/start", Some(body));
            assert_eq!(status, 400, "{error}");
            assert!(error["error"].as_str().unwrap().contains(needle), "{error}");
            let (state_status, fresh_state) = call(&fresh.base, "GET", "/api/state", None);
            assert_eq!(state_status, 200, "{fresh_state}");
            assert_eq!(
                fresh_state["setup"]["needed"], true,
                "failed start must not claim setup: {fresh_state}"
            );
        }
    }

    #[test]
    fn snapshot_lists_real_quants_and_engine_options_are_saved() {
        let server = start_test_server(None);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        let models = state["models"].as_array().unwrap();
        let lfm = models.iter().find(|m| m["id"] == "lfm3-1.7b").unwrap();
        let quants = lfm["quants"].as_array().unwrap();
        assert_eq!(quants.len(), 5);
        let default = quants.iter().find(|q| q["quant"] == "Q8_0").unwrap();
        assert_eq!(default["recommended"], true);
        assert_eq!(default["file"], "LFM3-1.7B-Q8_0.gguf");
        assert_eq!(default["size_bytes"], 1_846_238_496);
        assert_eq!(default["sha256"], "8f6b24182258205e9e01e21f1f24a1f208c1e8115578825d202ce39976af20b6");
        assert_eq!(lfm["quant"], "Q8_0");
        assert_eq!(lfm["size_bytes"], 1_846_238_496);
        let gemma = models.iter().find(|m| m["id"] == "gemma4-12b").unwrap();
        let gemma_quants = gemma["quants"].as_array().unwrap();
        assert_eq!(gemma_quants.len(), 1, "the 23.8 GB bf16 file is skipped");
        assert_eq!(gemma_quants[0]["quant"], "Q4_K");
        assert_eq!(gemma_quants[0]["size_bytes"], 7_381_382_240u64);
        assert_eq!(gemma_quants[0]["sha256"], "8cfe39c96b966b2bc99d908315404914e9128fb35e134ca36f1a199507d6da6b");
        let note = gemma_quants[0]["note"].as_str().unwrap();
        assert!(note.contains("16 GB") && note.contains("8 GB"), "{note}");

        // Engine options save and validate.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9950, "context_tokens": 16384, "threads": 6, "gpu_device": "Vulkan0", "kv_cache_type": "q8_0", "gpu_layers": 12})),
        );
        assert_eq!(status, 200, "{value}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["settings"]["engine"]["context_tokens"], 16384);
        assert_eq!(state["settings"]["engine"]["kv_cache_type"], "q8_0");
        assert_eq!(state["settings"]["engine"]["gpu_layers"], 12);
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["engine"]["kv_cache_type"], "q8_0");
        assert_eq!(saved["engine"]["gpu_layers"], 12);

        let (status, error) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9950, "context_tokens": 16384, "threads": 6, "gpu_device": null, "kv_cache_type": "int4", "gpu_layers": 12})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("kv_cache_type"), "{error}");
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9950, "context_tokens": 16384, "threads": 6, "gpu_device": null, "kv_cache_type": "f16", "gpu_layers": 1000})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("gpu_layers"), "{error}");
        // Empty gpu_layers saves Auto; zero is CPU.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9950, "context_tokens": 16384, "threads": 6, "gpu_device": null, "kv_cache_type": "q4_0", "gpu_layers": null})),
        );
        assert_eq!(status, 200, "{value}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["settings"]["engine"]["gpu_layers"], Value::Null);
        assert_eq!(state["settings"]["engine"]["kv_cache_type"], "q4_0");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9950, "context_tokens": 16384, "threads": 6, "gpu_device": null, "kv_cache_type": "f16", "gpu_layers": 0})),
        );
        assert_eq!(status, 200, "{value}");
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["settings"]["engine"]["gpu_layers"], 0);
    }

    #[test]
    fn pet_settings_are_saved_listed_and_notify_the_window() {
        let server = start_test_server(None);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        server.state.set_settings_changed_handler(Some(Box::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })));
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["pet"]["enabled"], true);
        assert_eq!(state["pet"]["pet"], "sunset");
        assert_eq!(state["pet"]["size"], 2);
        let pets = state["pets"].as_array().unwrap();
        assert_eq!(pets.len(), 15);
        for id in ["owl", "panda", "bunny", "turtle", "cat", "sunset"] {
            assert!(pets.iter().any(|pet| pet["id"] == id), "{id} missing from the pet picker");
        }
        let owl = pets.iter().find(|pet| pet["id"] == "owl").unwrap();
        assert_eq!(owl["idle"].as_array().unwrap().len(), 256);
        assert_eq!(owl["name"], "Hoot the owl");

        let (status, value) = call(
            &server.base,
            "POST",
            "/api/pet/settings",
            Some(json!({"enabled": true, "pet": "owl", "size": 3})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["pet"]["pet"], "owl");
        assert_eq!(value["pet"]["size"], 3);
        let message = value["message"].as_str().unwrap();
        assert!(message.starts_with("Pet saved: Hoot the owl, large size, reactions on."), "{message}");
        assert!(message.contains("Restart jarvis-host to apply the change to the wake pill."), "{message}");
        assert!(!message.contains("tray updates now"), "{message}");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&server.state.paths.config_file).unwrap()).unwrap();
        assert_eq!(saved["pet"]["enabled"], true);
        assert_eq!(saved["pet"]["pet"], "owl");
        assert_eq!(saved["pet"]["size"], 3);
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(state["pet"]["pet"], "owl");
        assert_eq!(state["settings"]["pet"]["size"], 3);

        // Turning it off saves an explicit off state with the chosen pet kept.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/pet/settings",
            Some(json!({"enabled": false, "pet": "panda", "size": 1})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["pet"]["enabled"], false);
        let message = value["message"].as_str().unwrap();
        assert!(message.starts_with("Pet saved: off."), "{message}");
        assert!(message.contains("Restart jarvis-host to apply the change to the wake pill."), "{message}");
        assert_eq!(server.state.pet_settings().companion(), "none");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);

        for body in [
            json!({"enabled": true, "pet": "dinosaur", "size": 2}),
            json!({"enabled": true, "pet": "owl", "size": 4}),
            json!({"enabled": "yes", "pet": "owl", "size": 2}),
            json!({"enabled": true, "pet": "owl"}),
        ] {
            let (status, error) = call(&server.base, "POST", "/api/pet/settings", Some(body));
            assert_eq!(status, 400, "{error}");
        }
        assert_eq!(server.state.pet_settings().pet, "panda", "bad requests change nothing");
    }

    #[cfg(unix)]
    #[test]
    fn engine_start_applies_saved_context_kv_cache_and_gpu_layers_flags() {
        let server = start_test_server(None);
        install_fake_llama(&server, "#!/bin/sh\necho \"args=$*\"\nexec sleep 30\n");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9931, "context_tokens": 4096, "threads": 2, "gpu_device": "Vulkan0", "kv_cache_type": "q8_0", "gpu_layers": 12})),
        );
        assert_eq!(status, 200, "{value}");
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        wait_engine_running(&server.base);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let line = loop {
            let (_, state) = call(&server.base, "GET", "/api/state", None);
            let found = state["engine"]["log_tail"]
                .as_array()
                .and_then(|log| {
                    log.iter()
                        .filter_map(|entry| entry.as_str())
                        .find(|line| line.contains("args="))
                        .map(str::to_string)
                });
            if let Some(line) = found {
                break line;
            }
            assert!(std::time::Instant::now() < deadline, "fake engine never printed its args: {state}");
            thread::sleep(Duration::from_millis(20));
        };
        for needle in [
            "--ctx-size 4096",
            "--cache-type-k q8_0",
            "--cache-type-v q8_0",
            "--device Vulkan0 --n-gpu-layers 12",
        ] {
            assert!(line.contains(needle), "missing {needle} in {line}");
        }
        let (status, value) = call(&server.base, "POST", "/api/engine/stop", None);
        assert_eq!(status, 200, "{value}");

        // GPU layers 0 is CPU: no device name, no offload.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/engine/settings",
            Some(json!({"port": 9931, "context_tokens": 4096, "threads": 2, "gpu_device": "Vulkan0", "kv_cache_type": "q4_0", "gpu_layers": 0})),
        );
        assert_eq!(status, 200, "{value}");
        let (status, value) = call(&server.base, "POST", "/api/engine/start", None);
        assert_eq!(status, 200, "{value}");
        wait_engine_running(&server.base);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let line = loop {
            let (_, state) = call(&server.base, "GET", "/api/state", None);
            let found = state["engine"]["log_tail"]
                .as_array()
                .and_then(|log| {
                    let tail: Vec<&str> = log.iter().filter_map(|entry| entry.as_str()).collect();
                    // The second start has its own args line; take the newest.
                    tail.iter().rev().find(|line| line.contains("args=")).map(|line| line.to_string())
                });
            if let Some(line) = found {
                break line;
            }
            assert!(std::time::Instant::now() < deadline, "fake engine never printed its args: {state}");
            thread::sleep(Duration::from_millis(20));
        };
        for needle in [
            "--ctx-size 4096",
            "--cache-type-k q4_0",
            "--device none --n-gpu-layers 0 --no-op-offload",
        ] {
            assert!(line.contains(needle), "missing {needle} in {line}");
        }
        let (_, state) = call(&server.base, "GET", "/api/state", None);
        assert!(
            state["engine"]["gpu_device"].is_null(),
            "CPU-only start must not report a stale GPU device: {state}"
        );
        let (status, value) = call(&server.base, "POST", "/api/engine/stop", None);
        assert_eq!(status, 200, "{value}");
    }

    #[test]
    fn model_download_accepts_a_chosen_quant_and_rejects_unknown_quants() {
        let server = start_test_server(None);
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/models/lfm3-1.7b/download",
            Some(json!({"quant": "Q2_K"})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("has no Q2_K quant"), "{error}");
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/models/gemma4-12b/download",
            Some(json!({"quant": "F16"})),
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("has no F16 quant"), "{error}");
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/models/lfm3-1.7b/download",
            Some(json!({"quant": "Q4_K_M"})),
        );
        assert_eq!(status, 200, "{value}");
        let job = wait_job_done(&server.base, "lfm3-1.7b");
        assert_eq!(job.asset_name, "LFM3-1.7B-Q4_K_M.gguf");
        assert!(job.message.contains("simulated network failure"), "{}", job.message);
    }

    #[test]
    fn speech_snapshot_lists_five_models_and_falls_back_to_tinyasr_until_nano_is_downloaded() {
        let server = start_test_server(None);
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200, "{state}");
        assert_eq!(state["speech_model"], "cohere-transcribe-2-nano");
        let speech = &state["speech"];
        assert_eq!(speech["model"], "cohere-transcribe-2-nano");
        assert_eq!(speech["uses"], "tinyasr");
        assert_eq!(speech["fallback"], true);
        assert!(speech["message"]
            .as_str()
            .unwrap()
            .contains("Cohere Transcribe 2 Nano is not downloaded yet"));
        let models = speech["models"].as_array().unwrap();
        assert_eq!(models.len(), 5);
        let ids: Vec<&str> = models.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            [
                "cohere-transcribe-2-nano",
                "cohere-transcribe-2",
                "qwen3-asr-1.7b",
                "parakeet-ultra",
                "tinyasr"
            ]
        );
        let nano = &models[0];
        assert_eq!(nano["selected"], true);
        assert_eq!(nano["downloaded"], false);
        assert_eq!(nano["size_text"], "528 MB");
        assert!(nano["url"]
            .as_str()
            .unwrap()
            .contains("e964315c3683c5c767418452ccce0819f455ac11"));
        let parakeet = &models[3];
        assert_eq!(parakeet["supports_language"], false);
        assert_eq!(parakeet["supports_french"], false);
        assert!(parakeet["note"].as_str().unwrap().contains("French"));
        let tiny = &models[4];
        assert_eq!(tiny["included"], true);
        assert_eq!(tiny["downloaded"], true);
        assert_eq!(tiny["size_text"], "Included");
        assert_eq!(speech["vad"]["file"], "silero-vad-v6.2-F32.gguf");
        assert_eq!(speech["vad"]["size_bytes"], 1_241_056);
    }

    #[test]
    fn choosing_tinyasr_has_no_fallback_and_choosing_half_a_model_falls_back_with_plain_words() {
        let server = start_test_server(None);
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/speech",
            Some(json!({"model": "tinyasr"})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["speech"]["uses"], "tinyasr");
        assert_eq!(value["speech"]["fallback"], false);
        assert_eq!(value["speech"]["message"], Value::Null);

        // An unknown id is rejected and the saved choice stays.
        let (status, _) = call(
            &server.base,
            "POST",
            "/api/speech",
            Some(json!({"model": "nope"})),
        );
        assert_eq!(status, 400);

        // Pick Parakeet, then leave a half-downloaded file behind.
        let (status, _) = call(
            &server.base,
            "POST",
            "/api/speech",
            Some(json!({"model": "parakeet-ultra"})),
        );
        assert_eq!(status, 200);
        let models_dir = server.state.models_dir();
        let path = catalog::speech_model_path(
            &models_dir,
            catalog::speech_model("parakeet-ultra").unwrap(),
        )
        .unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![0u8; 10]).unwrap();
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200);
        assert_eq!(state["speech"]["uses"], "tinyasr");
        assert_eq!(state["speech"]["fallback"], true);
        let note = state["speech"]["message"].as_str().unwrap();
        assert!(note.contains("incomplete or damaged"), "{note}");
        assert!(note.contains("TinyASR"), "{note}");

        // Remove deletes the broken file. The choice stays, so the note turns
        // into "not downloaded yet" and JARVIS still uses TinyASR.
        let (status, removed) = call(
            &server.base,
            "POST",
            "/api/speech/remove",
            Some(json!({"model": "parakeet-ultra"})),
        );
        assert_eq!(status, 200, "{removed}");
        assert!(!path.exists());
        assert_eq!(removed["speech"]["uses"], "tinyasr");
        assert!(removed["speech"]["message"]
            .as_str()
            .unwrap()
            .contains("not downloaded yet"));
        // The choice survives a restart: a second server on the same files
        // would read the saved value; check the saved file directly.
        let saved: serde_json::Value = serde_json::from_slice(
            &std::fs::read(&server.state.paths.config_file).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["speech_model"], "parakeet-ultra");
    }

    #[test]
    fn speech_download_uses_pinned_link_and_rejects_tinyasr_and_unknown_ids() {
        let server = start_test_server(None);
        let (status, error) = call(
            &server.base,
            "POST",
            "/api/speech/tinyasr/download",
            None,
        );
        assert_eq!(status, 400, "{error}");
        assert!(error["error"].as_str().unwrap().contains("comes with JARVIS"));
        let (status, _) = call(
            &server.base,
            "POST",
            "/api/speech/nope/download",
            None,
        );
        assert_eq!(status, 404);
        // FailingClient makes the job fail, but the job proves the catalog
        // request was accepted with kind "speech" and the pinned size.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/speech/cohere-transcribe-2-nano/download",
            None,
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["job"]["kind"], "speech");
        assert_eq!(value["job"]["engine_id"], "cohere-transcribe-2-nano");
        assert_eq!(value["job"]["total"], 527_797_280u64);
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200);
        let nano = &state["speech"]["models"][0];
        assert_eq!(nano["download_job"]["kind"], "speech");
        let (status, _) = call(
            &server.base,
            "POST",
            "/api/downloads/cancel",
            Some(json!({"kind": "speech", "id": "cohere-transcribe-2-nano"})),
        );
        assert!(status == 200 || status == 400);
    }

    #[cfg(unix)]
    #[test]
    fn host_speech_fallback_note_shows_in_settings_and_clears_when_a_model_is_chosen() {
        let server = start_test_server(None);
        let models_dir = server.state.models_dir();
        let nano = catalog::speech_model("cohere-transcribe-2-nano").unwrap();
        let path = catalog::speech_model_path(&models_dir, nano).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path)
            .unwrap()
            .set_len(nano.size_bytes)
            .unwrap();
        std::fs::write(
            models_dir.join("speech-fallback.txt"),
            "cohere-transcribe-2-nano failed (broken model). JARVIS listens with TinyASR until the next start.",
        )
        .unwrap();
        let (status, state) = call(&server.base, "GET", "/api/state", None);
        assert_eq!(status, 200);
        assert_eq!(state["speech"]["uses"], "tinyasr");
        assert_eq!(state["speech"]["fallback"], true);
        assert!(state["speech"]["message"]
            .as_str()
            .unwrap()
            .contains("broken model"));
        // Picking TinyASR clears the host note.
        let (status, value) = call(
            &server.base,
            "POST",
            "/api/speech",
            Some(json!({"model": "tinyasr"})),
        );
        assert_eq!(status, 200, "{value}");
        assert_eq!(value["speech"]["fallback"], false);
        assert!(!models_dir.join("speech-fallback.txt").exists());
    }
}
