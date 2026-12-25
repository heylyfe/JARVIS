//! External-change handling (the vault watcher).
//!
//! `poll_external_changes` compares the files on disk with the index.
//! Added and deleted files update the index immediately (the index is a
//! cache, never user data). Modified files are reported and left for the
//! caller: with no local unsaved changes the caller accepts the external
//! version; with local unsaved changes the caller writes a **conflict
//! copy** instead. A conflict copy is a new file next to the original
//! (`name (conflict <utc timestamp>).md`); the externally edited file is
//! never overwritten, so edits from another program (e.g. Obsidian) are
//! never clobbered.

use super::{validate_rel_path, Vault, VaultError};
use serde::{Deserialize, Serialize};

/// A change detected between the index and the disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExternalChange {
    Added(String),
    Modified(String),
    Deleted(String),
}

impl Vault {
    /// Scan the vault for external changes. Added files are indexed;
    /// deleted files are dropped from the index; modified files are
    /// returned without touching the index entry.
    pub fn poll_external_changes(&mut self) -> Result<Vec<ExternalChange>, VaultError> {
        let disk_files = self.scan_markdown_files()?;
        let mut changes = Vec::new();
        for rel in &disk_files {
            let abs = self.abs(rel);
            let meta = self.fs.meta(&abs)?;
            match self.index.notes.get(rel) {
                None => {
                    // A note that is not text stays out of the index.
                    if self.reindex_note(rel).is_ok() {
                        changes.push(ExternalChange::Added(rel.clone()));
                    }
                }
                Some(known)
                    if known.len_bytes != meta.len_bytes
                        || known.modified_ms != meta.modified_ms =>
                {
                    let bytes = self.fs.read_all(&abs)?;
                    let hash = super::index::fnv1a(&bytes);
                    if hash != known.content_hash {
                        changes.push(ExternalChange::Modified(rel.clone()));
                    } else {
                        // Same content, new timestamp: refresh metadata.
                        self.reindex_note(rel)?;
                    }
                }
                _ => {}
            }
        }
        let indexed: Vec<String> = self.index.notes.keys().cloned().collect();
        for rel in indexed {
            if !disk_files.contains(&rel) {
                self.index.remove_note(&rel);
                changes.push(ExternalChange::Deleted(rel));
            }
        }
        if !changes.is_empty() {
            self.save_cache()?;
        }
        Ok(changes)
    }

    /// Accept the on-disk version of a modified note into the index (used
    /// when there are no local unsaved changes).
    pub fn accept_external_change(&mut self, rel_path: &str) -> Result<(), VaultError> {
        self.reindex_note(rel_path)?;
        self.save_cache()
    }

    /// Write the local (unsaved) text of a note to a new conflict-copy file
    /// next to the original, then accept the external version into the
    /// index. Returns the conflict copy's vault-relative path. The
    /// original file is never overwritten.
    pub fn conflict_copy(
        &mut self,
        rel_path: &str,
        local_text: &str,
    ) -> Result<String, VaultError> {
        validate_rel_path(rel_path)?;
        let stamp = utc_stamp(self.now_ms());
        let stem = super::index::file_stem(rel_path);
        let dir = rel_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let mut candidate = if dir.is_empty() {
            format!("{stem} (conflict {stamp}).md")
        } else {
            format!("{dir}/{stem} (conflict {stamp}).md")
        };
        let mut counter = 2;
        while self.fs.exists(&self.abs(&candidate)) {
            candidate = if dir.is_empty() {
                format!("{stem} (conflict {stamp}-{counter}).md")
            } else {
                format!("{dir}/{stem} (conflict {stamp}-{counter}).md")
            };
            counter += 1;
        }
        self.create_note(&candidate, local_text)?;
        if self.fs.exists(&self.abs(rel_path)) {
            self.accept_external_change(rel_path)?;
        }
        Ok(candidate)
    }
}

/// A compact UTC timestamp `YYYYMMDD-HHMMSS` for conflict-copy names.
pub fn utc_stamp(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let secs_of_day = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

/// Days since the Unix epoch → (year, month, day), UTC. Howard Hinnant's
/// civil-from-days algorithm, written from the algorithm description.
pub fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d)
}

/// (year, month, day) → days since the Unix epoch.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
