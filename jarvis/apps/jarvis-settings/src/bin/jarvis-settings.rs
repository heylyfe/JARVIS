#![cfg_attr(windows, windows_subsystem = "windows")]
//! Starts the local Jarvis settings screen.
//!
//! On Windows this is a GUI-subsystem program, so a Start menu shortcut or a
//! double-click opens no terminal window. The page opens in the default browser.
//!
//! Usage: jarvis-settings [--port N] [--host ADDR] [--config FILE] [--models-dir DIR] [--open]

use std::net::TcpStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use jarvis_settings::browser::browser_command;
use jarvis_settings::server::{serve, AppState};
use jarvis_settings::settings::Paths;

struct Args {
    host: String,
    port: u16,
    config: Option<PathBuf>,
    models_dir: Option<PathBuf>,
    open_browser: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        host: "127.0.0.1".to_string(),
        port: 5199,
        config: None,
        models_dir: None,
        open_browser: false,
    };
    let mut items = std::env::args().skip(1);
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
            "-h" | "--help" => {
                println!("Usage: jarvis-settings [--port N] [--host ADDR] [--config FILE] [--models-dir DIR] [--open]");
                std::process::exit(0);
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("jarvis-settings: {error}");
            return ExitCode::from(2);
        }
    };
    let mut paths = match Paths::default_paths() {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("jarvis-settings: {error}");
            return ExitCode::from(1);
        }
    };
    if let Some(config) = args.config {
        paths.config_file = config;
        let dir = paths
            .config_file
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        paths.api_key_file = dir.join("llama-api-key.txt");
        paths.engine_log = dir.join("engine.log");
    }
    if let Some(models_dir) = args.models_dir {
        // Only a default for a new settings file; an existing file keeps its folder.
        paths.models_dir = models_dir;
    }
    // AppState::new loads the settings file once before the address is printed,
    // so a broken file fails with a clear message and a fresh file keeps its
    // `created` status for the first-run setup screen.
    let state = match AppState::new(paths) {
        Ok(state) => state,
        Err(error) => {
            eprintln!("jarvis-settings: {error}");
            return ExitCode::from(1);
        }
    };
    if args.open_browser {
        let host = if args.host == "0.0.0.0" || args.host == "::" {
            "127.0.0.1".to_string()
        } else {
            args.host.clone()
        };
        let port = args.port;
        std::thread::spawn(move || {
            let url = format!("http://{host}:{port}/");
            for _ in 0..100 {
                if TcpStream::connect((host.as_str(), port)).is_ok() {
                    let _ = browser_command(&url)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }
    if let Err(error) = serve(state, &args.host, args.port) {
        eprintln!("jarvis-settings: {error}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
