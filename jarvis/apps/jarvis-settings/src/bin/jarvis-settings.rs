#![cfg_attr(windows, windows_subsystem = "windows")]
//! Starts the Jarvis settings screen.
//!
//! On Windows and Linux this opens a native window through the
//! `jarvis-settings-window` helper beside this program. `--open` opens the same
//! page in the default browser for debugging. `--background` only serves the
//! page and keeps the engine; the next launch opens a window on it. If the native webview is not
//! available (for example WebKitGTK is missing on Linux), the page falls back
//! to the browser and prints one line that says why.
//!
//! Usage: jarvis-settings [--port N] [--host ADDR] [--config FILE] [--models-dir DIR] [--open | --background]

use std::process::{Command, ExitCode};
use std::time::Duration;

use jarvis_settings::app::{self, Args};
use jarvis_settings::server::AppState;

fn main() -> ExitCode {
    let args = match app::parse_args(std::env::args()) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("jarvis-settings: {error}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => app::exit_with_error(&error),
    }
}

fn run(args: Args) -> Result<(), String> {
    // A second launch talks to the first server instead of starting another.
    if let Some(existing) = app::find_existing(&args.host, args.port) {
        if args.background || (!args.open_browser && existing.window_focused) {
            return Ok(());
        }
        // A server without a window: the helper opens one on it.
        #[cfg(target_os = "linux")]
        if !args.open_browser && app::native_window_fallback_reason().is_none() {
            return run_window(args);
        }
        // --open, or the first instance is running in browser mode: show the
        // existing page in the browser.
        open_in_browser(&existing.base_url);
        return Ok(());
    }
    if args.open_browser || args.background {
        return run_browser(args);
    }

    #[cfg(target_os = "linux")]
    if let Some(reason) = app::native_window_fallback_reason() {
        eprintln!("jarvis-settings: {reason}");
        return run_browser(args);
    }

    run_window(args)
}

fn run_window(args: Args) -> Result<(), String> {
    let Some(helper) = app::helper_binary() else {
        eprintln!(
            "jarvis-settings: the native window helper ({}) is missing, so the settings page will open in your browser.",
            app::helper_binary_name()
        );
        return run_browser(args);
    };

    let mut command = Command::new(&helper);
    command.args(helper_args(&args));
    let status = command
        .status()
        .map_err(|error| format!("cannot start {}: {error}", helper.display()))?;
    if status.success() {
        return Ok(());
    }
    eprintln!(
        "jarvis-settings: the native window could not start ({}), so the settings page will open in your browser.",
        status
    );
    run_browser(args)
}

fn helper_args(args: &Args) -> Vec<String> {
    let mut out = vec![
        "--host".to_string(),
        args.host.clone(),
        "--port".to_string(),
        args.port.to_string(),
    ];
    if let Some(config) = &args.config {
        out.push("--config".to_string());
        out.push(config.display().to_string());
    }
    if let Some(models_dir) = &args.models_dir {
        out.push("--models-dir".to_string());
        out.push(models_dir.display().to_string());
    }
    out
}

fn open_in_browser(url: &str) {
    app::open_browser(url);
    // Give the opener a moment to start before this short-lived process exits.
    std::thread::sleep(Duration::from_millis(150));
}

fn run_browser(args: Args) -> Result<(), String> {
    let paths = app::paths_for(&args)?;
    // AppState::new loads the settings file once before the address is printed,
    // so a broken file fails with a clear message and a fresh file keeps its
    // `created` status for the first-run setup screen.
    let state = AppState::new(paths)?;
    app::serve_in_browser(state, &args.host, args.port, !args.background)
}
