#![cfg_attr(windows, windows_subsystem = "windows")]

use std::env;
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let result = env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|me| {
            let root = me.parent().ok_or("no parent folder")?.to_path_buf();
            let exe = setup_launcher::resolve(&root)?;
            let mut command = Command::new(&exe);
            command
                .args(env::args_os().skip(1))
                .current_dir(exe.parent().unwrap_or(&root));
            // Most apps are console programs that open a window; without this
            // each one also opens an empty console. Setup itself needs its console.
            #[cfg(windows)]
            if !root.ends_with("setup") {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                command.creation_flags(CREATE_NO_WINDOW);
            }
            command
                .spawn()
                .map_err(|e| format!("{}: {e}", exe.display()))
        });
    match result {
        Ok(_) => ExitCode::SUCCESS,
        Err(message) => {
            report(&message);
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn report(message: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let text = HSTRING::from(format!(
        "This app could not start.\n\n{message}\n\nOpen LyfeOS Setup to repair or reinstall it."
    ));
    unsafe { MessageBoxW(None, &text, &HSTRING::from("LyfeOS"), MB_OK | MB_ICONERROR) };
}

#[cfg(not(windows))]
fn report(message: &str) {
    eprintln!("launch: {message}");
}
