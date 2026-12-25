//! The notes vault: a plain folder of Markdown files with an Obsidian-style
//! feature set, safe by design.
//!
//! - The vault is ordinary `.md` files in a folder the user picks (default
//!   `%USERPROFILE%\Documents\LyfeOS Notes`). No lock-in database.
//! - The index is a rebuildable cache outside the vault
//!   (`%APPDATA%\LyfeOS\Notepad\vault-cache\<hash>\index.json`). Delete it
//!   and it rebuilds from the files.
//! - Nothing is deleted or overwritten outside explicit actions. Renames
//!   preview their link updates and can be undone. External edits (e.g.
//!   from Obsidian) produce conflict copies instead of clobbers.

pub mod daily;
pub mod frontmatter;
pub mod graph_view;
pub mod inbox;
pub mod index;
pub mod markdown;
pub mod rename;
pub mod search;
pub mod watcher;
pub mod wikilink;

pub use daily::Date;
pub use index::{NoteMeta, OutgoingLink, VaultIndex};
pub use rename::{RenamePreview, RenameReceipt};
pub use search::{QuickPick, SearchHit};
pub use watcher::ExternalChange;

use crate::fs::FsBackend;
use index::{fnv1a, parse_note};
use search::{make_snippet, rank_quick_picks};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Vault errors. All are explicit; nothing fails silently.
#[derive(Debug)]
pub enum VaultError {
    Io(io::Error),
    NotFound(String),
    AlreadyExists(String),
    InvalidPath(String),
    InvalidImage(String),
    Conflict(String),
    Serialize(String),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::NotFound(p) => write!(f, "not found: {p}"),
            Self::AlreadyExists(p) => write!(f, "already exists: {p}"),
            Self::InvalidPath(p) => write!(f, "invalid vault path: {p}"),
            Self::InvalidImage(m) => write!(f, "invalid image: {m}"),
            Self::Conflict(m) => write!(f, "conflict: {m}"),
            Self::Serialize(m) => write!(f, "index serialization error: {m}"),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<io::Error> for VaultError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// A backlink: another note linking to this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlink {
    pub from_rel: String,
    pub from_title: String,
    pub line: usize,
    pub line_text: String,
    pub target: String,
}

/// Graph data model (the graph view UI can render this as a simple list).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    pub rel_path: String,
    pub title: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphLink {
    pub from: String,
    pub to: String,
}

/// Validate a vault-relative path: relative, no `.`/`..` components, and a
/// Markdown extension. Prevents any operation from escaping the vault.
pub fn validate_rel_path(rel: &str) -> Result<(), VaultError> {
    if rel.is_empty() {
        return Err(VaultError::InvalidPath("empty path".into()));
    }
    let path = Path::new(rel);
    if path.is_absolute() || rel.starts_with('/') || rel.starts_with('\\') {
        return Err(VaultError::InvalidPath(format!("absolute path: {rel}")));
    }
    if rel.len() >= 2 && rel.as_bytes()[1] == b':' {
        return Err(VaultError::InvalidPath(format!("drive path: {rel}")));
    }
    for component in path.components() {
        match component {
            std::path::Component::Normal(_) => {}
            _ => {
                return Err(VaultError::InvalidPath(format!(
                    "non-normal component in: {rel}"
                )))
            }
        }
    }
    let lower = rel.to_lowercase();
    if !lower.ends_with(".md") && !lower.ends_with(".markdown") {
        return Err(VaultError::InvalidPath(format!(
            "not a Markdown file: {rel}"
        )));
    }
    Ok(())
}

/// Stable hash of a vault root path, used for the cache directory name.
pub fn path_hash(path: &Path) -> u64 {
    fnv1a(path.to_string_lossy().to_lowercase().as_bytes())
}

/// The open vault.
pub struct Vault {
    pub(crate) fs: Arc<dyn FsBackend>,
    pub(crate) root: PathBuf,
    pub(crate) cache_dir: PathBuf,
    pub(crate) index: VaultIndex,
    clock_override: Option<u64>,
}

impl Vault {
    /// Open a vault, loading the index cache or rebuilding it. The root
    /// folder is created when missing (an explicit open action).
    pub fn open(fs: Arc<dyn FsBackend>, root: &Path, cache_dir: &Path) -> Result<Self, VaultError> {
        fs.create_dir_all(root)?;
        fs.create_dir_all(cache_dir)?;
        let mut vault = Self {
            fs,
            root: root.to_path_buf(),
            cache_dir: cache_dir.to_path_buf(),
            index: VaultIndex::new(),
            clock_override: None,
        };
        if !vault.load_cache().unwrap_or(false) {
            vault.rebuild_index()?;
        }
        Ok(vault)
    }

    /// Override the clock (tests) for conflict-copy timestamps.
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

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn index(&self) -> &VaultIndex {
        &self.index
    }

    pub fn notes(&self) -> Vec<&NoteMeta> {
        self.index.notes.values().collect()
    }

    pub fn note(&self, rel_path: &str) -> Option<&NoteMeta> {
        self.index.notes.get(rel_path)
    }

