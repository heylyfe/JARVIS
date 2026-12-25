use crate::fs::FsBackend;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const RECENT_FORMAT_VERSION: u32 = 1;
pub const MAX_RECENT_FILES: usize = 20;

#[derive(Debug, Serialize, Deserialize)]
struct RecentFile {
    format_version: u32,
    paths: Vec<PathBuf>,
}

pub struct RecentStore {
    fs: Arc<dyn FsBackend>,
    path: PathBuf,
    paths: Vec<PathBuf>,
    loaded: bool,
}

impl RecentStore {
    pub fn new(fs: Arc<dyn FsBackend>, data_dir: &Path) -> Self {
        Self {
            fs,
            path: data_dir.join("recent.json"),
            paths: Vec::new(),
            loaded: false,
        }
    }

    pub fn paths(&mut self) -> io::Result<Vec<PathBuf>> {
        self.ensure_loaded()?;
        Ok(self.paths.clone())
    }

    pub fn record(&mut self, path: &Path) -> io::Result<()> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "recent files require absolute paths",
            ));
        }
        self.ensure_loaded()?;
        self.paths.retain(|existing| existing != path);
        self.paths.insert(0, path.to_path_buf());
        self.paths.truncate(MAX_RECENT_FILES);
        self.save()
    }

    fn ensure_loaded(&mut self) -> io::Result<()> {
        if self.loaded {
            return Ok(());
        }
        if !self.fs.is_file(&self.path) {
            self.loaded = true;
            return Ok(());
        }
        let bytes = self.fs.read_all(&self.path)?;
        let recent: RecentFile = serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if recent.format_version != RECENT_FORMAT_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsupported recent format {}", recent.format_version),
            ));
        }
        if recent.paths.iter().any(|path| !path.is_absolute()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "recent files contain a relative path",
            ));
        }
        self.paths = recent.paths;
        let mut unique = Vec::with_capacity(self.paths.len());
        for path in self.paths.drain(..) {
            if !unique.contains(&path) {
                unique.push(path);
            }
        }
        self.paths = unique;
        self.paths.truncate(MAX_RECENT_FILES);
        self.loaded = true;
        Ok(())
    }

    fn save(&self) -> io::Result<()> {
        let recent = RecentFile {
            format_version: RECENT_FORMAT_VERSION,
            paths: self.paths.clone(),
        };
        let json = serde_json::to_string_pretty(&recent)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        self.fs.write_atomic(&self.path, json.as_bytes())
    }
}
