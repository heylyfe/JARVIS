//! Crash-safe autosave and session restore.
//!
//! State lives in the per-user data dir (`%APPDATA%\LyfeOS\Notepad` on
//! Windows): `session.json` plus `autosave/` files. Every write goes through
//! [`FsBackend::write_atomic`], so a crash mid-write leaves the previous
//! session intact.
//!
//! Two autosave kinds keep recovery cheap even for huge files:
//!
//! - `Script`: the tab's undo script (the forward commands from the root to
//!   the current node) is stored in `session.json`. Restore reopens the
//!   original file and replays the commands. Cost is proportional to the
//!   edits, not the file size. If the file changed externally since the
//!   session was recorded (length or mtime differ), the script is NOT
//!   replayed onto it; the entry is reported as a recovery warning instead.
//! - `FullText`: unnamed tabs store their whole text in
//!   `autosave/tab-<id>.txt` (UTF-8, atomic).
//!
//! Scripts are capped ([`MAX_SCRIPT_COMMANDS`]); beyond the cap the tab
//! switches to `FullText`.

use crate::encoding::{Encoding, LineEnding};
use crate::fs::FsBackend;
use crate::undo::Command;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

pub const SESSION_FORMAT_VERSION: u32 = 1;
pub const MAX_SCRIPT_COMMANDS: usize = 10_000;

/// How a dirty tab's content is preserved for crash recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutosaveKind {
    None,
    Script,
    FullText,
}

/// Serializable state of one tab.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionTab {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub encoding: Encoding,
    pub bom: bool,
    pub line_ending: LineEnding,
    pub enter_ending: LineEnding,
    pub dirty: bool,
    pub autosave_kind: AutosaveKind,
    pub autosave_file: Option<PathBuf>,
    /// Forward commands from the undo root to the current node (Script kind).
    pub script: Vec<Command>,
    /// File identity when the session was recorded, for external-change
    /// detection before replaying a script.
    pub base_len_bytes: u64,
    pub base_modified_ms: u64,
    pub cursors: Vec<(usize, usize)>,
    pub scroll_line: usize,
    pub wrap: bool,
    pub wrap_width: usize,
    pub zoom: f32,
    pub updated_ms: u64,
}

/// The persisted session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionFile {
    pub format_version: u32,
    pub tabs: Vec<SessionTab>,
    pub active: usize,
}

pub fn session_path(data_dir: &Path) -> PathBuf {
    data_dir.join("session.json")
}

pub fn autosave_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("autosave")
}

pub fn autosave_path(data_dir: &Path, tab_id: u64) -> PathBuf {
    autosave_dir(data_dir).join(format!("tab-{tab_id}.txt"))
}

/// Atomically persist the session.
pub fn save_session(fs: &dyn FsBackend, data_dir: &Path, session: &SessionFile) -> io::Result<()> {
    let json = serde_json::to_string_pretty(session)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs.write_atomic(&session_path(data_dir), json.as_bytes())
}

/// Load the session. A missing file is `Ok(None)`; a corrupt file is an
/// error (the caller must not silently discard it).
pub fn load_session(fs: &dyn FsBackend, data_dir: &Path) -> io::Result<Option<SessionFile>> {
    let path = session_path(data_dir);
    if !fs.is_file(&path) {
        return Ok(None);
    }
    let bytes = fs.read_all(&path)?;
    let session: SessionFile = serde_json::from_slice(&bytes)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if session.format_version != SESSION_FORMAT_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported session format {}", session.format_version),
        ));
    }
    Ok(Some(session))
}

/// Atomically write a full-text autosave (UTF-8).
pub fn write_autosave_text(fs: &dyn FsBackend, path: &Path, text: &str) -> io::Result<()> {
    fs.write_atomic(path, text.as_bytes())
}

pub fn read_autosave_text(fs: &dyn FsBackend, path: &Path) -> io::Result<String> {
    let bytes = fs.read_all(path)?;
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Remove an autosave file after a successful explicit save. Missing files
/// are not an error.
pub fn remove_autosave(fs: &dyn FsBackend, path: &Path) -> io::Result<()> {
    if fs.exists(path) {
        fs.remove_file(path)?;
    }
    Ok(())
}
