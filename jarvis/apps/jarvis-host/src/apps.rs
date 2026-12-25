use jarvis_core::security::display_path;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceAppRoot {
    SystemRoot,
    LocalAppData,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceAppDefinition {
    pub name: &'static str,
    pub phrases: &'static [&'static str],
    pub relative_path: &'static str,
    pub root: VoiceAppRoot,
}

pub const VOICE_APP_DEFINITIONS: &[VoiceAppDefinition] = &[
    VoiceAppDefinition {
        name: "Notepad",
        phrases: &["open notepad", "launch notepad"],
        relative_path: "System32/notepad.exe",
        root: VoiceAppRoot::SystemRoot,
    },
    VoiceAppDefinition {
        name: "Snipping Tool",
        phrases: &["take a screenshot", "take screenshot", "open snipping tool"],
        relative_path: "System32/SnippingTool.exe",
        root: VoiceAppRoot::SystemRoot,
    },
    VoiceAppDefinition {
        name: "Sketch",
        phrases: &["open sketch", "launch sketch"],
        relative_path: "Programs/LyfeOS/sketch/launch.exe",
        root: VoiceAppRoot::LocalAppData,
    },
    VoiceAppDefinition {
        name: "Media",
        phrases: &["open media", "launch media", "play music"],
        relative_path: "Programs/LyfeOS/media/launch.exe",
        root: VoiceAppRoot::LocalAppData,
    },
    VoiceAppDefinition {
        name: "Automation",
        phrases: &["open automation", "launch automation"],
        relative_path: "Programs/LyfeOS/automation/launch.exe",
        root: VoiceAppRoot::LocalAppData,
    },
    VoiceAppDefinition {
        name: "Launcher",
        phrases: &["open launcher", "launch launcher"],
        relative_path: "Programs/LyfeOS/launcher/launch.exe",
        root: VoiceAppRoot::LocalAppData,
    },
    VoiceAppDefinition {
        name: "Updates",
        phrases: &["open updates", "launch updates", "check for updates"],
        relative_path: "Programs/LyfeOS/updates/launch.exe",
        root: VoiceAppRoot::LocalAppData,
    },
    VoiceAppDefinition {
        name: "Review",
        phrases: &["open review", "launch review", "review changes"],
        relative_path: "Programs/LyfeOS/review/launch.exe",
        root: VoiceAppRoot::LocalAppData,
    },
];

#[derive(Clone, Debug)]
pub struct VoiceApp {
    definition: &'static VoiceAppDefinition,
    path: PathBuf,
}

impl VoiceApp {
    pub fn name(&self) -> &'static str {
        self.definition.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn core_command(&self) -> String {
        format!("open {}", display_path(&self.path))
    }
}

#[derive(Clone, Debug, Default)]
pub struct VoiceAppTable {
    apps: Vec<VoiceApp>,
}

impl VoiceAppTable {
    pub fn load(system_root: &Path) -> Result<Self, String> {
        Self::load_with_roots(system_root, system_root)
    }

    pub fn load_with_roots(system_root: &Path, local_app_data: &Path) -> Result<Self, String> {
        let apps = VOICE_APP_DEFINITIONS
            .iter()
            .map(|definition| {
                let root = match definition.root {
                    VoiceAppRoot::SystemRoot => system_root,
                    VoiceAppRoot::LocalAppData => local_app_data,
                };
                let path = root.join(definition.relative_path);
                let metadata = match fs::metadata(&path) {
                    Ok(metadata) => metadata,
                    // Also for System32: Windows 11 has no SnippingTool.exe there.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Ok(None);
                    }
                    Err(error) => {
                        return Err(format!(
                            "voice app {} is unavailable at {}: {error}",
                            definition.name,
                            path.display()
                        ));
                    }
                };
                if !metadata.is_file() {
                    return Err(format!(
                        "voice app {} is not a file: {}",
                        definition.name,
                        path.display()
                    ));
                }
                let path = fs::canonicalize(&path).map_err(|error| {
                    format!("cannot resolve voice app {}: {error}", path.display())
                })?;
                Ok(Some(VoiceApp { definition, path }))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            apps: apps.into_iter().flatten().collect(),
        })
    }

    #[cfg(windows)]
    pub fn load_system() -> Result<Self, String> {
        let system_root = std::env::var_os("SystemRoot")
            .ok_or_else(|| "SystemRoot is not set; cannot locate voice apps".to_string())?;
        let local_app_data = std::env::var_os("LOCALAPPDATA").ok_or_else(|| {
            "LOCALAPPDATA is not set; cannot locate per-user voice apps".to_string()
        })?;
        Self::load_with_roots(Path::new(&system_root), Path::new(&local_app_data))
    }

    /// On Linux and other non-Windows systems the Windows app shortcuts
    /// (Notepad, Snipping Tool, ...) do not exist. The table is empty instead
    /// of stopping live voice, so speech, Echo tasks and Core commands still work.
    #[cfg(not(windows))]
    pub fn load_system() -> Result<Self, String> {
        Ok(Self::default())
    }

    pub fn resolve(&self, text: &str) -> Option<&VoiceApp> {
        let normalized = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        self.apps.iter().find(|app| {
            app.definition
                .phrases
                .iter()
                .any(|phrase| normalized == *phrase)
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = &VoiceApp> {
        self.apps.iter()
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn linux_live_voice_starts_with_no_windows_app_shortcuts() {
        let table = VoiceAppTable::load_system().expect("Linux live voice has no Windows app shortcuts");
        assert!(table.resolve("open notepad").is_none());
        assert_eq!(table.iter().count(), 0);
    }
}
