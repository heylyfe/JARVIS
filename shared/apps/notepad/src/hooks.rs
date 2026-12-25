//! Hook points for other LyfeOS apps. No hard dependencies: JARVIS can
//! later implement [`NoteAssistant`] to search and append to notes, and the
//! Search crate can implement [`VaultIndexConsumer`] to index the vault.
//! This crate never touches Explorer, Search or Storage code.

use crate::vault::{SearchHit, Vault, VaultError};
use serde::{Deserialize, Serialize};

/// One entry handed to an external indexer (e.g. the Search crate).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultIndexEntry {
    pub rel_path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub modified_ms: u64,
    pub len_bytes: u64,
}

/// Implemented later by the JARVIS assistant to search and append to
/// notes. The vault stays in control: every append goes through the
/// vault's explicit, atomic write path.
pub trait NoteAssistant {
    fn name(&self) -> &str;
    fn search_notes(&mut self, vault: &Vault, query: &str) -> Vec<SearchHit>;
    fn append_to_note(
        &mut self,
        vault: &mut Vault,
        rel_path: &str,
        text: &str,
    ) -> Result<(), VaultError>;
}

/// Implemented later by the Search crate to index vault content.
pub trait VaultIndexConsumer {
    fn consume_entries(&mut self, entries: &[VaultIndexEntry]);
}

impl Vault {
    /// Entries for external indexers.
    pub fn index_entries(&self) -> Vec<VaultIndexEntry> {
        self.index()
            .notes
            .values()
            .map(|n| VaultIndexEntry {
                rel_path: n.rel_path.clone(),
                title: n.title.clone(),
                tags: n.tags.clone(),
                modified_ms: n.modified_ms,
                len_bytes: n.len_bytes,
            })
            .collect()
    }

    /// Run an assistant's search against this vault.
    pub fn assistant_search(
        &self,
        assistant: &mut dyn NoteAssistant,
        query: &str,
    ) -> Vec<SearchHit> {
        assistant.search_notes(self, query)
    }

    /// Let an assistant append to a note through the vault's safe write
    /// path.
    pub fn assistant_append(
        &mut self,
        assistant: &mut dyn NoteAssistant,
        rel_path: &str,
        text: &str,
    ) -> Result<(), VaultError> {
        assistant.append_to_note(self, rel_path, text)
    }

    /// Hand all index entries to an external indexer.
    pub fn feed_index(&self, consumer: &mut dyn VaultIndexConsumer) {
        consumer.consume_entries(&self.index_entries());
    }
}
