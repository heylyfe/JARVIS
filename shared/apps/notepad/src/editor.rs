//! The headless editor application: tabs, cursors, editing commands, find
//! and replace, atomic saves, autosave and session restore, and the view
//! model a front-end renders.
//!
//! Everything here is UI-framework neutral and driven through [`App`]; the
//! Windows front-end and the tests use the same API.

use crate::board::{self, Card, Column};
use crate::buffer::{Buffer, BufferError};
use crate::encoding::{self, EncodeError, Encoding, LineEnding, LineEndingCounts};
use crate::find::{self, FindError, FindOptions, Match};
use crate::fs::FsBackend;
use crate::highlight::{highlight_colored, ColoredSpan, Highlighter};
use crate::recent::RecentStore;
use crate::session::{self, AutosaveKind, SessionFile, SessionTab};
use crate::theme::Theme;
use crate::undo::{Command, UndoTree};
use crate::vault::{Vault, VaultError};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use syntax_highlight::Language;

pub type TabId = u64;

/// Files at or below this size are scanned fully at open; larger files open
/// lazily (first chunk only) and scan in the background.
pub const DEFAULT_LARGE_FILE_THRESHOLD: u64 = 8 * 1024 * 1024;
/// Viewport height used by [`App::view`] when the caller does not specify
/// one.
pub const DEFAULT_VIEWPORT_LINES: usize = 40;
/// Names the undo steps of the board, see [`App::board_undo`].
const BOARD: &str = "board";
/// Save point of a restored text that no file holds: no undo step reaches it,
/// so the text stays unsaved until it is saved.
const NEVER_SAVED: usize = usize::MAX;

/// Errors from editor operations. Encoding problems are explicit errors,
/// never silent replacements.
#[derive(Debug)]
pub enum EditorError {
    Io(io::Error),
    Buffer(BufferError),
    Encode(EncodeError),
    Find(FindError),
    Vault(VaultError),
    NoSuchTab(TabId),
    UnnamedTab,
    UnsavedChanges(TabId),
    Message(String),
}

impl fmt::Display for EditorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Buffer(e) => write!(f, "buffer error: {e}"),
            Self::Encode(e) => write!(f, "encode error: {e}"),
            Self::Find(e) => write!(f, "find error: {e}"),
            Self::Vault(e) => write!(f, "vault error: {e}"),
            Self::NoSuchTab(id) => write!(f, "no such tab: {id}"),
            Self::UnnamedTab => write!(f, "tab has no file path; use save-as"),
            Self::UnsavedChanges(id) => write!(f, "tab {id} has unsaved changes"),
            Self::Message(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for EditorError {}

impl From<io::Error> for EditorError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<BufferError> for EditorError {
    fn from(e: BufferError) -> Self {
        Self::Buffer(e)
    }
}
impl From<EncodeError> for EditorError {
    fn from(e: EncodeError) -> Self {
        Self::Encode(e)
    }
}
impl From<FindError> for EditorError {
    fn from(e: FindError) -> Self {
        Self::Find(e)
    }
}
impl From<VaultError> for EditorError {
    fn from(e: VaultError) -> Self {
        Self::Vault(e)
    }
}

/// Per-user configuration and paths. User level only: nothing here touches
/// the registry, other users, or system locations.
#[derive(Debug, Clone)]
pub struct Config {
    /// `%APPDATA%\LyfeOS\Notepad` on Windows, XDG data home elsewhere.
    pub data_dir: PathBuf,
    /// Default vault: `%USERPROFILE%\Documents\LyfeOS Notes` on Windows.
    pub default_vault: PathBuf,
    pub autosave_after_edits: u32,
    pub autosave_after_ms: u64,
    pub large_file_threshold: u64,
    pub scan_step_chunks: usize,
    pub wrap: bool,
    pub wrap_width: usize,
    /// Ending inserted by Enter in new/empty buffers.
    pub enter_ending_default: LineEnding,
}

impl Config {
    /// Defaults derived from the user's environment.
    pub fn for_user() -> Self {
        let data_dir = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("LyfeOS")
            .join("Notepad");
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            data_dir,
            default_vault: home.join("Documents").join("LyfeOS Notes"),
            autosave_after_edits: 8,
            autosave_after_ms: 5_000,
            large_file_threshold: DEFAULT_LARGE_FILE_THRESHOLD,
            scan_step_chunks: 4,
            wrap: false,
            wrap_width: 100,
            enter_ending_default: if cfg!(windows) {
                LineEnding::Crlf
            } else {
                LineEnding::Lf
            },
        }
    }

    /// A configuration rooted at an explicit data dir (tests, portable use).
    pub fn for_data_dir(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            ..Self::for_user()
        }
    }
}

/// A caret with an optional selection, as char offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub caret: usize,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            caret: pos,
        }
    }

    pub fn range(&self) -> (usize, usize) {
        if self.anchor <= self.caret {
            (self.anchor, self.caret)
        } else {
            (self.caret, self.anchor)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.caret
    }
}

/// One open document.
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub path: Option<PathBuf>,
    pub buffer: Buffer,
    pub encoding: Encoding,
    pub bom: bool,
    /// Detected line-ending style (may be `Mixed`).
    pub line_ending: LineEnding,
    /// Ending inserted by Enter.
    pub enter_ending: LineEnding,
    pub dirty: bool,
    pub cursors: Vec<Selection>,
    pub undo: UndoTree,
    /// Undo node at the last successful save (or open).
    pub save_point: Option<usize>,
    pub wrap: bool,
    pub wrap_width: usize,
    pub zoom: f32,
    pub scroll_line: usize,
    pub highlighter: Highlighter,
    pub edits_since_autosave: u32,
    pub last_autosave_ms: u64,
    pub autosave_kind: AutosaveKind,
    pub autosave_file: Option<PathBuf>,
    pub base_len_bytes: u64,
    pub base_modified_ms: u64,
}

impl Tab {
    fn new(id: TabId, title: String, buffer: Buffer, config: &Config) -> Self {
        Self {
            id,
            title,
            path: None,
            buffer,
            encoding: Encoding::Utf8,
            bom: false,
            line_ending: config.enter_ending_default,
            enter_ending: config.enter_ending_default,
            dirty: false,
            cursors: vec![Selection::caret(0)],
            undo: UndoTree::new(),
            save_point: None,
            wrap: config.wrap,
            wrap_width: config.wrap_width,
            zoom: 1.0,
            scroll_line: 0,
            highlighter: Highlighter::Plain,
            edits_since_autosave: 0,
            last_autosave_ms: 0,
            autosave_kind: AutosaveKind::None,
            autosave_file: None,
            base_len_bytes: 0,
            base_modified_ms: 0,
        }
    }

    /// Primary cursor (the first one).
    pub fn primary(&self) -> Selection {
        self.cursors.first().copied().unwrap_or(Selection::caret(0))
    }

    fn clamp_cursors(&mut self) {
        let len = self.buffer.scanned_len();
        for c in self.cursors.iter_mut() {
            c.anchor = c.anchor.min(len);
            c.caret = c.caret.min(len);
        }
    }

