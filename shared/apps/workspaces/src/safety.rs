use resource_engine::{is_game_path, GAME_FOLDERS};

/// Executables and folders Workspaces never moves: anti-cheat services,
/// game launchers and game install folders. Matching is case-insensitive.
#[derive(Clone, Debug)]
pub struct DenyList {
    /// Exact file names, lower case.
    pub names: Vec<String>,
    /// Substrings of the full path, lower case, backslashes.
    pub path_parts: Vec<String>,
}

const NAMES: &[&str] = &[
    // Anti-cheat
    "easyanticheat.exe",
    "easyanticheat_eos.exe",
    "beservice.exe",
    "beservice_x64.exe",
    "vgc.exe",
    "vgtray.exe",
    "faceit.exe",
    "faceitclient.exe",
    "faceitservice.exe",
    "ricochet.exe",
    "gameguard.exe",
    "xigncode.exe",
    "nprotect.exe",
    // Launchers and overlays
    "steam.exe",
    "steamwebhelper.exe",
    "epicgameslauncher.exe",
    "battle.net.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "eadesktop.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "galaxyclient.exe",
    "xboxpcapp.exe",
    "gamebar.exe",
    "gamebarftserver.exe",
    "rockstarlauncher.exe",
    // Echo desktop agent: its top orb and companion cursor are overlays.
    "echo.exe",
    "freefall-windows.exe",
];

impl Default for DenyList {
    fn default() -> Self {
        Self {
            names: NAMES.iter().map(|s| s.to_string()).collect(),
            path_parts: GAME_FOLDERS.iter().map(|s| s.to_string()).collect(),
        }
    }
}

impl DenyList {
    /// Installed under a known game folder (not just a launcher).
    pub fn is_game(&self, exe: &str) -> bool {
        let path = exe.replace('/', "\\").to_lowercase();
        is_game_path(exe)
            || self
                .path_parts
                .iter()
                .any(|p| !GAME_FOLDERS.contains(&p.as_str()) && path.contains(p.as_str()))
    }

    pub fn denies(&self, exe: &str) -> bool {
        let path = exe.replace('/', "\\").to_lowercase();
        let name = path.rsplit('\\').next().unwrap_or("");
        self.names.iter().any(|n| n == name)
            || self.path_parts.iter().any(|p| path.contains(p.as_str()))
    }
}
