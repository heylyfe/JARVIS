//! Free disk space and how much Jarvis uses.

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct StorageInfo {
    pub path: PathBuf,
    pub exists: bool,
    pub available_bytes: u64,
    pub total_bytes: u64,
    pub jarvis_bytes: u64,
    pub models_bytes: u64,
    pub engines_bytes: u64,
    pub downloads_bytes: u64,
    pub available_text: String,
    pub total_text: String,
    pub jarvis_text: String,
    pub models_text: String,
    pub engines_text: String,
    pub downloads_text: String,
}

/// Human-readable decimal size, the same way release pages list file sizes.
pub fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1_000.0;
    const MB: f64 = 1_000_000.0;
    const GB: f64 = 1_000_000_000.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.2} GB", value / GB)
    } else if value >= MB {
        format!("{:.0} MB", value / MB)
    } else if value >= KB {
        format!("{:.0} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Available and total bytes on the filesystem that holds `path`.
pub fn disk_space(path: &Path) -> Result<(u64, u64), String> {
    let probe = existing_ancestor(path);
    let available = fs2::available_space(&probe)
        .map_err(|error| format!("Cannot read free space for {}: {error}", probe.display()))?;
    let total = fs2::total_space(&probe)
        .map_err(|error| format!("Cannot read total space for {}: {error}", probe.display()))?;
    Ok((available, total))
}

fn existing_ancestor(path: &Path) -> PathBuf {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            return PathBuf::from(".");
        }
    }
    probe
}

/// Total size of all regular files under `path`. Symbolic links are not followed.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else { continue };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            total = total.saturating_add(dir_size(&entry.path()));
        } else if file_type.is_file() {
            total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
        }
    }
    total
}

pub fn storage_info(models_dir: &Path) -> StorageInfo {
    let (available_bytes, total_bytes) = disk_space(models_dir).unwrap_or((0, 0));
    let jarvis_bytes = dir_size(models_dir);
    let engines_bytes = dir_size(&models_dir.join("engines"));
    let downloads_bytes = dir_size(&models_dir.join("downloads"));
    let models_bytes = jarvis_bytes.saturating_sub(engines_bytes.saturating_add(downloads_bytes));
    StorageInfo {
        path: models_dir.to_path_buf(),
        exists: models_dir.is_dir(),
        available_bytes,
        total_bytes,
        jarvis_bytes,
        models_bytes,
        engines_bytes,
        downloads_bytes,
        available_text: human_bytes(available_bytes),
        total_text: human_bytes(total_bytes),
        jarvis_text: human_bytes(jarvis_bytes),
        models_text: human_bytes(models_bytes),
        engines_text: human_bytes(engines_bytes),
        downloads_text: human_bytes(downloads_bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_bytes_matches_release_style_sizes() {
        assert_eq!(human_bytes(1_099_627_808), "1.10 GB");
        assert_eq!(human_bytes(29_523_757), "30 MB");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(15_000_000_000), "15.00 GB");
    }

    #[test]
    fn dir_size_and_storage_breakdown_add_up() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        std::fs::create_dir_all(models.join("engines/llama.cpp/b1")).unwrap();
        std::fs::create_dir_all(models.join("downloads")).unwrap();
        std::fs::write(models.join("brain.gguf"), vec![0u8; 1000]).unwrap();
        std::fs::write(models.join("engines/llama.cpp/b1/llama-server"), vec![0u8; 2000]).unwrap();
        std::fs::write(models.join("downloads/part.bin"), vec![0u8; 500]).unwrap();
        let info = storage_info(&models);
        assert!(info.exists);
        assert_eq!(info.models_bytes, 1000);
        assert_eq!(info.engines_bytes, 2000);
        assert_eq!(info.downloads_bytes, 500);
        assert_eq!(info.jarvis_bytes, 3500);
        assert!(info.total_bytes >= info.available_bytes);
        assert!(info.available_bytes > 0);
    }
}