    fn restore_view(&mut self, entry: &SessionTab) {
        self.wrap = entry.wrap;
        self.wrap_width = entry.wrap_width;
        self.zoom = entry.zoom;
        self.scroll_line = entry.scroll_line;
        self.cursors = restore_cursors(&entry.cursors);
        self.clamp_cursors();
    }

    fn recompute_dirty(&mut self) {
        let baseline = self.save_point.unwrap_or(self.undo.root());
        self.dirty = self.undo.current() != baseline;
    }
}

/// The visible status bar model, including the encoding indicator.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusLine {
    pub title: String,
    pub path: Option<PathBuf>,
    /// e.g. `UTF-8`, `UTF-16 LE (BOM)`, `Windows-1252`.
    pub encoding_indicator: String,
    /// `CRLF`, `LF`, `CR` or `mixed`.
    pub line_ending: String,
    pub line: usize,
    pub col: usize,
    /// `None` while the background scan is incomplete.
    pub line_count: Option<usize>,
    pub dirty: bool,
    pub zoom: f32,
    /// `Plain text` or the language name.
    pub language: String,
    pub scan_complete: bool,
    pub scanned_chars: usize,
    pub total_chars: Option<usize>,
    /// Last notice or error for the status bar.
    pub message: Option<String>,
}

/// One visual (possibly wrapped) line with colored spans.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewLine {
    pub text: String,
    pub spans: Vec<ColoredSpan>,
}

/// Everything a front-end needs to paint the active tab.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewModel {
    pub status: StatusLine,
    pub tabs: Vec<String>,
    pub active_tab: usize,
    pub lines: Vec<ViewLine>,
    /// (visual line index, char column) per cursor, 0-based.
    pub cursors: Vec<(usize, usize)>,
    pub wrap: bool,
}

/// Result of [`App::restore_session`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreReport {
    pub restored: usize,
    pub warnings: Vec<String>,
}

/// The headless editor application.
pub struct App {
    fs: Arc<dyn FsBackend>,
    config: Config,
    tabs: Vec<Tab>,
    active: usize,
    next_tab_id: TabId,
    untitled_counter: u32,
    clock_override: Option<u64>,
    message: Option<String>,
    restoring: bool,
    recent: RecentStore,
    pub vault: Option<Vault>,
}

impl App {
    pub fn new(fs: Arc<dyn FsBackend>, config: Config) -> Self {
        let recent = RecentStore::new(fs.clone(), &config.data_dir);
        Self {
            fs,
            config,
            tabs: Vec::new(),
            active: 0,
            next_tab_id: 1,
            untitled_counter: 0,
            clock_override: None,
            message: None,
            restoring: false,
            recent,
            vault: None,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn fs(&self) -> &Arc<dyn FsBackend> {
        &self.fs
    }

    pub fn recent_files(&mut self) -> Result<Vec<PathBuf>, EditorError> {
        Ok(self.recent.paths()?)
    }

    pub fn open_recent(&mut self, index: usize) -> Result<TabId, EditorError> {
        let path = self
            .recent
            .paths()?
            .get(index)
            .cloned()
            .ok_or_else(|| EditorError::Message(format!("no recent file at index {index}")))?;
        self.open_file(&path)
    }

    pub fn set_wrap_defaults(&mut self, wrap: bool, width: usize) {
        self.config.wrap = wrap;
        self.config.wrap_width = width.max(1);
        for tab in &mut self.tabs {
            tab.wrap = wrap;
            tab.wrap_width = width.max(1);
        }
    }

    pub fn notify(&mut self, message: impl Into<String>) {
        self.message = Some(message.into());
    }

    pub fn clear_notice(&mut self) {
        self.message = None;
    }

    /// Override the clock (tests). `None` returns to real time.
    pub fn set_clock(&mut self, now_ms: Option<u64>) {
        self.clock_override = now_ms;
    }

    pub fn now_ms(&self) -> u64 {
        self.clock_override.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        })
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn tab(&self, id: TabId) -> Result<&Tab, EditorError> {
        self.tabs
            .iter()
            .find(|t| t.id == id)
            .ok_or(EditorError::NoSuchTab(id))
    }

    pub fn tab_mut(&mut self, id: TabId) -> Result<&mut Tab, EditorError> {
        self.tabs
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or(EditorError::NoSuchTab(id))
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    pub fn active_tab_id(&self) -> Option<TabId> {
        self.active_tab().map(|t| t.id)
    }

    pub fn activate_tab(&mut self, id: TabId) -> Result<(), EditorError> {
        let idx = self
            .tabs
            .iter()
            .position(|t| t.id == id)
            .ok_or(EditorError::NoSuchTab(id))?;
        self.active = idx;
        Ok(())
    }

    pub fn cycle_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.active = (self.active + 1) % self.tabs.len();
        }
    }

    fn alloc_id(&mut self) -> TabId {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        id
    }

