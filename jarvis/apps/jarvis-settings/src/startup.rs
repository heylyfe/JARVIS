//! Applies the "Start Jarvis with the desktop" switch to the platform Start-up
//! entry.
//!
//! Windows writes the per-user Run value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Linux writes an
//! XDG autostart `.desktop` file. Both use the full path to this program, so
//! folders with spaces work. Turning the switch off removes only Jarvis's own
//! entry. Tests can use a fake implementation; the real helpers accept explicit
//! paths/names so tests never touch a user's real entry.

use std::path::{Path, PathBuf};

/// Applies or removes the operating system Start-up entry.
pub trait Autostart: Send + Sync {
    fn apply(&self, enabled: bool) -> Result<(), String>;
    /// Human-readable location shown on the About screen.
    fn entry_label(&self) -> String;
}

/// The real per-user Start-up entry for the running program.
pub struct SystemAutostart {
    exe: PathBuf,
}

impl SystemAutostart {
    pub fn current() -> Self {
        // A system that starts Jarvis its own way, such as Linux LyfeOS, names
        // the program that does it.
        let exe = std::env::var_os("JARVIS_AUTOSTART_PROGRAM")
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .or_else(|| std::env::current_exe().ok())
            .unwrap_or_else(|| PathBuf::from("jarvis-settings"));
        Self { exe }
    }

    #[cfg(test)]
    pub fn with_exe(exe: PathBuf) -> Self {
        Self { exe }
    }
}

impl Autostart for SystemAutostart {
    fn apply(&self, enabled: bool) -> Result<(), String> {
        apply_system(&self.exe, enabled)
    }

    fn entry_label(&self) -> String {
        system_entry_label()
    }
}

#[cfg(target_os = "linux")]
pub fn autostart_file_path() -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(config_home.join("autostart").join("jarvis-settings.desktop"))
}

#[cfg(target_os = "linux")]
fn apply_system(exe: &Path, enabled: bool) -> Result<(), String> {
    let path = autostart_file_path()
        .ok_or_else(|| "cannot find your configuration folder for the autostart entry".to_string())?;
    apply_linux_file(&path, exe, enabled)
}

#[cfg(target_os = "linux")]
fn system_entry_label() -> String {
    autostart_file_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "~/.config/autostart/jarvis-settings.desktop".to_string())
}

/// Quotes a path for a desktop entry `Exec=` line: spaces stay in one
/// argument and quotes, backslashes, backticks and dollars are escaped.
pub fn desktop_exec_quote(path: &Path) -> String {
    let text = path.display().to_string();
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' | '\\' | '`' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

pub fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=Jarvis\nComment=Start Jarvis Settings with the desktop\nExec={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        desktop_exec_quote(exe)
    )
}

pub fn apply_linux_file(path: &Path, exe: &Path, enabled: bool) -> Result<(), String> {
    if enabled {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(path, desktop_entry(exe))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    } else {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("cannot remove {}: {error}", path.display())),
        }
    }
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "Jarvis";

#[cfg(windows)]
pub fn apply_system(exe: &Path, enabled: bool) -> Result<(), String> {
    apply_windows_value(exe, enabled, RUN_VALUE)
}

#[cfg(windows)]
fn system_entry_label() -> String {
    format!(r"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run ({RUN_VALUE})")
}

#[cfg(windows)]
fn reg_command(args: &[&str]) -> Result<std::process::Output, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("reg");
    command.args(args);
    command.creation_flags(CREATE_NO_WINDOW);
    command
        .output()
        .map_err(|e| format!("cannot run the Windows registry command: {e}"))
}

#[cfg(windows)]
pub fn apply_windows_value(exe: &Path, enabled: bool, value_name: &str) -> Result<(), String> {
    if enabled {
        let quoted = format!("\"{}\"", exe.display());
        let output = reg_command(&[
            "add",
            RUN_KEY,
            "/v",
            value_name,
            "/t",
            "REG_SZ",
            "/d",
            &quoted,
            "/f",
        ])?;
        if !output.status.success() {
            return Err(format!(
                "cannot add the Windows Start-up entry: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        return Ok(());
    }
    let output = reg_command(&["delete", RUN_KEY, "/v", value_name, "/f"])?;
    if output.status.success() {
        return Ok(());
    }
    // Deleting a missing entry is not an error when the switch was already off.
    let query = reg_command(&["query", RUN_KEY, "/v", value_name])?;
    if query.status.success() {
        Err(format!(
            "cannot remove the Windows Start-up entry: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    } else {
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn apply_system(_exe: &Path, _enabled: bool) -> Result<(), String> {
    Err("Start with desktop is not supported on this system.".to_string())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn system_entry_label() -> String {
    "not supported on this system".to_string()
}

pub fn desktop_entry_for_test(exe: &Path) -> String {
    desktop_entry(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_desktop_entry_quotes_paths_with_spaces_and_turns_off_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Nate Smith").join("Jarvis App").join("jarvis-settings");
        let path = dir.path().join("config").join("autostart").join("jarvis-settings.desktop");
        apply_linux_file(&path, &exe, true).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("Exec=\"{}\"", exe.display())), "{text}");
        assert!(text.contains("Terminal=false"), "{text}");
        assert!(text.contains("X-GNOME-Autostart-enabled=true"), "{text}");
        assert!(!text.contains("--open"), "autostart must open the window, not a browser tab: {text}");

        apply_linux_file(&path, &exe, false).unwrap();
        assert!(!path.exists());
        // Turning it off again is safe.
        apply_linux_file(&path, &exe, false).unwrap();
    }

    #[test]
    fn desktop_exec_escaping_keeps_the_whole_path_as_one_argument() {
        let path = PathBuf::from(r#"/home/nate/Jarvis "Beta"/$bin"#);
        assert_eq!(
            desktop_exec_quote(&path),
            r#""/home/nate/Jarvis \"Beta\"/\$bin""#
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn system_autostart_uses_xdg_config_home_and_reports_the_file() {
        // Pure path/entry checks: no real autostart folder is changed here.
        let exe = PathBuf::from("/home/nate with space/.local/bin/jarvis-settings");
        let label = desktop_entry_for_test(&exe);
        assert!(label.contains("Exec=\"/home/nate with space/.local/bin/jarvis-settings\""), "{label}");
        let base = SystemAutostart::with_exe(exe);
        assert!(base.entry_label().ends_with("autostart/jarvis-settings.desktop"), "{}", base.entry_label());
    }

    #[cfg(windows)]
    #[test]
    fn windows_startup_entry_writes_and_removes_only_its_own_value() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Nate Smith").join("Jarvis").join("jarvis-settings.exe");
        let value = format!("JarvisTest{}", std::process::id());
        apply_windows_value(&exe, true, &value).unwrap();
        let query = reg_command(&["query", RUN_KEY, "/v", &value]).unwrap();
        assert!(query.status.success(), "{}", String::from_utf8_lossy(&query.stderr));
        let text = String::from_utf8_lossy(&query.stdout).to_ascii_lowercase();
        let expected = format!("\"{}\"", exe.display()).to_ascii_lowercase();
        assert!(text.contains(&expected), "entry does not hold {expected}: {text}");
        apply_windows_value(&exe, false, &value).unwrap();
        let query = reg_command(&["query", RUN_KEY, "/v", &value]).unwrap();
        assert!(!query.status.success(), "test Start-up value was left behind");
        // Removing it again is safe.
        apply_windows_value(&exe, false, &value).unwrap();
    }
}
