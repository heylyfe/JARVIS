//! Local HTTP server for the Jarvis settings screen and its JSON API.
//! It binds to 127.0.0.1 by default; every change is saved in Jarvis's own
//! settings file.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::catalog::{self, Platform};
use crate::download::{DownloadClient, DownloadManager, DownloadRequest, UreqDownload, RESERVE_BYTES};
use crate::engine::{HeadlessEngine, StartRequest};
use crate::release::{self, GitHubSource, ReleaseSource};
use crate::scanner;
use crate::settings::{JarvisSettings, LoadStatus, Paths};
use crate::storage::{self, human_bytes};

const MAX_HEADER_BYTES: usize = 32 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

pub struct AppState {
    pub paths: Paths,
    pub settings: Mutex<JarvisSettings>,
    pub load_status: LoadStatus,
    pub source: Arc<dyn ReleaseSource>,
    pub downloads: Arc<DownloadManager>,
    pub engine: HeadlessEngine,
    pub platform: Platform,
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
        let (settings, load_status) = JarvisSettings::load(&paths)?;
        let downloads = Arc::new(DownloadManager::with_client(
            settings.models_dir.clone(),
            client,
        ));
        let engine = HeadlessEngine::new(paths.engine_log.clone());
        Ok(Arc::new(Self {
            platform: Platform::current(),
            paths,
            settings: Mutex::new(settings),
            load_status,
            source,
            downloads,
            engine,
        }))
    }

    fn settings_snapshot(&self) -> JarvisSettings {
        self.settings.lock().unwrap().clone()
    }

    fn models_dir(&self) -> PathBuf {
        self.settings.lock().unwrap().models_dir.clone()
    }
}

/// Starts serving in a background thread (used by tests). Returns the base
/// URL and bound address.
pub fn spawn_server(state: Arc<AppState>, addr: &str) -> Result<(String, SocketAddr), String> {
    let listener = TcpListener::bind(addr).map_err(|e| format!("Cannot listen on {addr}: {e}"))?;
    let local = listener.local_addr().map_err(|e| e.to_string())?;
    thread::spawn(move || accept_loop(listener, state));
    Ok((format!("http://{local}"), local))
}