    /// Open a file. Small files are scanned fully; large files open lazily
    /// with the first chunk ready and scan in the background.
    pub fn open_file(&mut self, path: &Path) -> Result<TabId, EditorError> {
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()?.join(path)
        };
        let path = absolute.as_path();
        if let Some(index) = self.tabs.iter().position(|tab| {
            tab.path
                .as_deref()
                .is_some_and(|open| same_path(open, path))
        }) {
            self.active = index;
            self.record_recent(path);
            return Ok(self.tabs[index].id);
        }
        let meta = self.fs.meta(path)?;
        let (mut buffer, detection) = if meta.len_bytes <= self.config.large_file_threshold {
            // Read whole, so nothing is read again after the file changes on
            // disk, and the encoding is judged on every byte.
            let bytes = self.fs.read_all(path)?;
            let detection = encoding::detect(&bytes);
            let text = encoding::decode(detection, &bytes).map_err(BufferError::from)?;
            (Buffer::from_text(&text), detection)
        } else {
            let (mut buffer, detection) = Buffer::open_file(self.fs.clone(), path)?;
            buffer.scan_step(1)?;
            (buffer, detection)
        };
        let counts = sample_line_endings(&mut buffer)?;
        let id = self.alloc_id();
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string());
        let mut tab = Tab::new(id, title, buffer, &self.config);
        tab.path = Some(path.to_path_buf());
        tab.encoding = detection.encoding;
        tab.bom = detection.bom;
        tab.line_ending = counts.style();
        tab.enter_ending = if counts.style() == LineEnding::Mixed {
            counts.dominant()
        } else {
            counts.style()
        };
        if counts.crlf + counts.lf + counts.cr == 0 {
            tab.enter_ending = self.config.enter_ending_default;
        }
        tab.highlighter = Highlighter::for_path(path);
        tab.save_point = Some(tab.undo.root());
        tab.base_len_bytes = meta.len_bytes;
        tab.base_modified_ms = meta.modified_ms;
        tab.last_autosave_ms = self.now_ms();
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.save_session_now()?;
        self.record_recent(path);
        Ok(id)
    }

    fn record_recent(&mut self, path: &Path) {
        if let Err(error) = self.recent.record(path) {
            self.notify(format!(
                "opened {}, but recent history could not be saved: {error}",
                path.display()
            ));
        }
    }

    /// A new empty unnamed tab.
    pub fn new_tab(&mut self) -> TabId {
        self.untitled_counter += 1;
        let id = self.alloc_id();
        let title = format!("Untitled-{}", self.untitled_counter);
        let buffer = Buffer::from_text("");
        let mut tab = Tab::new(id, title, buffer, &self.config);
        tab.last_autosave_ms = self.now_ms();
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        id
    }

    /// Close a tab. Refuses when the tab has unsaved changes; use
    /// [`App::save_tab`] first or [`App::close_tab_force`].
    pub fn close_tab(&mut self, id: TabId) -> Result<(), EditorError> {
        let tab = self.tab(id)?;
        if tab.dirty {
            return Err(EditorError::UnsavedChanges(id));
        }
        self.remove_tab(id);
        Ok(())
    }

    /// Close a tab, discarding unsaved changes (explicit caller decision).
    pub fn close_tab_force(&mut self, id: TabId) -> Result<(), EditorError> {
        self.tab(id)?;
        self.remove_tab(id);
        Ok(())
    }

    fn remove_tab(&mut self, id: TabId) {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == id) {
            let tab = self.tabs.remove(idx);
            if let Some(path) = tab.autosave_file {
                let _ = session::remove_autosave(self.fs.as_ref(), &path);
            }
            if self.active >= self.tabs.len() {
                self.active = self.tabs.len().saturating_sub(1);
            } else if idx < self.active {
                self.active -= 1;
            }
        }
        let _ = self.save_session_now();
    }

    /// Atomically save a tab to its path. Fails explicitly (leaving the tab
    /// dirty) when characters are unmappable in the tab's encoding.
    pub fn save_tab(&mut self, id: TabId) -> Result<(), EditorError> {
        let path = self.tab(id)?.path.clone().ok_or(EditorError::UnnamedTab)?;
        self.write_tab_to_path(id, &path)
    }

    /// Save a tab to a new path (sets the tab's path, title and highlighter).
    pub fn save_tab_as(&mut self, id: TabId, path: &Path) -> Result<(), EditorError> {
        self.write_tab_to_path(id, path)?;
        let tab = self.tab_mut(id)?;
        tab.path = Some(path.to_path_buf());
        tab.title = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| tab.title.clone());
        tab.highlighter = Highlighter::for_path(path);
        self.save_session_now()?;
        Ok(())
    }

    fn write_tab_to_path(&mut self, id: TabId, path: &Path) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        let text = tab.buffer.text()?;
        let bytes = encoding::encode(tab.encoding, tab.bom, &text)?;
        self.fs.write_atomic(path, &bytes)?;
        let meta = self.fs.meta(path)?;
        let tab = self.tab_mut(id)?;
        if tab.buffer.source_path().is_some() {
            // A lazy buffer reads parts of the file again when it needs them,
            // and that file has just been replaced.
            tab.buffer = Buffer::from_text(&text);
        }
        tab.dirty = false;
        tab.save_point = Some(tab.undo.current());
        tab.base_len_bytes = meta.len_bytes;
        tab.base_modified_ms = meta.modified_ms;
        tab.edits_since_autosave = 0;
        tab.autosave_kind = AutosaveKind::None;
        if let Some(autosave) = tab.autosave_file.take() {
            session::remove_autosave(self.fs.as_ref(), &autosave)?;
        }
        self.message = Some(format!("Saved {}", path.display()));
        self.save_session_now()?;
        Ok(())
    }

    /// Apply a command to the active tab as one undo step.
    fn apply_command(&mut self, id: TabId, command: Command) -> Result<(), EditorError> {
        let label = command.label();
        let tab = self.tab_mut(id)?;
        let inverse = command.apply(&mut tab.buffer)?;
        tab.undo.record(command, inverse, label);
        tab.recompute_dirty();
        tab.edits_since_autosave += 1;
        tab.clamp_cursors();
        self.maybe_autosave(id)?;
        Ok(())
    }

    /// Insert text at every cursor, replacing selections. One undo step.
    pub fn insert_text(&mut self, id: TabId, text: &str) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        let mut ops: Vec<(usize, usize, Command, usize)> = Vec::new();
        for (index, cursor) in tab.cursors.iter().enumerate() {
            let (start, end) = cursor.range();
            let inserted = text.chars().count();
            if start == end {
                ops.push((
                    index,
                    start,
                    Command::Insert {
                        pos: start,
                        text: text.to_string(),
                    },
                    start + inserted,
                ));
            } else {
                let old = tab.buffer.slice(start, end)?;
                ops.push((
                    index,
                    start,
                    Command::Replace {
                        pos: start,
                        old,
                        new: text.to_string(),
                    },
                    start + inserted,
                ));
            }
        }
        ops.sort_by_key(|(_, pos, _, _)| *pos);
        ops.reverse();
        let cmds: Vec<Command> = ops.iter().map(|(_, _, c, _)| c.clone()).collect();
        let mut new_carets: Vec<usize> = vec![0; ops.len()];
        for (index, _, _, caret) in &ops {
            new_carets[*index] = *caret;
        }
        let command = Command::Composite {
            label: "typing".to_string(),
            cmds,
        };
        self.apply_command(id, command)?;
        let tab = self.tab_mut(id)?;
        tab.cursors = new_carets.into_iter().map(Selection::caret).collect();
        Ok(())
    }

    /// Insert the tab's Enter line ending at every cursor.
    pub fn insert_newline(&mut self, id: TabId) -> Result<(), EditorError> {
        let ending = self.tab(id)?.enter_ending.as_str().to_string();
        self.insert_text(id, &ending)
    }

    /// Backspace at every cursor (deletes the selection when non-empty).
    pub fn backspace(&mut self, id: TabId) -> Result<(), EditorError> {
        self.delete_at_cursors(id, true)
    }

    /// Forward delete at every cursor.
    pub fn delete_forward(&mut self, id: TabId) -> Result<(), EditorError> {
        self.delete_at_cursors(id, false)
    }

    fn delete_at_cursors(&mut self, id: TabId, backward: bool) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        let mut ops: Vec<(usize, usize, Command, usize)> = Vec::new();
        for (index, cursor) in tab.cursors.iter().enumerate() {
            let (start, end) = cursor.range();
            if start != end {
                let old = tab.buffer.slice(start, end)?;
                ops.push((
                    index,
                    start,
                    Command::Delete {
                        pos: start,
                        text: old,
                    },
                    start,
                ));
            } else if backward && start > 0 {
                let ch = tab.buffer.char_at(start - 1)?;
                ops.push((
                    index,
                    start - 1,
                    Command::Delete {
                        pos: start - 1,
                        text: ch.to_string(),
                    },
                    start - 1,
                ));
            } else if !backward && end < tab.buffer.scanned_len() {
                let ch = tab.buffer.char_at(end)?;
                ops.push((
                    index,
                    end,
                    Command::Delete {
                        pos: end,
                        text: ch.to_string(),
                    },
                    end,
                ));
            }
        }
        if ops.is_empty() {
            return Ok(());
        }
        let mut new_carets: Vec<usize> = tab.cursors.iter().map(|c| c.caret).collect();
        ops.sort_by_key(|(_, pos, _, _)| *pos);
        ops.reverse();
        let cmds: Vec<Command> = ops.iter().map(|(_, _, c, _)| c.clone()).collect();
        for (index, _, _, caret) in &ops {
            new_carets[*index] = *caret;
        }
        let command = Command::Composite {
            label: "delete".to_string(),
            cmds,
        };
        self.apply_command(id, command)?;
        let tab = self.tab_mut(id)?;
        tab.cursors = new_carets.into_iter().map(Selection::caret).collect();
        Ok(())
    }

    /// Reads the file again when another program changed it. `true` when it
    /// did. A tab with unsaved text stays as it is and gives an error.
    pub fn follow_file(&mut self, id: TabId) -> Result<bool, EditorError> {
        let fs = self.fs.clone();
        let tab = self.tab_mut(id)?;
        let Some(path) = tab.path.clone() else {
            return Ok(false);
        };
        let meta = fs.meta(&path)?;
        if (meta.len_bytes, meta.modified_ms) == (tab.base_len_bytes, tab.base_modified_ms) {
            return Ok(false);
        }
        if tab.dirty {
            return Err(EditorError::Message(
                "another program changed this note, and it has unsaved text here".to_string(),
            ));
        }
        let (mut buffer, detection) = Buffer::open_file(fs, &path)?;
        buffer.scan_all()?;
        tab.buffer = buffer;
        tab.encoding = detection.encoding;
        tab.bom = detection.bom;
        // Old steps would undo at places that have moved.
        tab.undo = UndoTree::new();
        tab.save_point = Some(tab.undo.root());
        tab.base_len_bytes = meta.len_bytes;
        tab.base_modified_ms = meta.modified_ms;
        tab.clamp_cursors();
        Ok(true)
    }

    /// The tasks of a tab as cards.
    pub fn board_cards(&mut self, id: TabId) -> Result<Vec<Card>, EditorError> {
        Ok(board::cards(&self.tab_mut(id)?.buffer.text()?))
    }

    /// Moves a card and saves the note.
    pub fn board_move(&mut self, id: TabId, card: &Card, to: Column) -> Result<(), EditorError> {
        self.board_edit(id, |text| board::moved(text, card, to))
    }

    /// Adds a card to Todo and saves the note.
    pub fn board_add(&mut self, id: TabId, card: &str) -> Result<(), EditorError> {
        self.board_edit(id, |text| Some(board::added(text, card)))
    }

    /// Takes back the last change of the board, unless something else changed
    /// after it. `false` when there is none.
    pub fn board_undo(&mut self, id: TabId) -> Result<bool, EditorError> {
        self.follow_file(id)?;
        if !self.can_undo_board(id) {
            return Ok(false);
        }
        let save = !self.tab(id)?.dirty;
        self.undo(id)?;
        self.save_board(id, save)?;
        Ok(true)
    }

    pub fn can_undo_board(&self, id: TabId) -> bool {
        self.tab(id)
            .is_ok_and(|tab| tab.undo.can_undo() && tab.undo.label_of(tab.undo.current()) == BOARD)
    }

    fn board_edit(
        &mut self,
        id: TabId,
        change: impl FnOnce(&str) -> Option<String>,
    ) -> Result<(), EditorError> {
        self.follow_file(id)?;
        let tab = self.tab_mut(id)?;
        let save = !tab.dirty;
        let before = tab.buffer.text()?;
        let after = change(&before)
            .ok_or_else(|| EditorError::Message("the note changed, try again".to_string()))?;
        if after == before {
            return Ok(());
        }
        let same = |(a, b): &(char, char)| a == b;
        let start = before.chars().zip(after.chars()).take_while(same).count();
        let (old, new) = (before.chars().count(), after.chars().count());
        let room = old.min(new) - start;
        let ends = before.chars().rev().zip(after.chars().rev());
        let end = ends.take(room).take_while(same).count();
        let middle = |text: &str, count: usize| text.chars().skip(start).take(count).collect();
        let command = Command::Composite {
            label: BOARD.to_string(),
            cmds: vec![Command::Replace {
                pos: start,
                old: middle(&before, old - start - end),
                new: middle(&after, new - start - end),
            }],
        };
        self.apply_command(id, command)?;
        self.save_board(id, save)
    }

    /// A note without other unsaved text is saved at once, so agents see it.
    fn save_board(&mut self, id: TabId, save: bool) -> Result<(), EditorError> {
        if save && self.tab(id)?.path.is_some() {
            self.save_tab(id)?;
        }
        Ok(())
    }

    pub fn undo(&mut self, id: TabId) -> Result<Option<String>, EditorError> {
        let tab = self.tab_mut(id)?;
        let label = tab.undo.undo(&mut tab.buffer)?;
        if label.is_some() {
            tab.recompute_dirty();
            tab.edits_since_autosave += 1;
            tab.clamp_cursors();
        }
        self.maybe_autosave(id)?;
        Ok(label)
    }

    pub fn redo(&mut self, id: TabId) -> Result<Option<String>, EditorError> {
        let tab = self.tab_mut(id)?;
        let label = tab.undo.redo(&mut tab.buffer)?;
        if label.is_some() {
            tab.recompute_dirty();
            tab.edits_since_autosave += 1;
            tab.clamp_cursors();
        }
        self.maybe_autosave(id)?;
        Ok(label)
    }

    /// Find the next match from the primary caret. Scans the document fully
    /// first (one sequential pass with bounded memory), then searches.
    /// Selects the match. `wrap` continues from the start.
    pub fn find_next(
        &mut self,
        id: TabId,
        query: &str,
        opts: &FindOptions,
        wrap: bool,
    ) -> Result<Option<Match>, EditorError> {
        let tab = self.tab_mut(id)?;
        if !tab.buffer.is_fully_scanned() {
            tab.buffer.scan_all()?;
        }
        let from = tab.primary().caret;
        let scanned = tab.buffer.scanned_len();
        let text = tab.buffer.slice(0, scanned)?;
        let found = find::find_next(&text, query, from, opts, wrap)?;
        if let Some(m) = found {
            tab.cursors = vec![Selection {
                anchor: m.start,
                caret: m.end,
            }];
        }
        Ok(found)
    }

    /// Replace the primary selection (typically a find match) with plain
    /// text. One undo step.
    pub fn replace_current(&mut self, id: TabId, replacement: &str) -> Result<bool, EditorError> {
        let tab = self.tab_mut(id)?;
        let (start, end) = tab.primary().range();
        if start == end {
            return Ok(false);
        }
        let old = tab.buffer.slice(start, end)?;
        let command = Command::Replace {
            pos: start,
            old,
            new: replacement.to_string(),
        };
        self.apply_command(id, command)?;
        let tab = self.tab_mut(id)?;
        let caret = start + replacement.chars().count();
        tab.cursors = vec![Selection::caret(caret)];
        Ok(true)
    }

    /// The Replace button: replace the selection when it is a match, then
    /// select the next match.
    pub fn replace_next(
        &mut self,
        id: TabId,
        query: &str,
        replacement: &str,
        opts: &FindOptions,
    ) -> Result<Option<Match>, EditorError> {
        let selected = self.tab(id)?.primary();
        let (start, end) = selected.range();
        self.set_caret(id, start)?;
        if self.find_next(id, query, opts, false)? == Some(Match { start, end }) {
            self.replace_current(id, replacement)?;
        } else {
            self.set_selection(id, selected.anchor, selected.caret)?;
        }
        self.find_next(id, query, opts, true)
    }

    /// Replace all matches in the document as a single undo step. Returns
    /// the replacement count. Uses a prefix/suffix diff so the undo command
    /// only stores the changed region.
    pub fn replace_all(
        &mut self,
        id: TabId,
        query: &str,
        replacement: &str,
        opts: &FindOptions,
    ) -> Result<usize, EditorError> {
        let tab = self.tab_mut(id)?;
        let old_text = tab.buffer.text()?;
        let (new_text, count) = find::replace_all(&old_text, query, replacement, opts)?;
        if count == 0 {
            return Ok(0);
        }
        let old_chars: Vec<char> = old_text.chars().collect();
        let new_chars: Vec<char> = new_text.chars().collect();
        let mut prefix = 0usize;
        while prefix < old_chars.len()
            && prefix < new_chars.len()
            && old_chars[prefix] == new_chars[prefix]
        {
            prefix += 1;
        }
        let mut suffix = 0usize;
        while suffix < old_chars.len() - prefix
            && suffix < new_chars.len() - prefix
            && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
        {
            suffix += 1;
        }
        let old_mid: String = old_chars[prefix..old_chars.len() - suffix].iter().collect();
        let new_mid: String = new_chars[prefix..new_chars.len() - suffix].iter().collect();
        let command = Command::Replace {
            pos: prefix,
            old: old_mid,
            new: new_mid,
        };
        self.apply_command(id, command)?;
        Ok(count)
    }

    /// Move the primary caret to a 1-based line, scanning as needed.
    pub fn goto_line(&mut self, id: TabId, line: usize) -> Result<bool, EditorError> {
        if line == 0 {
            return Ok(false);
        }
        let tab = self.tab_mut(id)?;
        match tab.buffer.line_start(line - 1)? {
            Some(pos) => {
                tab.cursors = vec![Selection::caret(pos)];
                tab.scroll_line = line - 1;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Add a cursor at the next match of `query` after the last cursor
    /// (Ctrl+D style multi-cursor basic).
    pub fn add_cursor_at_next_match(
        &mut self,
        id: TabId,
        query: &str,
        opts: &FindOptions,
    ) -> Result<bool, EditorError> {
        let tab = self.tab_mut(id)?;
        if !tab.buffer.is_fully_scanned() {
            tab.buffer.scan_all()?;
        }
        let from = tab.cursors.last().map(|c| c.caret).unwrap_or(0);
        let scanned = tab.buffer.scanned_len();
        let text = tab.buffer.slice(0, scanned)?;
        match find::find_next(&text, query, from, opts, true)? {
            Some(m) => {
                tab.cursors.push(Selection {
                    anchor: m.start,
                    caret: m.end,
                });
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub fn add_cursor_at(&mut self, id: TabId, pos: usize) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        let len = tab.buffer.scanned_len();
        tab.cursors.push(Selection::caret(pos.min(len)));
        Ok(())
    }

    /// Set the primary caret (and drop secondary cursors), as a mouse click
    /// or cursor-key movement would.
    pub fn set_caret(&mut self, id: TabId, pos: usize) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        let len = tab.buffer.scanned_len();
        tab.cursors = vec![Selection::caret(pos.min(len))];
        Ok(())
    }

    /// Set the primary selection (anchor + caret).
    pub fn set_selection(
        &mut self,
        id: TabId,
        anchor: usize,
        caret: usize,
    ) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        let len = tab.buffer.scanned_len();
        tab.cursors = vec![Selection {
            anchor: anchor.min(len),
            caret: caret.min(len),
        }];
        Ok(())
    }

    pub fn clear_secondary_cursors(&mut self, id: TabId) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        let primary = tab.primary();
        tab.cursors = vec![primary];
        Ok(())
    }

    pub fn set_wrap(&mut self, id: TabId, wrap: bool, width: usize) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        tab.wrap = wrap;
        tab.wrap_width = width.max(1);
        Ok(())
    }

    /// Zoom factor, clamped to 0.5..=3.0.
    pub fn set_zoom(&mut self, id: TabId, zoom: f32) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        tab.zoom = zoom.clamp(0.5, 3.0);
        Ok(())
    }

    pub fn set_scroll_line(&mut self, id: TabId, line: usize) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        tab.scroll_line = line;
        Ok(())
    }

    /// Explicitly change the tab's encoding (a visible, explicit action;
    /// detection never changes it silently).
    pub fn set_encoding(
        &mut self,
        id: TabId,
        encoding: Encoding,
        bom: bool,
    ) -> Result<(), EditorError> {
        let tab = self.tab_mut(id)?;
        tab.encoding = encoding;
        tab.bom = bom;
        tab.dirty = true;
        Ok(())
    }

    /// The status bar model for a tab, including the encoding indicator.
    pub fn status_line(&mut self, id: TabId) -> Result<StatusLine, EditorError> {
        let tab = self.tab_mut(id)?;
        let primary = tab.primary();
        let (line, col) = tab.buffer.line_col(primary.caret).unwrap_or((1, 1));
        let line_count = if tab.buffer.is_fully_scanned() {
            tab.buffer.line_count().ok()
        } else {
            None
        };
        let indicator = session_encoding_indicator(tab.encoding, tab.bom);
        let language = match tab.highlighter.language() {
            Some(lang) => format!("{lang:?}"),
            None => "Plain text".to_string(),
        };
        Ok(StatusLine {
            title: tab.title.clone(),
            path: tab.path.clone(),
            encoding_indicator: indicator,
            line_ending: tab.line_ending.name().to_string(),
            line,
            col,
            line_count,
            dirty: tab.dirty,
            zoom: tab.zoom,
            language,
            scan_complete: tab.buffer.is_fully_scanned(),
            scanned_chars: tab.buffer.scanned_len(),
            total_chars: tab.buffer.len(),
            message: self.message.clone(),
        })
    }

    /// Advance the background scan of a tab (front-end idle work).
    pub fn scan_step(&mut self, id: TabId) -> Result<bool, EditorError> {
        let chunks = self.config.scan_step_chunks;
        let tab = self.tab_mut(id)?;
        if tab.buffer.is_fully_scanned() {
            return Ok(false);
        }
        tab.buffer.scan_step(chunks)?;
        Ok(!tab.buffer.is_fully_scanned())
    }

    /// Whether [`Self::scan_step`] or [`Self::maybe_autosave`] has something
    /// left to do, now or later, when nobody touches anything.
    pub fn has_timed_work(&self) -> bool {
        self.active_tab()
            .is_some_and(|tab| !tab.buffer.is_fully_scanned())
            || self.tabs().iter().any(|tab| {
                if tab.dirty {
                    tab.edits_since_autosave > 0
                } else {
                    tab.autosave_kind != AutosaveKind::None
                }
            })
    }

    /// Build the view model for the active tab.
    pub fn view(&mut self, viewport_lines: usize, theme: &Theme) -> Result<ViewModel, EditorError> {
        let viewport_lines = viewport_lines.max(1);
        let Some(id) = self.active_tab_id() else {
            return Err(EditorError::Message("no open tab".to_string()));
        };
        let status = self.status_line(id)?;
        let tab = self.tab_mut(id)?;
        let highlighter = tab.highlighter;
        let wrap = tab.wrap;
        let wrap_width = tab.wrap_width;
        let scroll_line = tab.scroll_line;
        let scanned = tab.buffer.scanned_len();

        let mut lines: Vec<ViewLine> = Vec::new();
        let mut doc_line = scroll_line;
        while lines.len() < viewport_lines {
            let Some(start) = tab.buffer.line_start(doc_line)? else {
                break;
            };
            if start >= scanned {
                break;
            }
            let end = match tab.buffer.line_start(doc_line + 1)? {
                Some(next) => next.min(scanned),
                None => scanned,
            };
            let raw = tab.buffer.slice(start, end)?;
            let text = raw.trim_end_matches(['\r', '\n']).to_string();
            let visual: Vec<String> = if wrap {
                wrap_text(&text, wrap_width)
            } else {
                vec![text]
            };
            for piece in visual {
                let spans = highlight_colored(&highlighter, &piece, theme);
                lines.push(ViewLine { text: piece, spans });
                if lines.len() >= viewport_lines {
                    break;
                }
            }
            doc_line += 1;
        }

        let cursors = tab
            .cursors
            .iter()
            .map(|c| {
                let (line, col) = tab.buffer.line_col(c.caret).unwrap_or((1, 1));
                (line.saturating_sub(1), col.saturating_sub(1))
            })
            .collect();

        let tabs = self.tabs.iter().map(|t| t.title.clone()).collect();
        let active_tab = self.active;
        let wrap_flag = self.active_tab().map(|t| t.wrap).unwrap_or(false);
        Ok(ViewModel {
            status,
            tabs,
            active_tab,
            lines,
            cursors,
            wrap: wrap_flag,
        })
    }

    /// Autosave when the edit count or time threshold is reached. Script
    /// autosave for file tabs (cheap for huge files), full-text autosave
    /// for unnamed tabs.
    pub fn maybe_autosave(&mut self, id: TabId) -> Result<(), EditorError> {
        let now = self.now_ms();
        let after_edits = self.config.autosave_after_edits;
        let after_ms = self.config.autosave_after_ms;
        let large_file = self.config.large_file_threshold;
        let data_dir = self.config.data_dir.clone();
        let fs = self.fs.clone();
        let tab = self.tab_mut(id)?;
        if !tab.dirty {
            // Undone back to the saved text: the kept copy is out of date.
            if tab.autosave_kind != AutosaveKind::None {
                tab.autosave_kind = AutosaveKind::None;
                let old = tab.autosave_file.take();
                self.save_session_now()?;
                if let Some(old) = old {
                    session::remove_autosave(fs.as_ref(), &old)?;
                }
            }
            return Ok(());
        }
        let due = tab.edits_since_autosave >= after_edits
            || (tab.edits_since_autosave > 0
                && now.saturating_sub(tab.last_autosave_ms) >= after_ms);
        if !due {
            return Ok(());
        }
        // A script starts at the undo root, so the file must still hold that text.
        let use_script = tab.path.is_some()
            && tab.save_point == Some(tab.undo.root())
            && tab.undo.script().len() <= session::MAX_SCRIPT_COMMANDS;
        tab.autosave_kind = if use_script {
            AutosaveKind::Script
        } else {
            AutosaveKind::FullText
        };
        // The script only fits the file as it was, so the text is kept too,
        // unless the file is so big that writing it would be felt.
        let old = tab.autosave_file.take();
        if !use_script || tab.base_len_bytes <= large_file {
            let text = tab.buffer.text()?;
            let path = session::autosave_path(&data_dir, tab.id);
            session::write_autosave_text(fs.as_ref(), &path, &text)?;
            tab.autosave_file = Some(path);
        }
        let old = old.filter(|old| tab.autosave_file.as_ref() != Some(old));
        tab.edits_since_autosave = 0;
        tab.last_autosave_ms = now;
        self.save_session_now()?;
        if let Some(old) = old {
            session::remove_autosave(fs.as_ref(), &old)?;
        }
        Ok(())
    }

    /// Force an autosave regardless of thresholds (used on suspend/close
    /// paths and in tests).
    pub fn autosave_now(&mut self, id: TabId) -> Result<(), EditorError> {
        let after_edits = self.config.autosave_after_edits;
        let tab = self.tab_mut(id)?;
        tab.edits_since_autosave = after_edits;
        self.maybe_autosave(id)
    }

    /// Persist the session (open tabs, cursors, autosave scripts).
    pub fn save_session_now(&self) -> Result<(), EditorError> {
        if self.restoring {
            return Ok(());
        }
        let tabs: Vec<SessionTab> = self
            .tabs
            .iter()
            .map(|tab| SessionTab {
                id: tab.id,
                path: tab.path.clone(),
                title: tab.title.clone(),
                encoding: tab.encoding,
                bom: tab.bom,
                line_ending: tab.line_ending,
                enter_ending: tab.enter_ending,
                dirty: tab.dirty,
                autosave_kind: tab.autosave_kind.clone(),
                autosave_file: tab.autosave_file.clone(),
                script: if tab.autosave_kind == AutosaveKind::Script {
                    tab.undo.script()
                } else {
                    Vec::new()
                },
                base_len_bytes: tab.base_len_bytes,
                base_modified_ms: tab.base_modified_ms,
                cursors: tab.cursors.iter().map(|c| (c.anchor, c.caret)).collect(),
                scroll_line: tab.scroll_line,
                wrap: tab.wrap,
                wrap_width: tab.wrap_width,
                zoom: tab.zoom,
                updated_ms: self.now_ms(),
            })
            .collect();
        let session = SessionFile {
            format_version: session::SESSION_FORMAT_VERSION,
            tabs,
            active: self.active,
        };
        session::save_session(self.fs.as_ref(), &self.config.data_dir, &session)?;
        Ok(())
    }

    /// Restore the tabs of the last run from the persisted session. Unsaved tabs
    /// come back dirty; script autosaves are replayed only when the file is
    /// byte-identical to the recorded identity, otherwise a warning is
    /// reported and the file is opened clean.
    pub fn restore_session(&mut self) -> Result<RestoreReport, EditorError> {
        let mut report = RestoreReport::default();
        let session = match session::load_session(self.fs.as_ref(), &self.config.data_dir) {
            Ok(Some(session)) => session,
            Ok(None) => return Ok(report),
            Err(error) => {
                self.recover_without_session(&error, &mut report)?;
                return Ok(report);
            }
        };
        // New tabs must never write over the autosave of a restored one.
        let last_id = session.tabs.iter().map(|tab| tab.id).max().unwrap_or(0);
        self.next_tab_id = self.next_tab_id.max(last_id + 1);
        self.untitled_counter = session
            .tabs
            .iter()
            .filter_map(|tab| tab.title.strip_prefix("Untitled-")?.parse().ok())
            .fold(self.untitled_counter, u32::max);
        self.restoring = true;
        let mut active = 0;
        for (index, entry) in session.tabs.iter().enumerate() {
            let before = self.tabs.len();
            // One empty tab is what Notepad starts with anyway.
            let empty = entry.path.is_none() && entry.autosave_kind == AutosaveKind::None;
            if empty && session.tabs.len() == 1 {
                continue;
            }
            match self.restore_tab(entry, &mut report.warnings) {
                Ok(()) => report.restored += 1,
                Err(e) => {
                    self.tabs.truncate(before);
                    let kept = entry.dirty && self.recover_copy(entry).unwrap_or(false);
                    report.restored += usize::from(kept);
                    report.warnings.push(format!(
                        "{}: {e}{}",
                        entry.title,
                        if kept {
                            "; your unsaved text is in its own tab"
                        } else {
                            ""
                        }
                    ));
                }
            }
            if index <= session.active && self.tabs.len() > before {
                active = before;
            }
        }
        self.restoring = false;
        self.active = active;
        self.save_session_now()?;
        Ok(report)
    }

    /// The session file is damaged or can't be read: set it aside and open every
    /// unsaved text that is still there, so Notepad starts and nothing is lost.
    fn recover_without_session(
        &mut self,
        error: &io::Error,
        report: &mut RestoreReport,
    ) -> Result<(), EditorError> {
        let damaged = session::session_path(&self.config.data_dir);
        let aside = damaged.with_file_name(format!("session-damaged-{}.json", self.now_ms()));
        let list = "the list of open tabs could not be read";
        report
            .warnings
            .push(match self.fs.rename(&damaged, &aside) {
                Ok(()) => format!("{list} ({error}) and is now {}", aside.display()),
                Err(_) => format!("{list} ({error})"),
            });
        let dir = session::autosave_dir(&self.config.data_dir);
        let mut texts: Vec<(TabId, PathBuf)> = self
            .fs
            .list_dir(&dir)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|path| {
                let id = path.file_name()?.to_str()?.strip_prefix("tab-")?;
                Some((id.strip_suffix(".txt")?.parse().ok()?, path))
            })
            .collect();
        texts.sort();
        self.next_tab_id = texts.last().map_or(1, |(id, _)| id + 1);
        for (_, path) in texts {
            match session::read_autosave_text(self.fs.as_ref(), &path) {
                Ok(text) => {
                    let id = self.alloc_id();
                    let buffer = Buffer::from_text(&text);
                    let title = format!("Recovered-{}", report.restored + 1);
                    let mut tab = Tab::new(id, title, buffer, &self.config);
                    tab.dirty = true;
                    tab.save_point = Some(NEVER_SAVED);
                    tab.autosave_kind = AutosaveKind::FullText;
                    tab.autosave_file = Some(path);
                    self.tabs.push(tab);
                    report.restored += 1;
                }
                Err(error) => report.warnings.push(format!("{}: {error}", path.display())),
            }
        }
        self.save_session_now()
    }

    fn restore_tab(
        &mut self,
        entry: &SessionTab,
        warnings: &mut Vec<String>,
    ) -> Result<(), EditorError> {
        let missing = |path: &Path| EditorError::Message(format!("{} is missing", path.display()));
        match (&entry.autosave_kind, &entry.path) {
            (AutosaveKind::FullText, _) => {
                let path = entry.autosave_file.as_deref().unwrap_or(Path::new(""));
                let mut tab = self
                    .tab_from_autosave(entry, path)
                    .map_err(|e| EditorError::Message(format!("{}: {e}", path.display())))?;
                tab.path = entry.path.clone();
                tab.base_len_bytes = entry.base_len_bytes;
                tab.base_modified_ms = entry.base_modified_ms;
                if let Some(path) = &tab.path {
                    tab.highlighter = Highlighter::for_path(path);
                }
                self.tabs.push(tab);
            }
            (AutosaveKind::Script, Some(path)) => {
                if !self.fs.is_file(path) {
                    return Err(missing(path));
                }
                let meta = self.fs.meta(path)?;
                if meta.len_bytes != entry.base_len_bytes
                    || meta.modified_ms != entry.base_modified_ms
                {
                    // Never replay edits onto a file that changed
                    // externally; open it clean, with the edits beside it.
                    self.open_file(path)?;
                    let kept = self.recover_copy(entry)?;
                    warnings.push(format!(
                        "{} changed externally since it was edited; opened as it is now{}",
                        path.display(),
                        if kept {
                            ", with your unsaved text in its own tab"
                        } else {
                            ", unsaved edits could not be kept"
                        }
                    ));
                    return Ok(());
                }
                let id = self.open_file(path)?;
                let tab = self.tab_mut(id)?;
                for cmd in &entry.script {
                    let label = cmd.label();
                    let inverse = cmd.apply(&mut tab.buffer)?;
                    tab.undo.record(cmd.clone(), inverse, label);
                }
                tab.dirty = entry.dirty;
                tab.restore_view(entry);
                tab.autosave_kind = AutosaveKind::Script;
                tab.autosave_file = entry.autosave_file.clone();
                tab.base_len_bytes = entry.base_len_bytes;
                tab.base_modified_ms = entry.base_modified_ms;
            }
            (_, Some(path)) => {
                if !self.fs.is_file(path) {
                    return Err(missing(path));
                }
                let id = self.open_file(path)?;
                self.tab_mut(id)?.restore_view(entry);
            }
            (_, None) => {
                let id = self.new_tab();
                let tab = self.tab_mut(id)?;
                tab.title = entry.title.clone();
                tab.restore_view(entry);
            }
        }
        Ok(())
    }

    fn tab_from_autosave(&mut self, entry: &SessionTab, path: &Path) -> Result<Tab, EditorError> {
        let text = session::read_autosave_text(self.fs.as_ref(), path)?;
        let id = self.alloc_id();
        let mut tab = Tab::new(
            id,
            entry.title.clone(),
            Buffer::from_text(&text),
            &self.config,
        );
        tab.encoding = entry.encoding;
        tab.bom = entry.bom;
        tab.line_ending = entry.line_ending;
        tab.enter_ending = entry.enter_ending;
        tab.dirty = true;
        tab.save_point = Some(NEVER_SAVED);
        tab.restore_view(entry);
        tab.autosave_kind = AutosaveKind::FullText;
        tab.autosave_file = Some(path.to_path_buf());
        Ok(tab)
    }

    /// Unsaved text of a file that can no longer take it, as an unnamed tab.
    fn recover_copy(&mut self, entry: &SessionTab) -> Result<bool, EditorError> {
        let Some(path) = entry
            .autosave_file
            .as_ref()
            .filter(|path| self.fs.is_file(path))
        else {
            return Ok(false);
        };
        let mut tab = self.tab_from_autosave(entry, path)?;
        tab.title = format!("{} (recovered)", entry.title);
        self.tabs.push(tab);
        Ok(true)
    }

    /// Open a notes vault rooted at `root`. The rebuildable index cache
    /// lives under the data dir, never inside the user's vault.
    pub fn open_vault(&mut self, root: &Path) -> Result<(), EditorError> {
        let cache_dir = self
            .config
            .data_dir
            .join("vault-cache")
            .join(format!("{:016x}", crate::vault::path_hash(root)));
        let vault = Vault::open(self.fs.clone(), root, &cache_dir)?;
        self.vault = Some(vault);
        Ok(())
    }

    pub fn open_vault_note(&mut self, rel_path: &str) -> Result<TabId, EditorError> {
        crate::vault::validate_rel_path(rel_path)?;
        let root = self
            .vault
            .as_ref()
            .ok_or_else(|| EditorError::Message("no vault is open".to_string()))?
            .root()
            .to_path_buf();
        let path = root.join(rel_path);
        if !self.fs.is_file(&path) {
            return Err(VaultError::NotFound(rel_path.to_string()).into());
        }
        self.open_file(&path)
    }

    /// Every unticked checkbox in the vault, by note and then by line. An open
    /// note counts as it is on screen, saved or not.
    pub fn vault_tasks(&mut self) -> Result<Vec<VaultTask>, EditorError> {
        let mut tasks = Vec::new();
        for (rel_path, text) in self.vault_texts("tasks")? {
            for (line, text) in crate::vault::markdown::open_tasks(&text) {
                tasks.push(VaultTask {
                    rel_path: rel_path.clone(),
                    line,
                    text,
                });
            }
        }
        Ok(tasks)
    }

    /// Every flashcard in the vault, by note and then by line.
    pub fn vault_cards(&mut self) -> Result<Vec<crate::cards::Card>, EditorError> {
        let mut cards = Vec::new();
        for (note, text) in self.vault_texts("cards")? {
            for (question, answer) in crate::cards::cards_in(&text) {
                cards.push(crate::cards::Card {
                    question,
                    answer,
                    note: note.clone(),
                });
            }
        }
        Ok(cards)
    }

    /// Every note in the vault with its text, as it is on screen when open.
    fn vault_texts(&mut self, what: &str) -> Result<Vec<(String, String)>, EditorError> {
        let vault = self
            .vault
            .as_ref()
            .ok_or_else(|| EditorError::Message("no vault is open".to_string()))?;
        let mut texts = Vec::new();
        let mut unreadable = 0;
        for rel_path in vault.scan_markdown_files()? {
            let path = vault.root().join(&rel_path);
            let tab = self
                .tabs
                .iter_mut()
                .find(|tab| tab.path.as_deref() == Some(path.as_path()));
            let text = match tab {
                Some(tab) => tab.buffer.text().ok(),
                None => vault.read_note(&rel_path).ok(),
            };
            match text {
                Some(text) => texts.push((rel_path, text)),
                None => unreadable += 1,
            }
        }
        if unreadable > 0 {
            self.notify(format!("{unreadable} notes could not be read for {what}"));
        }
        Ok(texts)
    }

    pub fn paste_image(
        &mut self,
        image: &crate::clipboard::ClipboardImage,
    ) -> Result<String, EditorError> {
        let id = self
            .active_tab_id()
            .ok_or_else(|| EditorError::Message("no active note".to_string()))?;
        let path = self.tab(id)?.path.clone().ok_or(EditorError::UnnamedTab)?;
        let vault = self.vault.as_ref().ok_or_else(|| {
            EditorError::Message("open a vault before pasting an image".to_string())
        })?;
        let rel_path = path
            .strip_prefix(vault.root())
            .map_err(|_| {
                EditorError::Message("the active file is outside the open vault".to_string())
            })?
            .to_string_lossy()
            .replace('\\', "/");
        crate::vault::validate_rel_path(&rel_path)?;
        let attachment = vault.attach_image(image)?;
        let parent_depth = Path::new(&rel_path)
            .parent()
            .map(|parent| parent.components().count())
            .unwrap_or(0);
        let markdown = format!("![]({}{attachment})", "../".repeat(parent_depth));
        if let Err(error) = self.insert_text(id, &markdown) {
            return Err(EditorError::Message(format!(
                "image was saved to {attachment}, but the link could not be inserted: {error}"
            )));
        }
        Ok(markdown)
    }

    pub fn open_default_vault(&mut self) -> Result<(), EditorError> {
        let root = self.config.default_vault.clone();
        self.open_vault(&root)
    }

    pub fn close_vault(&mut self) {
        self.vault = None;
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(windows)
            && a.to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy()))
}

