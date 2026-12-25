//! The rebuildable vault index: note metadata, wikilink graph data and an
//! incremental full-text inverted index.
//!
//! The index lives in a cache directory outside the vault. Deleting the
//! cache is always safe: [`VaultIndex::rebuild`] rescans the plain Markdown
//! files. Incremental updates (`update_note` / `remove_note`) keep the index
//! current as notes change; a property test in `tests/vault_index.rs`
//! proves a rebuilt index equals an incrementally maintained one.

use super::frontmatter::{parse_frontmatter, parse_inline_tags};
use super::wikilink::parse_wikilinks;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const INDEX_FORMAT_VERSION: u32 = 1;
/// Maximum positions stored per term per note (bounds index size).
pub const MAX_POSITIONS_PER_TERM: usize = 64;

/// A wikilink found in a note, with context for the backlinks panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingLink {
    pub target: String,
    pub alias: Option<String>,
    pub embed: bool,
    /// 1-based line number in the note.
    pub line: usize,
    /// Text of the line containing the link.
    pub line_text: String,
}

/// Metadata and graph data for one note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteMeta {
    /// Vault-relative path with `/` separators, e.g. `Daily/2026-12-21.md`.
    pub rel_path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub properties: BTreeMap<String, String>,
    pub outgoing: Vec<OutgoingLink>,
    pub modified_ms: u64,
    pub len_bytes: u64,
    pub content_hash: u64,
}

/// One note's positions for a term (byte offsets within the note body).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Posting {
    pub note: String,
    pub positions: Vec<u32>,
}

/// Inverted index: lowercased term → postings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FullTextIndex {
    pub terms: BTreeMap<String, Vec<Posting>>,
}

impl FullTextIndex {
    pub fn remove_note(&mut self, note: &str) {
        for postings in self.terms.values_mut() {
            postings.retain(|p| p.note != note);
        }
        self.terms.retain(|_, postings| !postings.is_empty());
    }

    pub fn add_note(&mut self, note: &str, terms: &BTreeMap<String, Vec<u32>>) {
        self.remove_note(note);
        for (term, positions) in terms {
            let postings = self.terms.entry(term.clone()).or_default();
            postings.push(Posting {
                note: note.to_string(),
                positions: positions.clone(),
            });
            postings.sort_by(|a, b| a.note.cmp(&b.note));
        }
    }

    /// AND query: notes containing every term, ranked by total hit count
    /// (descending), then by path.
    pub fn query(&self, terms: &[String]) -> Vec<(String, usize)> {
        if terms.is_empty() {
            return Vec::new();
        }
        let mut candidate: Option<BTreeMap<String, usize>> = None;
        for term in terms {
            let Some(postings) = self.terms.get(term) else {
                return Vec::new();
            };
            let counts: BTreeMap<String, usize> = postings
                .iter()
                .map(|p| (p.note.clone(), p.positions.len()))
                .collect();
            candidate = Some(match candidate {
                None => counts,
                Some(existing) => existing
                    .into_iter()
                    .filter_map(|(note, score)| counts.get(&note).map(|c| (note, score + c)))
                    .collect(),
            });
        }
        let mut results: Vec<(String, usize)> = candidate.unwrap_or_default().into_iter().collect();
        results.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        results
    }
}

/// The persisted vault index.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultIndex {
    pub format_version: u32,
    pub notes: BTreeMap<String, NoteMeta>,
    #[serde(default)]
    pub fulltext: FullTextIndex,
}

impl VaultIndex {
    pub fn new() -> Self {
        Self {
            format_version: INDEX_FORMAT_VERSION,
            notes: BTreeMap::new(),
            fulltext: FullTextIndex::default(),
        }
    }

    /// Add or replace a note and its terms.
    pub fn update_note(&mut self, meta: NoteMeta, terms: BTreeMap<String, Vec<u32>>) {
        self.fulltext.add_note(&meta.rel_path, &terms);
        self.notes.insert(meta.rel_path.clone(), meta);
    }

    pub fn remove_note(&mut self, rel_path: &str) {
        self.notes.remove(rel_path);
        self.fulltext.remove_note(rel_path);
    }
}

/// FNV-1a 64-bit hash, used for change detection and cache dir names.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

/// Tokenize text into lowercased terms with byte offsets (relative to the
/// given text). Terms are alphanumeric runs; positions per term are capped.
pub fn tokenize(text: &str) -> BTreeMap<String, Vec<u32>> {
    let mut terms: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut start: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        if ch.is_alphanumeric() {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(s) = start.take() {
            push_term(&mut terms, text, s, idx);
        }
    }
    if let Some(s) = start {
        push_term(&mut terms, text, s, text.len());
    }
    terms
}

fn push_term(terms: &mut BTreeMap<String, Vec<u32>>, text: &str, start: usize, end: usize) {
    let term = text[start..end].to_lowercase();
    if term.is_empty() {
        return;
    }
    let positions = terms.entry(term).or_default();
    if positions.len() < MAX_POSITIONS_PER_TERM {
        positions.push(start as u32);
    }
}

/// Parse a note's metadata and search terms from its text.
pub fn parse_note(
    rel_path: &str,
    text: &str,
    modified_ms: u64,
    len_bytes: u64,
) -> (NoteMeta, BTreeMap<String, Vec<u32>>) {
    let (properties, fm_tags, body_offset) = match parse_frontmatter(text) {
        Some((fm, offset)) => (fm.properties, fm.tags, offset),
        None => (BTreeMap::new(), Vec::new(), 0),
    };
    let body = &text[body_offset..];
    let title = properties
        .get("title")
        .filter(|t| !t.is_empty())
        .cloned()
        .or_else(|| first_heading(body))
        .unwrap_or_else(|| file_stem(rel_path));
    let mut tags = fm_tags;
    tags.extend(parse_inline_tags(body));
    let mut seen = std::collections::BTreeSet::new();
    tags.retain(|t| seen.insert(t.to_lowercase()));

    let outgoing = parse_wikilinks(body)
        .iter()
        .map(|link| {
            let absolute_start = body_offset + link.start;
            let line = text[..absolute_start].matches('\n').count() + 1;
            let line_text = text.lines().nth(line - 1).unwrap_or("").trim().to_string();
            OutgoingLink {
                target: link.target.clone(),
                alias: link.alias.clone(),
                embed: link.embed,
                line,
                line_text,
            }
        })
        .collect();

    let meta = NoteMeta {
        rel_path: rel_path.to_string(),
        title,
        tags,
        properties,
        outgoing,
        modified_ms,
        len_bytes,
        content_hash: fnv1a(text.as_bytes()),
    };
    let terms = tokenize(body);
    (meta, terms)
}

/// The file name without extension.
pub fn file_stem(rel_path: &str) -> String {
    let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    name.strip_suffix(".md")
        .or_else(|| name.strip_suffix(".markdown"))
        .unwrap_or(name)
        .to_string()
}

fn first_heading(body: &str) -> Option<String> {
    for line in body.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let title = rest.trim();
            if !title.is_empty() {
                return Some(title.to_string());
            }
        }
    }
    None
}
