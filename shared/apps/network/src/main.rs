#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod window;

use std::process::ExitCode;

#[cfg(any(windows, test))]
const IDC_CHECK: i32 = 103;

#[cfg(any(windows, test))]
fn is_check_command(wparam: usize) -> bool {
    (wparam & 0xffff) as i32 == IDC_CHECK && ((wparam >> 16) & 0xffff) == 0
}

fn main() -> ExitCode {
    match launch() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("network: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn launch() -> Result<(), String> {
    window::run()
}

#[cfg(not(windows))]
fn launch() -> Result<(), String> {
    println!("The Network window is Windows-only.");
    println!("Run cargo test --manifest-path apps/network/Cargo.toml for fake-backed checks; no network probes are sent.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_check_buttons_click_notification_is_accepted() {
        let id = IDC_CHECK as usize;
        assert!(is_check_command(id));
        assert!(!is_check_command((6 << 16) | id));
        assert!(!is_check_command((7 << 16) | id));
        assert!(!is_check_command(id + 1));
    }
}
