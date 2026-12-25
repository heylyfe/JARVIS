//! Rename and move with link-update preview and undo.
//!
//! [`Vault::rename_preview`] lists every link that would change without
//! touching the disk. [`Vault::rename_apply`] verifies each edit still
//! matches before writing (a file that changed underneath aborts the
//! rename instead of being clobbered), writes atomically, and returns a
//! [`RenameReceipt`] that [`Vault::rename_undo`] can use to restore the
//! original texts and the original file name. Nothing is ever deleted.

use super::index::file_stem;
use super::wikilink::{rewrite_links_matching, LinkEdit};
use super::{validate_rel_path, Vault, VaultError};
use serde::{Deserialize, Serialize};

/// Link edits planned for one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLinkEdits {
    pub rel_path: String,
    pub edits: Vec<LinkEditSerde>,
}

/// Serializable form of [`LinkEdit`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkEditSerde {
    pub start: usize,
    pub end: usize,
    pub old: String,
    pub new: String,
}

impl From<&LinkEdit> for LinkEditSerde {
    fn from(e: &LinkEdit) -> Self {
        Self {
            start: e.start,
            end: e.end,
            old: e.old.clone(),
            new: e.new.clone(),
        }
    }
}

impl From<&LinkEditSerde> for LinkEdit {
    fn from(e: &LinkEditSerde) -> Self {
        Self {
            start: e.start,
            end: e.end,
            old: e.old.clone(),
            new: e.new.clone(),
        }
    }
}

/// A previewed rename: the file move plus every link update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenamePreview {
    pub from_rel: String,
    pub to_rel: String,
    pub link_edits: Vec<FileLinkEdits>,
    pub total_edits: usize,
}

impl RenamePreview {
    /// Human-readable preview lines for the confirmation dialog.
    pub fn describe(&self) -> Vec<String> {
        let mut lines = vec![format!("Move {} -> {}", self.from_rel, self.to_rel)];
        for file in &self.link_edits {
            for edit in &file.edits {
                lines.push(format!(
                    "{}: [[{}]] -> [[{}]]",
                    file.rel_path, edit.old, edit.new
                ));
            }
        }
        lines.push(format!("{} link update(s)", self.total_edits));
        lines
    }
}

/// What an applied rename recorded, so it can be undone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameReceipt {
    pub preview: RenamePreview,
    /// Original contents of every file whose links were rewritten.
    pub original_texts: Vec<(String, String)>,
    pub file_renamed: bool,
}

impl Vault {
    /// Preview a rename/move of `from_rel` to `to_rel`, including every
    /// wikilink update. No disk changes.
    pub fn rename_preview(
        &self,
        from_rel: &str,
        to_rel: &str,
    ) -> Result<RenamePreview, VaultError> {
        validate_rel_path(from_rel)?;
        validate_rel_path(to_rel)?;
        if !self.index.notes.contains_key(from_rel) {
            return Err(VaultError::NotFound(from_rel.to_string()));
        }
        if from_rel == to_rel {
            return Err(VaultError::InvalidPath(
                "source and target are the same".into(),
            ));
        }
        if self.fs.exists(&self.abs(to_rel)) {
            return Err(VaultError::AlreadyExists(to_rel.to_string()));
        }
        let from_keys = link_keys(from_rel);
        let to_stem = file_stem(to_rel);
        let mut link_edits = Vec::new();
        let mut total = 0usize;
        for rel in self.index.notes.keys() {
            let text = self.read_note(rel)?;
            let (_, edits) = rewrite_links_matching(&text, &from_keys, &to_stem);
            if edits.is_empty() {
                continue;
            }
            total += edits.len();
            link_edits.push(FileLinkEdits {
                rel_path: rel.clone(),
                edits: edits.iter().map(LinkEditSerde::from).collect(),
            });
        }
        Ok(RenamePreview {
            from_rel: from_rel.to_string(),
            to_rel: to_rel.to_string(),
            link_edits,
            total_edits: total,
        })
    }