    pub(crate) fn abs(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn cache_file(&self) -> PathBuf {
        self.cache_dir.join("index.json")
    }

    /// Load the index cache. Returns `false` when missing, corrupt or a
    /// different format version (callers then rebuild).
    pub(crate) fn load_cache(&mut self) -> Result<bool, VaultError> {
        let path = self.cache_file();
        if !self.fs.is_file(&path) {
            return Ok(false);
        }
        let bytes = self.fs.read_all(&path)?;
        let parsed: Result<VaultIndex, _> = serde_json::from_slice(&bytes);
        match parsed {
            Ok(index) if index.format_version == index::INDEX_FORMAT_VERSION => {
                self.index = index;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    pub(crate) fn save_cache(&self) -> Result<(), VaultError> {
        let json =
            serde_json::to_string(&self.index).map_err(|e| VaultError::Serialize(e.to_string()))?;
        self.fs.write_atomic(&self.cache_file(), json.as_bytes())?;
        Ok(())
    }

    /// All Markdown files in the vault, as sorted vault-relative paths.
    /// Hidden files and directories (starting with `.`) are skipped.
    pub fn scan_markdown_files(&self) -> Result<Vec<String>, VaultError> {
        let mut out = Vec::new();
        self.walk("", &mut out)?;
        out.sort();
        Ok(out)
    }

    fn walk(&self, rel_dir: &str, out: &mut Vec<String>) -> Result<(), VaultError> {
        let dir = if rel_dir.is_empty() {
            self.root.clone()
        } else {
            self.abs(rel_dir)
        };
        if !self.fs.exists(&dir) {
            return Ok(());
        }
        for entry in self.fs.list_dir(&dir)? {
            let name = entry
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.starts_with('.') {
                continue;
            }
            let rel = if rel_dir.is_empty() {
                name.clone()
            } else {
                format!("{rel_dir}/{name}")
            };
            if self.fs.is_file(&entry) {
                let lower = name.to_lowercase();
                if lower.ends_with(".md") || lower.ends_with(".markdown") {
                    out.push(rel);
                }
            } else {
                self.walk(&rel, out)?;
            }
        }
        Ok(())
    }

    /// Rebuild the whole index from the Markdown files and persist it.
    /// Returns the note count.
    pub fn rebuild_index(&mut self) -> Result<usize, VaultError> {
        self.index = VaultIndex::new();
        let files = self.scan_markdown_files()?;
        for rel in &files {
            // One unreadable note must not keep the vault closed. It is tried
            // again with the next check for outside changes.
            let _ = self.reindex_note(rel);
        }
        self.save_cache()?;
        Ok(self.index.notes.len())
    }

    /// Re-parse one note from disk into the index.
    pub fn reindex_note(&mut self, rel_path: &str) -> Result<(), VaultError> {
        let abs = self.abs(rel_path);
        let meta = self.fs.meta(&abs)?;
        let bytes = self.fs.read_all(&abs)?;
        let text = String::from_utf8(bytes)
            .map_err(|e| VaultError::Serialize(format!("{rel_path} is not UTF-8: {e}")))?;
        let (note, terms) = parse_note(rel_path, &text, meta.modified_ms, meta.len_bytes);
        self.index.update_note(note, terms);
        Ok(())
    }

    /// Read a note's text (UTF-8).
    pub fn read_note(&self, rel_path: &str) -> Result<String, VaultError> {
        validate_rel_path(rel_path)?;
        let abs = self.abs(rel_path);
        if !self.fs.is_file(&abs) {
            return Err(VaultError::NotFound(rel_path.to_string()));
        }
        let bytes = self.fs.read_all(&abs)?;
        String::from_utf8(bytes)
            .map_err(|e| VaultError::Serialize(format!("{rel_path} is not UTF-8: {e}")))
    }

    /// Create a new note. Fails when the file exists; never overwrites.
    pub fn create_note(&mut self, rel_path: &str, text: &str) -> Result<(), VaultError> {
        validate_rel_path(rel_path)?;
        let abs = self.abs(rel_path);
        if self.fs.exists(&abs) {
            return Err(VaultError::AlreadyExists(rel_path.to_string()));
        }
        if let Some(parent) = abs.parent() {
            self.fs.create_dir_all(parent)?;
        }
        self.fs.write_atomic(&abs, text.as_bytes())?;
        self.reindex_note(rel_path)?;
        self.save_cache()?;
        Ok(())
    }

    /// Overwrite an existing note (explicit action). Atomic; updates the
    /// index. Use [`Vault::create_note`] for new files.
    pub fn write_note(&mut self, rel_path: &str, text: &str) -> Result<(), VaultError> {
        validate_rel_path(rel_path)?;
        let abs = self.abs(rel_path);
        if !self.fs.is_file(&abs) {
            return Err(VaultError::NotFound(rel_path.to_string()));
        }
        self.fs.write_atomic(&abs, text.as_bytes())?;
        self.reindex_note(rel_path)?;
        self.save_cache()?;
        Ok(())
    }

    /// Append text to a note (explicit action, atomic write). Used by the
    /// assistant hook and the CLI.
    pub fn append_to_note(&mut self, rel_path: &str, text: &str) -> Result<(), VaultError> {
        let mut current = self.read_note(rel_path)?;
        if !current.ends_with('\n') && !current.is_empty() {
            current.push('\n');
        }
        current.push_str(text);
        self.write_note(rel_path, &current)
    }

    /// Resolve a wikilink target (with or without `#heading`, any case) to
    /// a note's vault-relative path. Matches by file stem or by
    /// extension-less path.
    pub fn resolve_link(&self, target: &str) -> Option<String> {
        let base = target.split('#').next().unwrap_or(target).to_lowercase();
        if base.is_empty() {
            return None;
        }
        for rel in self.index.notes.keys() {
            if rename::link_keys(rel).contains(&base) {
                return Some(rel.clone());
            }
        }
        None
    }

    /// Backlinks panel data for a note.
    pub fn backlinks(&self, rel_path: &str) -> Vec<Backlink> {
        let keys = rename::link_keys(rel_path);
        let mut out = Vec::new();
        for note in self.index.notes.values() {
            for link in &note.outgoing {
                let base = link
                    .target
                    .split('#')
                    .next()
                    .unwrap_or(&link.target)
                    .to_lowercase();
                if keys.contains(&base) {
                    out.push(Backlink {
                        from_rel: note.rel_path.clone(),
                        from_title: note.title.clone(),
                        line: link.line,
                        line_text: link.line_text.clone(),
                        target: link.target.clone(),
                    });
                }
            }
        }
        out
    }

    /// All tags (lowercased) with the notes that carry them.
    pub fn tags(&self) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for note in self.index.notes.values() {
            for tag in &note.tags {
                out.entry(tag.to_lowercase())
                    .or_default()
                    .push(note.rel_path.clone());
            }
        }
        out
    }

    pub fn notes_with_tag(&self, tag: &str) -> Vec<String> {
        self.tags()
            .get(&tag.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    /// Quick switcher (Ctrl+O): fuzzy search by title, then path.
    pub fn quick_switch(&self, query: &str) -> Vec<QuickPick> {
        rank_quick_picks(
            query,
            self.index
                .notes
                .values()
                .map(|n| (n.rel_path.clone(), n.title.clone())),
        )
    }

    /// Full-text search across the vault (AND semantics, ranked).
    pub fn search(&self, query: &str) -> Result<Vec<SearchHit>, VaultError> {
        let terms: Vec<String> = index::tokenize(query).into_keys().collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let results = self.index.fulltext.query(&terms);
        let mut hits = Vec::new();
        for (rel, score) in results {
            let title = self
                .index
                .notes
                .get(&rel)
                .map(|n| n.title.clone())
                .unwrap_or_else(|| rel.clone());
            let snippet = self
                .read_note(&rel)
                .ok()
                .map(|text| {
                    let body_offset = frontmatter::parse_frontmatter(&text)
                        .map(|(_, offset)| offset)
                        .unwrap_or(0);
                    let body = &text[body_offset..];
                    let positions = self
                        .index
                        .fulltext
                        .terms
                        .get(&terms[0])
                        .and_then(|postings| {
                            postings
                                .iter()
                                .find(|p| p.note == rel)
                                .map(|p| p.positions.clone())
                        })
                        .unwrap_or_default();
                    make_snippet(body, &positions, 60)
                })
                .unwrap_or_default();
            hits.push(SearchHit {
                rel_path: rel,
                title,
                score,
                snippet,
            });
        }
        Ok(hits)
    }

    /// Outgoing/backlink graph data model.
    pub fn graph(&self) -> Graph {
        let nodes = self
            .index
            .notes
            .values()
            .map(|n| GraphNode {
                rel_path: n.rel_path.clone(),
                title: n.title.clone(),
                tags: n.tags.clone(),
            })
            .collect();
        let mut seen = BTreeSet::new();
        let mut links = Vec::new();
        for note in self.index.notes.values() {
            for link in &note.outgoing {
                if link.embed {
                    continue;
                }
                if let Some(to) = self.resolve_link(&link.target) {
                    if to != note.rel_path && seen.insert((note.rel_path.clone(), to.clone())) {
                        links.push(GraphLink {
                            from: note.rel_path.clone(),
                            to,
                        });
                    }
                }
            }
        }
        Graph { nodes, links }
    }

    /// The graph as a simple list (the interim graph view).
    pub fn graph_list(&self) -> Vec<String> {
        let graph = self.graph();
        let mut lines = Vec::new();
        for node in &graph.nodes {
            let targets: Vec<String> = graph
                .links
                .iter()
                .filter(|l| l.from == node.rel_path)
                .map(|l| l.to.clone())
                .collect();
            let backlinks = self.backlinks(&node.rel_path).len();
            lines.push(format!(
                "{} ({}) -> [{}]{}",
                node.title,
                node.rel_path,
                targets.join(", "),
                if backlinks > 0 {
                    format!(" <- {backlinks} backlink(s)")
                } else {
                    String::new()
                }
            ));
        }
        lines
    }
}
