#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::process::ExitCode;

const HELP: &str = "Session keeps the LyfeOS background apps connected.

session          run it (nothing happens if it already runs)
session status   which apps are connected, and which ones stopped
session watch    print events as they happen
session stop     end it; the apps keep running";

fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    match run(command.as_deref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("session: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn run(_: Option<&str>) -> Result<(), String> {
    println!("{HELP}");
    Err("Session needs Windows".into())
}

#[cfg(windows)]
fn run(command: Option<&str>) -> Result<(), String> {
    use session_core::{ask, default_pipe, watch, Ask, Config, Reply};
    if command.is_some() {
        // A window program has no console of its own; use the one it was typed in.
        #[allow(unsafe_code)]
        unsafe {
            use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
    let pipe = default_pipe()?;
    match command {
        None => session_core::run(&Config::for_user()?),
        Some("status") => match ask(&pipe, Ask::Status)? {
            Reply::Status {
                running,
                stopped,
                gaming,
                performance,
            } => {
                println!("gaming   {}", if gaming { "yes" } else { "no" });
                println!("mode     {}", performance.id());
                for app in running {
                    println!("running  {} (process {})", app.app, app.pid);
                }
                for app in stopped {
                    let next = if app.restarting {
                        ", started again"
                    } else {
                        ""
                    };
                    println!("stopped  {} (code {:#x}{next})", app.app, app.code);
                }
                Ok(())
            }
            other => Err(format!("unexpected answer: {other:?}")),
        },
        Some("watch") => {
            for event in watch(&pipe, None)? {
                println!(
                    "{}",
                    serde_json::to_string(&event).expect("events serialise")
                );
            }
            Ok(())
        }
        Some("stop") => ask(&pipe, Ask::Stop).map(|_| ()),
        Some("help" | "--help" | "-h") => {
            println!("{HELP}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command {other}\n\n{HELP}")),
    }
}