    /// Apply a previewed rename. The full link-edit map is re-derived from
    /// the current disk state and compared with the preview: any difference
    /// (a file changed, a link retargeted, positions shifted) aborts with
    /// [`VaultError::Conflict`] and nothing is written. When the world still
    /// matches the preview, writes are atomic and the receipt allows undo.
    pub fn rename_apply(&mut self, preview: &RenamePreview) -> Result<RenameReceipt, VaultError> {
        let from_keys = link_keys(&preview.from_rel);
        let to_stem = file_stem(&preview.to_rel);
        if !self.fs.exists(&self.abs(&preview.from_rel)) {
            return Err(VaultError::NotFound(preview.from_rel.clone()));
        }
        if self.fs.exists(&self.abs(&preview.to_rel)) {
            return Err(VaultError::AlreadyExists(preview.to_rel.clone()));
        }
        // Re-derive the edit map from current disk state.
        let mut fresh: Vec<(String, String, String, Vec<LinkEdit>)> = Vec::new();
        for rel in self.index.notes.keys() {
            let text = self.read_note(rel)?;
            let (new_text, edits) = rewrite_links_matching(&text, &from_keys, &to_stem);
            if !edits.is_empty() {
                fresh.push((rel.clone(), text, new_text, edits));
            }
        }
        if !edits_match(&fresh, &preview.link_edits) {
            return Err(VaultError::Conflict(format!(
                "vault changed since the preview of {} -> {}; rename aborted, nothing written",
                preview.from_rel, preview.to_rel
            )));
        }
        // Apply: write link updates (atomic), then rename the note file.
        let mut original_texts = Vec::new();
        for (rel, text, new_text, _) in &fresh {
            original_texts.push((rel.clone(), text.clone()));
            self.write_note(rel, new_text)?;
        }
        let from_abs = self.abs(&preview.from_rel);
        let to_abs = self.abs(&preview.to_rel);
        self.fs.rename(&from_abs, &to_abs)?;
        // Index updates.
        self.index.remove_note(&preview.from_rel);
        self.reindex_note(&preview.to_rel)?;
        for (rel, _, _, _) in &fresh {
            if rel != &preview.to_rel {
                self.reindex_note(rel)?;
            }
        }
        self.save_cache()?;
        Ok(RenameReceipt {
            preview: preview.clone(),
            original_texts,
            file_renamed: true,
        })
    }

    /// Undo an applied rename: restore original link texts and the original
    /// file name. Only files this rename touched are written.
    pub fn rename_undo(&mut self, receipt: &RenameReceipt) -> Result<(), VaultError> {
        if receipt.file_renamed {
            let to_abs = self.abs(&receipt.preview.to_rel);
            let from_abs = self.abs(&receipt.preview.from_rel);
            if self.fs.exists(&to_abs) {
                self.fs.rename(&to_abs, &from_abs)?;
            }
        }
        for (rel, text) in &receipt.original_texts {
            if self.fs.exists(&self.abs(rel)) {
                self.write_note(rel, text)?;
            }
        }
        self.index.remove_note(&receipt.preview.to_rel);
        if self.fs.exists(&self.abs(&receipt.preview.from_rel)) {
            self.reindex_note(&receipt.preview.from_rel)?;
        }
        for (rel, _) in &receipt.original_texts {
            if rel != &receipt.preview.from_rel && self.fs.exists(&self.abs(rel)) {
                self.reindex_note(rel)?;
            }
        }
        self.save_cache()?;
        Ok(())
    }
}

/// The link-target keys that resolve to a note: its stem and its
/// extension-less path, lowercased.
pub fn link_keys(rel_path: &str) -> Vec<String> {
    let stem = file_stem(rel_path).to_lowercase();
    let path_stem = rel_path
        .strip_suffix(".md")
        .or_else(|| rel_path.strip_suffix(".markdown"))
        .unwrap_or(rel_path)
        .to_lowercase();
    if stem == path_stem {
        vec![stem]
    } else {
        vec![stem, path_stem]
    }
}

/// Whether freshly derived edits match the preview exactly (same files,
/// same edits in the same order).
fn edits_match(
    fresh: &[(String, String, String, Vec<LinkEdit>)],
    preview: &[FileLinkEdits],
) -> bool {
    if fresh.len() != preview.len() {
        return false;
    }
    let mut fresh_sorted: Vec<(&String, &Vec<LinkEdit>)> = fresh
        .iter()
        .map(|(rel, _, _, edits)| (rel, edits))
        .collect();
    fresh_sorted.sort_by(|a, b| a.0.cmp(b.0));
    let mut preview_sorted: Vec<(&String, &Vec<LinkEditSerde>)> =
        preview.iter().map(|f| (&f.rel_path, &f.edits)).collect();
    preview_sorted.sort_by(|a, b| a.0.cmp(b.0));
    fresh_sorted
        .iter()
        .zip(preview_sorted.iter())
        .all(|((fr, fe), (pr, pe))| {
            fr == pr
                && fe.len() == pe.len()
                && fe.iter().zip(pe.iter()).all(|(f, p)| {
                    f.start == p.start && f.end == p.end && f.old == p.old && f.new == p.new
                })
        })
}