/// Serves until the process ends.
pub fn serve(state: Arc<AppState>, host: &str, port: u16) -> Result<(), String> {
    let listener =
        TcpListener::bind((host, port)).map_err(|e| format!("Cannot listen on {host}:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    println!("Jarvis settings: http://{addr}/");
    println!("Settings file: {}", state.paths.config_file.display());
    println!("Models folder: {}", state.models_dir().display());
    accept_loop(listener, state);
    Ok(())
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
    let reader_stream = stream.try_clone().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(reader_stream);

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
        ("GET", ["api", "downloads"]) => ok(json!({ "jobs": state.downloads.jobs() })),
        ("POST", ["api", "brain"]) => set_brain(state, body),
        ("POST", ["api", "models-dir"]) => set_models_dir(state, body),
        ("POST", ["api", "scan"]) => scan_folder(state, body),
        ("POST", ["api", "import"]) => import_models(state, body),
        ("POST", ["api", "import", "remove"]) => forget_model(state, body),
        ("POST", ["api", "models", "remove"]) => remove_model(state, body),
        ("GET", ["api", "engines", id, "release"]) => engine_release(state, id),
        ("POST", ["api", "engines", id, "download"]) => engine_download(state, id, body),
        ("POST", ["api", "engines", id, "remove"]) => engine_remove(state, id),
        ("POST", ["api", "engine", "start"]) => engine_start(state),
        ("POST", ["api", "engine", "stop"]) => match state.engine.stop() {
            Ok(()) => ok(json!({ "ok": true, "engine": state.engine.status() })),
            Err(error) => fail(500, error),
        },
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
    let mut guard = state.settings.lock().unwrap();
    let mut next = guard.clone();
    change(&mut next)?;
    next.save(&state.paths)?;
    *guard = next;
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
    let result = update_settings(state, |settings| {
        match slot.as_str() {
            "main" => settings.main_brain = model_id.clone(),
            "bigger" => settings.bigger_brain = model_id.clone(),
            other => return Err(format!("Unknown brain slot: {other}")),
        }
        Ok(())
    });
    match result {
        Ok(()) => ok(json!({
            "ok": true,
            "main_brain": state.settings_snapshot().main_brain,
            "bigger_brain": state.settings_snapshot().bigger_brain,
        })),
        Err(error) => fail(400, error),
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
    if choice.managed_headless && state.engine.status().state == "running" {
        return fail(400, "Stop the headless engine before removing llama.cpp.");
    }
    match std::fs::remove_dir_all(&root) {
        Ok(()) => ok(json!({ "ok": true, "removed": root })),
        Err(error) => fail(500, format!("Cannot remove {}: {error}", root.display())),
    }
}

/// Finds the model file for a brain: the models folder first, then imports.
fn detect_model(
    settings: &JarvisSettings,
    choice: &catalog::ModelChoice,
    folder_findings: &[scanner::ScanFinding],
) -> Option<(PathBuf, bool, u64)> {
    if let Some(finding) = folder_findings
        .iter()
        .find(|finding| finding.ok && catalog::model_matches(choice, &finding.name))
    {
        return Some((finding.path.clone(), finding.already_imported, finding.size_bytes));
    }
    for imported in &settings.imported_models {
        if catalog::model_matches(choice, &imported.name) && Path::new(&imported.path).is_file() {
            return Some((imported.path.clone(), true, imported.size_bytes));
        }
    }
    None
}

fn snapshot(state: &AppState) -> Value {
    let settings = state.settings_snapshot();
    let models_dir = settings.models_dir.clone();
    let folder_report = scanner::scan_models_folder(&models_dir, &settings.imported_models, &models_dir);
    let (folder_findings, folder_note): (Vec<scanner::ScanFinding>, String) = match &folder_report {
        Ok(report) => (report.findings.clone(), report.note.clone()),
        Err(error) => (Vec::new(), error.clone()),
    };

    let models: Vec<Value> = catalog::MODELS
        .iter()
        .map(|choice| {
            let detected = detect_model(&settings, choice, &folder_findings);
            let mut value = serde_json::to_value(choice).unwrap_or(Value::Null);
            if let Some(object) = value.as_object_mut() {
                object.insert("size_text".to_string(), json!(human_bytes(choice.size_bytes)));
                object.insert(
                    "detected".to_string(),
                    match detected {
                        Some((path, imported, size)) => json!({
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
    let engine_status = state.engine.status();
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
        "brains": { "main": settings.main_brain, "bigger": settings.bigger_brain },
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
            "llama_server_path": settings.llama_server_path,
            "imported_count": settings.imported_models.len(),
            "legacy_keys": legacy_keys,
        },
        "reserve_bytes": RESERVE_BYTES,
        "reserve_text": human_bytes(RESERVE_BYTES),
    })
}

fn engine_start(state: &AppState) -> ApiResponse {
    let settings = state.settings_snapshot();
    let models_dir = settings.models_dir.clone();
    let Some(llama) = catalog::engine("llama.cpp") else {
        return fail(500, "llama.cpp is missing from the engine catalogue.");
    };
    let binary = settings
        .llama_server_path
        .clone()
        .filter(|path| path.is_file())
        .or_else(|| {
            catalog::find_installed(llama, &models_dir, None).map(|found| found.path)
        });
    let Some(binary) = binary else {
        return fail(
            400,
            "llama.cpp is not installed. Open the Engines section and download it first.",
        );
    };
    let model = if let Some(explicit) = &settings.engine.model_path {
        if explicit.is_file() {
            explicit.clone()
        } else {
            return fail(
                400,
                format!(
                    "The configured engine model was not found: {}",
                    explicit.display()
                ),
            );
        }
    } else {
        let mode = catalog::model(&settings.main_brain).copied();
        let found = mode.and_then(|choice| {
            let report = scanner::scan_models_folder(&models_dir, &settings.imported_models, &models_dir);
            let findings = report.map(|report| report.findings).unwrap_or_default();
            detect_model(&settings, &choice, &findings)
        });
        match found {
            Some((path, _, _)) => path,
            None => {
                let name = mode.map(|choice| choice.name).unwrap_or("main brain");
                return fail(
                    400,
                    format!(
                        "No model file for {} ({name}) was found in {}. Add it to the models folder or import it in the Model checker.",
                        settings.main_brain,
                        models_dir.display()
                    ),
                );
            }
        }
    };
    let request = StartRequest::new(
        binary,
        model,
        state.paths.api_key_file.clone(),
        settings.engine.port,
        settings.engine.context_tokens,
        settings.engine.threads,
        settings.engine.gpu_device.clone(),
    );
    match state.engine.start(request) {
        Ok(()) => ok(json!({ "ok": true, "engine": state.engine.status() })),
        Err(error) => fail(400, error),
    }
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
    let result = update_settings(state, |settings| {
        settings.engine.port = port as u16;
        settings.engine.context_tokens = context as u32;
        settings.engine.threads = threads;
        settings.engine.gpu_device = gpu_device.clone();
        Ok(())
    });
    match result {
        Ok(()) => ok(json!({
            "ok": true,
            "engine_settings": state.settings_snapshot().engine,
            "message": if state.engine.status().state == "running" {
                "Engine settings saved. Stop and start the engine to use them."
            } else {
                "Engine settings saved. They apply the next time the engine starts."
            },
        })),
        Err(error) => fail(500, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::DownloadJob;
    use crate::release::{Asset, Release};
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

    struct TestServer {
        base: String,
        state: Arc<AppState>,
        _dir: tempfile::TempDir,
    }

    fn start_test_server(legacy: Option<&str>) -> TestServer {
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
        let state = AppState::with_client(
            paths,
            Arc::new(FakeSource {
                llama: fake_releases(),
            }),
            Arc::new(FailingClient),
        )
        .unwrap();
        let (base, _) = spawn_server(Arc::clone(&state), "127.0.0.1:0").unwrap();
        TestServer {
            base,
            state,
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
        match result {
            Ok(response) => {
                let status = response.status();
                let value = response.into_json::<Value>().unwrap_or(Value::Null);
                (status, value)
            }
            Err(ureq::Error::Status(status, response)) => {
                let value = response.into_json::<Value>().unwrap_or(Value::Null);
                (status, value)
            }
            Err(other) => panic!("request failed: {other}"),
        }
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
            Some(json!({"asset_name": "llama-b13708-bin-ubuntu-vulkan-x64.tar.gz"})),
        );
        assert_eq!(status, 200, "{value}");
        let job = wait_job_done(&server.base, "llama.cpp");
        assert_eq!(job.phase, "error");
        assert!(job.can_retry);
        assert!(job.broken_file_removed);
        assert!(job.message.contains("simulated network failure"), "{}", job.message);
        let downloads = server.state.models_dir().join("downloads");
        assert!(!downloads.exists() || std::fs::read_dir(&downloads).unwrap().next().is_none());
    }

    #[test]
    fn scan_import_models_folder_change_and_remove_flow() {
        let server = start_test_server(None);
        let dir = server._dir.path();
        let scan_dir = dir.join("downloads-folder");
        std::fs::create_dir_all(scan_dir.join("sub")).unwrap();
        let good = scan_dir.join("sub/Qwen3-1.7B-Q4_K_M.gguf");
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
        let found_good = findings.iter().find(|f| f["name"] == "Qwen3-1.7B-Q4_K_M.gguf").unwrap();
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
        assert!(qwen["detected"]["path"].as_str().unwrap().ends_with("Qwen3-1.7B-Q4_K_M.gguf"));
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
        let model_in_folder = new_models.join("LFM3-1.7B-Q4_K_M.gguf");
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
            use std::os::unix::fs::PermissionsExt;
            let models_dir = server.state.models_dir();
            let bin_dir = models_dir.join("engines/llama.cpp/b13708");
            std::fs::create_dir_all(&bin_dir).unwrap();
            let bin = bin_dir.join("llama-server");
            std::fs::write(&bin, "#!/bin/sh\necho \"error: unsupported model\" >&2\nexit 3\n").unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::create_dir_all(&models_dir).unwrap();
            std::fs::write(models_dir.join("LFM3-1.7B-Q4_K_M.gguf"), fake_gguf(2)).unwrap();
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
                    assert!(log.iter().any(|line| line.as_str().unwrap().contains("unsupported model")));
                    break;
                }
                assert!(std::time::Instant::now() < deadline, "engine never failed: {state}");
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
            Some(json!({"folder": "/tmp", "paths": []})),
        );
        assert_eq!(status, 400);
        assert!(error["error"].as_str().unwrap().contains("No model files"));
    }

    #[test]
    fn page_has_all_sections_and_uses_design_tokens() {
        let server = start_test_server(None);
        let url = format!("{}/", server.base);
        let html = ureq::get(&url).call().unwrap().into_string().unwrap();
        for id in [
            "id=\"brain\"",
            "id=\"engines\"",
            "id=\"models-folder\"",
            "id=\"model-checker\"",
            "id=\"storage\"",
            "id=\"engine\"",
            "id=\"engine-dialog\"",
            "id=\"engine-log\"",
        ] {
            assert!(html.contains(id), "page is missing {id}");
        }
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
    }
}
