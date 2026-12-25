//! `launch.exe` sits at a stable path in each app's Updater root
//! (`%LOCALAPPDATA%\Programs\LyfeOS\<id>\launch.exe`), so shortcuts and shell
//! verbs survive updates. It reads `launch.json` (written by Setup) and the
//! Updater's `current.json`, and starts that release's executable. It never
//! writes anything and never elevates.

use serde::Deserialize;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_JSON: u64 = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LaunchConfig {
    /// `/`-separated path inside the release payload, e.g. `bin/explorer.exe`.
    exe: String,
}

#[derive(Deserialize)]
struct Current {
    format: String,
    release: String,
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(MAX_JSON + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(format!("{} is too large", path.display()));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The executable of the active release under `app_root`.
pub fn resolve(app_root: &Path) -> Result<PathBuf, String> {
    let config: LaunchConfig = read_json(&app_root.join("launch.json"))?;
    let parts: Vec<&str> = config.exe.split('/').collect();
    // Only .exe: std runs .bat/.cmd through cmd.exe, which re-parses arguments.
    let is_exe = config.exe.to_ascii_lowercase().ends_with(".exe");
    if !is_exe
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == ".." || p.contains(['\\', ':']))
    {
        return Err(format!("launch.json: invalid exe path '{}'", config.exe));
    }
    let current: Current = read_json(&app_root.join("current.json"))?;
    let valid_id = current.release.len() == 64
        && current
            .release
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if current.format != "app-current-v1" || !valid_id {
        return Err("current.json: invalid format or release id".to_owned());
    }
    let exe = parts.iter().fold(
        app_root
            .join("releases")
            .join(&current.release)
            .join("payload"),
        |p, part| p.join(part),
    );
    match fs::symlink_metadata(&exe) {
        Ok(m) if m.is_file() => Ok(exe),
        Ok(_) => Err(format!("{} is not a regular file", exe.display())),
        Err(e) => Err(format!("{}: {e}", exe.display())),
    }
}
