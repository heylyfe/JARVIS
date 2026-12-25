//! Opens the settings page in the user's default browser.
//!
//! On Windows the launcher is a hidden `cmd /C start` child so no console
//! window flashes. On Linux the usual desktop opener is used.

use std::process::Command;

pub fn browser_command(url: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_command_uses_the_platform_opener_and_keeps_the_url_whole() {
        let url = "http://127.0.0.1:5199/";
        let command = browser_command(url);
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        #[cfg(windows)]
        {
            assert_eq!(command.get_program(), "cmd");
            assert_eq!(args, vec!["/C", "start", "", url]);
        }
        #[cfg(not(windows))]
        {
            assert_eq!(command.get_program(), "xdg-open");
            assert_eq!(args, vec![url]);
        }
    }
}
