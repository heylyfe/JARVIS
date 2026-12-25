#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod opener;
#[cfg(windows)]
mod view;
#[cfg(windows)]
mod windows;

const USAGE: &str = "usage: workspaces [--open \"name\" | --parked | --park | --view window]";

/// What a start of this program is for.
#[cfg_attr(not(windows), allow(dead_code))]
enum Start {
    Window,
    /// Opens this setup.
    Setup(String),
    /// Shows the parked windows.
    Parked,
    /// Sets the window in front aside, without a window of our own.
    Park,
    /// Keeps a window in view, in a small one.
    View(u64),
}

fn start(args: &[String]) -> Option<Start> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Some(match args[..] {
        [] => Start::Window,
        ["--open", name] if !name.trim().is_empty() => Start::Setup(name.into()),
        ["--parked"] => Start::Parked,
        ["--park"] => Start::Park,
        ["--view", window] => Start::View(window.parse().ok()?),
        _ => return None,
    })
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let start = start(&args).ok_or_else(|| USAGE.to_owned());
    #[cfg(windows)]
    let result = start.and_then(|start| match start {
        Start::Park => windows::park_front(),
        // There is no other window to say it in.
        Start::View(window) => view::run(window)
            .inspect_err(|error| design_tokens::ui::win32::show_error(std::ptr::null_mut(), error)),
        start => windows::run(start),
    });
    #[cfg(not(windows))]
    let result = start.and_then(|_| Err("the Workspaces window needs Windows".into()));
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("workspaces: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
