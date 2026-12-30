//! Shared command-line, single-instance and fallback helpers for the settings
//! screen. The browser binary and the native-window helper use the same code
//! here, so a second launch always talks to the first instance instead of
//! starting a second server.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::ExitCode;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use crate::browser::browser_command;
use crate::server::AppState;
use crate::settings::Paths;

pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 5199;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    pub host: String,
    pub port: u16,
    pub config: Option<PathBuf>,
    pub models_dir: Option<PathBuf>,
    /// Open the settings page in the default browser. Useful for debugging.
    pub open_browser: bool,
    /// Serve without a window or a browser tab, for a desktop that keeps Jarvis
    /// running. The next normal launch shows a window on this server, and
    /// closing that window leaves the engine running.
    pub background: bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            host: DEFAULT_HOST.to_string(),
            port: DEFAULT_PORT,
            config: None,
            models_dir: None,
            open_browser: false,
            background: false,
        }
    }
}

pub fn usage() -> &'static str {
    "Usage: jarvis-settings [--port N] [--host ADDR] [--config FILE] [--models-dir DIR] [--open | --background]"
}

pub fn parse_args<I>(items: I) -> Result<Args, String>
where
    I: Iterator<Item = String>,
{
    let mut args = Args::default();
    let mut items = items.skip(1);
    while let Some(item) = items.next() {
        let mut value = |name: &str| -> Result<String, String> {
            items
                .next()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match item.as_str() {
            "--host" => args.host = value("--host")?,
            "--port" => {
                let raw = value("--port")?;
                args.port = raw
                    .parse::<u16>()
                    .map_err(|_| format!("invalid --port: {raw}"))?;
            }
            "--config" => args.config = Some(PathBuf::from(value("--config")?)),
            "--models-dir" => args.models_dir = Some(PathBuf::from(value("--models-dir")?)),
            "--open" => args.open_browser = true,
            "--background" => args.background = true,
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(args)
}

/// Loads the paths for the parsed arguments. AppState::new loads the settings
/// file once before the address is printed, so first-run status is kept.
pub fn paths_for(args: &Args) -> Result<Paths, String> {
    let mut paths = match &args.config {
        // An explicit settings file keeps its models, API key and log beside
        // that file, just like jarvis-host --settings; it never falls back to
        // another user's defaults or the old LyfeOS file.
        Some(config) => Paths::for_config(config.clone(), None),
        None => Paths::default_paths()?,
    };
    if let Some(models_dir) = &args.models_dir {
        // Only a default for a new settings file; an existing file keeps its folder.
        paths.models_dir = models_dir.clone();
    }
    Ok(paths)
}

/// Loopback address to talk to, even when the server listens on all interfaces.
pub fn client_host(host: &str) -> &str {
    match host {
        "0.0.0.0" | "::" | "[::]" => "127.0.0.1",
        other => other,
    }
}

pub fn base_url(host: &str, port: u16) -> String {
    format!("http://{}:{port}/", client_host(host))
}

pub struct ExistingInstance {
    pub base_url: String,
    /// True when the first instance has a native window and was asked to focus.
    pub window_focused: bool,
}

/// Finds a Jarvis settings server already running on this host and port. If it
/// has a window, asks that window to come to the front. Returns `None` when the
/// port is free or belongs to a different program.
pub fn find_existing(host: &str, port: u16) -> Option<ExistingInstance> {
    if port == 0 {
        return None;
    }
    let target = client_host(host);
    let (status, body) = http_request(target, port, "GET", "/api/health", &[])?;
    if status != 200 {
        return None;
    }
    let health: Value = serde_json::from_str(&body).ok()?;
    if health.get("name").and_then(Value::as_str) != Some("jarvis-settings") {
        return None;
    }
    let url = base_url(host, port);
    let mut window_focused = false;
    if let Some((status, body)) = http_request(target, port, "POST", "/api/window/focus", &[]) {
        if status == 200 {
            window_focused = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|value| value.get("window").and_then(Value::as_bool))
                .unwrap_or(false);
        }
    }
    Some(ExistingInstance {
        base_url: url,
        window_focused,
    })
}

/// Small one-request HTTP client for the loopback server. Only reads a short
/// response; enough for health, focus and tray engine actions.
pub fn http_request(
    host: &str,
    port: u16,
    method: &str,
    path: &str,
    body: &[u8],
) -> Option<(u16, String)> {
    let addr = (client_host(host), port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(600)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    if !body.is_empty() {
        stream.write_all(body).ok()?;
    }
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let (headers, response_body) = response.split_once("\r\n\r\n")?;
    let status = headers
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse::<u16>()
        .ok()?;
    Some((status, response_body.to_string()))
}

/// Opens a URL in the default browser. Tests set JARVIS_SETTINGS_NO_BROWSER=1
/// so a headless build server does not launch a browser on the test runner.
pub fn open_browser(url: &str) {
    if std::env::var_os("JARVIS_SETTINGS_NO_BROWSER").is_some_and(|value| value == "1") {
        return;
    }
    let _ = browser_command(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Opens `url` in the default browser as soon as the loopback server accepts
/// connections. Does not block the caller.
pub fn open_browser_when_ready(host: String, port: u16, url: String) {
    std::thread::spawn(move || {
        let target = client_host(&host).to_string();
        for _ in 0..100 {
            if TcpStream::connect((target.as_str(), port)).is_ok() {
                open_browser(&url);
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

/// Waits briefly for another Jarvis instance that won the bind race to answer
/// its health check. Used only after a bind failure, so two simultaneous
/// launches never leave the loser with a raw "address in use" error.
pub fn wait_for_existing(host: &str, port: u16, attempts: u32) -> Option<ExistingInstance> {
    for attempt in 0..attempts.max(1) {
        if let Some(existing) = find_existing(host, port) {
            return Some(existing);
        }
        if attempt + 1 < attempts {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    None
}

/// Runs `stop` and ends the program when it gets SIGTERM or SIGINT, such as at
/// sign-out or on Ctrl+C. Without it a native window dies at once and leaves
/// its engine running on the port and in graphics memory.
#[cfg(unix)]
pub fn stop_on_signal(stop: impl FnOnce() + Send + 'static) {
    BROWSER_SHUTDOWN.store(false, Ordering::SeqCst);
    install_browser_shutdown_handler();
    std::thread::spawn(move || {
        while !BROWSER_SHUTDOWN.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
        stop();
        std::process::exit(0);
    });
}

#[cfg(unix)]
static BROWSER_SHUTDOWN: AtomicBool = AtomicBool::new(false);

/// Sets the shutdown flag when the browser settings server gets SIGTERM or
/// SIGINT (for example from `kill` or Ctrl+C).
#[cfg(unix)]
#[allow(unsafe_code)]
fn install_browser_shutdown_handler() {
    extern "C" fn request_shutdown(_signal: libc::c_int) {
        BROWSER_SHUTDOWN.store(true, Ordering::SeqCst);
    }
    // SAFETY: the handler only stores to an atomic flag. It allocates nothing,
    // takes no lock and does no I/O, so it is safe to run in a signal handler.
    unsafe {
        libc::signal(libc::SIGTERM, request_shutdown as libc::sighandler_t);
        libc::signal(libc::SIGINT, request_shutdown as libc::sighandler_t);
    }
}

/// Runs the loopback server and, with `open_page`, opens the page in the
/// browser. Used by `--open`, by `--background` (which opens nothing) and by the
/// fallback when no native webview can start. The listener
/// is bound first, so a busy port never opens a browser at another service.
/// On Unix, SIGTERM and SIGINT stop the Echo task and every engine this server
/// started before the process exits.
pub fn serve_in_browser(
    state: std::sync::Arc<AppState>,
    host: &str,
    port: u16,
    open_page: bool,
) -> Result<(), String> {
    let listener = match crate::server::bind_listener(host, port) {
        Ok(listener) => listener,
        Err(error) => {
            let busy = error.to_ascii_lowercase();
            if busy.contains("in use") || busy.contains("os error 98") || busy.contains("os error 10048") {
                if wait_for_existing(host, port, 30).is_some() {
                    return Ok(());
                }
            }
            return Err(error);
        }
    };
    let local = listener.local_addr().map_err(|error| error.to_string())?;
    let url = format!("http://{}:{}/", client_host(host), local.port());
    if open_page {
        open_browser_when_ready(host.to_string(), local.port(), url);
    }
    #[cfg(unix)]
    {
        BROWSER_SHUTDOWN.store(false, Ordering::SeqCst);
        install_browser_shutdown_handler();
    }
    #[cfg(unix)]
    let should_stop = || BROWSER_SHUTDOWN.load(Ordering::SeqCst);
    #[cfg(not(unix))]
    let should_stop = || false;
    crate::server::serve_browser_listener(listener, state, should_stop)
}

pub fn helper_binary_name() -> &'static str {
    if cfg!(windows) {
        "jarvis-settings-window.exe"
    } else {
        "jarvis-settings-window"
    }
}

/// The native window helper beside the running program, when it is installed.
pub fn helper_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join(helper_binary_name());
    candidate.is_file().then_some(candidate)
}

/// Linux only: true when the WebKitGTK library that the helper links against
/// is present. The helper is a separate program, so the browser binary itself
/// starts even when WebKitGTK is missing.
#[cfg(target_os = "linux")]
pub fn webkitgtk_available() -> bool {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("LD_LIBRARY_PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.extend(default_library_dirs());
    webkitgtk_available_in(&dirs)
}

#[cfg(target_os = "linux")]
pub fn webkitgtk_available_in(dirs: &[PathBuf]) -> bool {
    dirs.iter()
        .any(|dir| dir.join("libwebkit2gtk-4.1.so.0").exists())
}

#[cfg(target_os = "linux")]
fn default_library_dirs() -> Vec<PathBuf> {
    [
        "/usr/lib/x86_64-linux-gnu",
        "/usr/lib/aarch64-linux-gnu",
        "/lib/x86_64-linux-gnu",
        "/lib/aarch64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
        "/lib",
        "/usr/local/lib",
    ]
    .iter()
    .map(PathBuf::from)
    .collect()
}

/// Linux only: one clear line for the browser fallback, or `None` when the
/// native window can run.
#[cfg(target_os = "linux")]
pub fn native_window_fallback_reason() -> Option<String> {
    if !webkitgtk_available() {
        return Some(
            "WebKitGTK (libwebkit2gtk-4.1) is not installed, so the settings page will open in your browser."
                .to_string(),
        );
    }
    if helper_binary().is_none() {
        return Some(format!(
            "the native window helper ({}) is missing, so the settings page will open in your browser.",
            helper_binary_name()
        ));
    }
    None
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// A small local page for a startup error on Windows, where the settings
/// program has no console window for stderr.
pub fn startup_error_page(message: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Jarvis Settings could not start</title><style>body{{font-family:system-ui,sans-serif;background:#f5f5f2;color:#1f2933;margin:0;padding:3rem}}main{{max-width:44rem;margin:auto;background:#fff;border:1px solid #d9d9d2;border-radius:12px;padding:2rem}}h1{{font-size:1.4rem}}code{{white-space:pre-wrap;word-break:break-word;background:#f5f5f2;padding:.75rem;border-radius:8px;display:block}}</style></head><body><main><h1>Jarvis Settings could not start</h1><code>{}</code><p>Fix the problem above, then open Jarvis Settings again. Your settings file is left unchanged unless the message says it was restored.</p></main></body></html>",
        escape_html(message)
    )
}

/// Shows a visible error page when the program cannot start on Windows.
/// On other systems the terminal message is enough, and the desktop fallback
/// already opens the browser page when a window cannot start.
pub fn show_startup_error_page(message: &str) {
    #[cfg(windows)]
    {
        let path = std::env::temp_dir().join("jarvis-settings-startup-error.html");
        if std::fs::write(&path, startup_error_page(message)).is_ok() {
            let url = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
            open_browser(&url);
            std::thread::sleep(Duration::from_millis(350));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = message;
    }
}

pub fn exit_with_error(message: &str) -> ExitCode {
    eprintln!("jarvis-settings: {message}");
    show_startup_error_page(message);
    ExitCode::from(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_error_page_escapes_the_message() {
        let page = startup_error_page("<script>alert('x')</script> & \"quote\"");
        assert!(page.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &quot;quote&quot;"), "{page}");
        assert!(!page.contains("<script>"));
        assert!(page.contains("Jarvis Settings could not start"));
    }

    #[test]
    fn a_browser_server_that_loses_the_bind_race_exits_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let first = AppState::new(Paths::custom(
            dir.path().join("one/settings.json"),
            dir.path().join("one/models"),
            None,
        ))
        .unwrap();
        let listener = crate::server::bind_listener("127.0.0.1", 0).unwrap();
        let addr = crate::server::spawn_listener(listener, first).unwrap();
        let port = addr.port();
        let second = AppState::new(Paths::custom(
            dir.path().join("two/settings.json"),
            dir.path().join("two/models"),
            None,
        ))
        .unwrap();
        let started = std::time::Instant::now();
        serve_in_browser(second, "127.0.0.1", port, false)
            .expect("the second instance must exit cleanly");
        assert!(started.elapsed() < Duration::from_secs(5));
        let existing = find_existing("127.0.0.1", port).expect("winner stays reachable");
        assert!(existing.base_url.ends_with(&format!(":{port}/")));
    }

    #[test]
    fn parses_all_options_and_reports_bad_values() {
        let args = parse_args(
            [
                "jarvis-settings",
                "--host",
                "127.0.0.1",
                "--port",
                "6010",
                "--config",
                "/tmp/My Config/settings.json",
                "--models-dir",
                "/tmp/My Models",
                "--open",
            ]
            .iter()
            .map(|part| part.to_string()),
        )
        .unwrap();
        assert_eq!(args.host, "127.0.0.1");
        assert_eq!(args.port, 6010);
        assert_eq!(args.config, Some(PathBuf::from("/tmp/My Config/settings.json")));
        assert_eq!(args.models_dir, Some(PathBuf::from("/tmp/My Models")));
        assert!(args.open_browser && !args.background);
        assert!(parse_args(["jarvis-settings", "--background"].iter().map(|s| s.to_string())).unwrap().background);
        assert!(parse_args(["jarvis-settings", "--port", "nope"].iter().map(|s| s.to_string())).is_err());
        assert!(parse_args(["jarvis-settings", "--wat"].iter().map(|s| s.to_string())).is_err());
    }

    #[test]
    fn explicit_config_keeps_models_api_key_and_log_beside_the_file() {
        let args = Args {
            config: Some(PathBuf::from("/tmp/My Config/settings.json")),
            ..Args::default()
        };
        let paths = paths_for(&args).unwrap();
        assert_eq!(paths.config_file, PathBuf::from("/tmp/My Config/settings.json"));
        assert_eq!(paths.models_dir, PathBuf::from("/tmp/My Config/models"));
        assert_eq!(paths.api_key_file, PathBuf::from("/tmp/My Config/llama-api-key.txt"));
        assert_eq!(paths.engine_log, PathBuf::from("/tmp/My Config/engine.log"));
        assert!(paths.legacy_lyfeos.is_none());
        let args = Args {
            models_dir: Some(PathBuf::from("/tmp/Other Models")),
            ..args
        };
        assert_eq!(
            paths_for(&args).unwrap().models_dir,
            PathBuf::from("/tmp/Other Models")
        );
    }

    #[test]
    fn client_host_maps_wildcard_bind_addresses_to_loopback() {
        assert_eq!(client_host("0.0.0.0"), "127.0.0.1");
        assert_eq!(client_host("::"), "127.0.0.1");
        assert_eq!(client_host("127.0.0.1"), "127.0.0.1");
        assert_eq!(base_url("0.0.0.0", 5199), "http://127.0.0.1:5199/");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn missing_webkit_library_is_detected_by_file_name() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!webkitgtk_available_in(&[dir.path().to_path_buf()]));
        std::fs::write(dir.path().join("libwebkit2gtk-4.1.so.0"), b"").unwrap();
        assert!(webkitgtk_available_in(&[dir.path().to_path_buf()]));
    }
}