fn restore_cursors(cursors: &[(usize, usize)]) -> Vec<Selection> {
    if cursors.is_empty() {
        vec![Selection::caret(0)]
    } else {
        cursors
            .iter()
            .map(|&(anchor, caret)| Selection { anchor, caret })
            .collect()
    }
}

fn session_encoding_indicator(encoding: Encoding, bom: bool) -> String {
    if bom {
        format!("{} (BOM)", encoding.name())
    } else {
        encoding.name().to_string()
    }
}

fn sample_line_endings(buffer: &mut Buffer) -> Result<LineEndingCounts, BufferError> {
    let len = buffer.scanned_len();
    let sample = len.min(64 * 1024);
    let text = buffer.slice(0, sample)?;
    Ok(LineEndingCounts::count(&text))
}

/// An unticked checkbox and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultTask {
    pub rel_path: String,
    /// Counted from 1.
    pub line: usize,
    pub text: String,
}

/// Greedy word wrap by char count (monospace assumption). Breaks at the
/// last space inside the width when one exists, otherwise hard-breaks.
/// Hard line breaks (`\n`) are always preserved.
pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for hard in text.split('\n') {
        let chars: Vec<char> = hard.chars().collect();
        if chars.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut start = 0usize;
        loop {
            let remaining = chars.len() - start;
            if remaining <= width {
                out.push(chars[start..].iter().collect());
                break;
            }
            let window_end = start + width;
            let mut break_at: Option<usize> = None;
            // A space exactly at window_end means the line fits the width
            // precisely and breaks cleanly after it.
            for (offset, &c) in chars[start + 1..=window_end].iter().enumerate() {
                if c == ' ' {
                    break_at = Some(start + 1 + offset);
                }
            }
            match break_at {
                Some(sp) => {
                    out.push(chars[start..sp].iter().collect());
                    start = sp + 1;
                }
                None => {
                    out.push(chars[start..window_end].iter().collect());
                    start = window_end;
                }
            }
        }
    }
    out
}

/// Language name helper for status lines.
pub fn language_name(lang: Option<Language>) -> String {
    match lang {
        Some(l) => format!("{l:?}"),
        None => "Plain text".to_string(),
    }
}
