//! Starts the local Jarvis settings screen.
//!
//! Usage: jarvis-settings [--port N] [--host ADDR] [--config FILE] [--models-dir DIR]

use std::path::PathBuf;
use std::process::ExitCode;

use jarvis_settings::server::{serve, AppState};
use jarvis_settings::settings::{JarvisSettings, Paths};

struct Args {
    host: String,
    port: u16,
    config: Option<PathBuf>,
    models_dir: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        host: "127.0.0.1".to_string(),
        port: 5199,
        config: None,
        models_dir: None,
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
            "-h" | "--help" => {
                println!("Usage: jarvis-settings [--port N] [--host ADDR] [--config FILE] [--models-dir DIR]");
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
    // Check the settings file before printing the address, so a broken file
    // fails with a clear message instead of opening a page with no state.
    if let Err(error) = JarvisSettings::load(&paths) {
        eprintln!("jarvis-settings: {error}");
        return ExitCode::from(1);
    }
    let state = match AppState::new(paths) {
        Ok(state) => state,
        Err(error) => {
            eprintln!("jarvis-settings: {error}");
            return ExitCode::from(1);
        }
    };
    if let Err(error) = serve(state, &args.host, args.port) {
        eprintln!("jarvis-settings: {error}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
