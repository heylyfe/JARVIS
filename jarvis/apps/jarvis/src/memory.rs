use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

pub const MAX_MEMORY_ENTRIES: usize = 32;
pub const MAX_MEMORY_ENTRY_BYTES: usize = 1024;
pub const MAX_MEMORY_TOTAL_BYTES: usize = 16 * 1024;
pub const MAX_MEMORY_CONTEXT_BYTES: usize = 4 * 1024;
const MAX_MEMORY_FILE_BYTES: u64 = 64 * 1024;
const MEMORY_FILE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryEntry {
    pub id: u64,
    pub created_unix_ms: u64,
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryFile {
    version: u32,
    next_id: u64,
    entries: Vec<MemoryEntry>,
}

#[derive(Debug)]
pub struct MemoryStore {
    path: PathBuf,
    next_id: u64,
    entries: Vec<MemoryEntry>,
}

impl MemoryStore {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if path.as_os_str().is_empty() {
            return Err(CoreError::InvalidInput(
                "Persistent memory requires an explicit file path".to_string(),
            ));
        }
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            if !parent.is_dir() {
                return Err(CoreError::InvalidInput(format!(
                    "Memory parent directory does not exist: {}",
                    parent.display()
                )));
            }
        }
        if !path.exists() {
            return Ok(Self {
                path,
                next_id: 1,
                entries: Vec::new(),
            });
        }
        let file = File::open(&path).map_err(|error| {
            CoreError::InvalidInput(format!("Cannot open persistent memory: {error}"))
        })?;
        let mut bytes = Vec::new();
        file.take(MAX_MEMORY_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                CoreError::InvalidInput(format!("Cannot read persistent memory: {error}"))
            })?;
        if bytes.len() as u64 > MAX_MEMORY_FILE_BYTES {
            return Err(CoreError::InvalidInput(
                "Persistent memory file exceeds 64 KiB".to_string(),
            ));
        }
        let file: MemoryFile = serde_json::from_slice(&bytes).map_err(|error| {
            CoreError::InvalidInput(format!("Invalid persistent memory JSON: {error}"))
        })?;
        validate_file(&file)?;
        Ok(Self {
            path,
            next_id: file.next_id,
            entries: file.entries,
        })
    }

    pub fn remember(&mut self, text: &str) -> Result<MemoryEntry> {
        validate_text(text)?;
        if self.entries.len() >= MAX_MEMORY_ENTRIES {
            return Err(CoreError::ResourceExceeded(format!(
                "Persistent memory is full at {MAX_MEMORY_ENTRIES} entries; delete an entry explicitly"
            )));
        }
        let total = self.bytes().saturating_add(text.len());
        if total > MAX_MEMORY_TOTAL_BYTES {
            return Err(CoreError::ResourceExceeded(format!(
                "Persistent memory exceeds the {MAX_MEMORY_TOTAL_BYTES} byte bound; delete an entry explicitly"
            )));
        }
        if self.next_id == u64::MAX {
            return Err(CoreError::ResourceExceeded(
                "Persistent memory ID sequence is exhausted".to_string(),
            ));
        }
        let entry = MemoryEntry {
            id: self.next_id,
            created_unix_ms: now_unix_ms(),
            text: text.trim().to_string(),
        };
        self.entries.push(entry.clone());
        if let Err(error) = self.persist(self.next_id.saturating_add(1)) {
            self.entries.pop();
            return Err(error);
        }
        self.next_id = self.next_id.saturating_add(1);
        Ok(entry)
    }

    pub fn forget(&mut self, id: u64) -> Result<MemoryEntry> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| CoreError::InvalidInput(format!("Memory entry {id} does not exist")))?;
        let removed = self.entries.remove(index);
        if let Err(error) = self.persist(self.next_id) {
            self.entries.insert(index, removed);
            return Err(error);
        }
        Ok(removed)
    }

    pub fn entries(&self) -> &[MemoryEntry] {
        &self.entries
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.text.len()).sum()
    }

    pub fn context_json(&self) -> Option<String> {
        let mut selected = Vec::new();
        let mut bytes = 2usize;
        for entry in self.entries.iter().rev() {
            let Ok(encoded) = serde_json::to_string(entry) else {
                break;
            };
            let comma = usize::from(!selected.is_empty());
            let cost = encoded.len().saturating_add(comma);
            if bytes.saturating_add(cost) > MAX_MEMORY_CONTEXT_BYTES {
                break;
            }
            bytes = bytes.saturating_add(cost);
            selected.push(entry.clone());
        }
        if selected.is_empty() {
            return None;
        }
        selected.reverse();
        serde_json::to_string(&selected).ok()
    }

    fn persist(&self, next_id: u64) -> Result<()> {
        let file = MemoryFile {
            version: MEMORY_FILE_VERSION,
            next_id,
            entries: self.entries.clone(),
        };
        let bytes = serde_json::to_vec(&file)
            .map_err(|error| CoreError::Internal(format!("Cannot encode memory: {error}")))?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp = sibling(&self.path, &format!("tmp-{}-{nonce}", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut output = options.open(&temp).map_err(|error| {
            CoreError::Internal(format!("Cannot create temporary memory file: {error}"))
        })?;
        if let Err(error) = output.write_all(&bytes).and_then(|_| output.sync_all()) {
            drop(output);
            let _ = fs::remove_file(&temp);
            return Err(CoreError::Internal(format!(
                "Cannot persist memory: {error}"
            )));
        }
        drop(output);
        // One rename replaces the old file on every platform. Moving the old
        // file aside first left a window where a crash lost all memory.
        if let Err(error) = fs::rename(&temp, &self.path) {
            let _ = fs::remove_file(&temp);
            return Err(CoreError::Internal(format!(
                "Cannot replace persistent memory: {error}"
            )));
        }
        Ok(())
    }
}

fn validate_file(file: &MemoryFile) -> Result<()> {
    if file.version != MEMORY_FILE_VERSION || file.next_id == 0 {
        return Err(CoreError::InvalidInput(
            "Unsupported persistent memory version or ID sequence".to_string(),
        ));
    }
    if file.entries.len() > MAX_MEMORY_ENTRIES {
        return Err(CoreError::InvalidInput(
            "Persistent memory contains too many entries".to_string(),
        ));
    }
    let mut ids = BTreeSet::new();
    let mut total = 0usize;
    let mut maximum_id = 0;
    for entry in &file.entries {
        if entry.id == 0 || !ids.insert(entry.id) {
            return Err(CoreError::InvalidInput(
                "Persistent memory IDs must be positive and unique".to_string(),
            ));
        }
        validate_text(&entry.text)?;
        total = total.saturating_add(entry.text.len());
        maximum_id = maximum_id.max(entry.id);
    }
    if total > MAX_MEMORY_TOTAL_BYTES || file.next_id <= maximum_id {
        return Err(CoreError::InvalidInput(
            "Persistent memory exceeds its bounds or has an invalid next ID".to_string(),
        ));
    }
    Ok(())
}

fn validate_text(text: &str) -> Result<()> {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_MEMORY_ENTRY_BYTES
        || trimmed.chars().count() > 512
        || trimmed
            .chars()
            .any(|character| character.is_control() && !character.is_whitespace())
    {
        return Err(CoreError::InvalidInput(format!(
            "Memory text must be non-empty, at most 512 characters/{MAX_MEMORY_ENTRY_BYTES} bytes, and contain no unsupported controls"
        )));
    }
    Ok(())
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("memory.json");
    path.with_file_name(format!(".{name}.{suffix}"))
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}
