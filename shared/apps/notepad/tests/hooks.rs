mod common;

use common::test_vault;
use notepad::fake::FakeFs;
use notepad::fs::FsBackend;
use notepad::hooks::{NoteAssistant, VaultIndexConsumer, VaultIndexEntry};
use notepad::vault::{SearchHit, Vault, VaultError};
use std::path::Path;
use std::sync::Arc;

/// A fake JARVIS-style assistant implemented against the hook trait only.
struct FakeAssistant {
    appended: Vec<(String, String)>,
}

impl NoteAssistant for FakeAssistant {
    fn name(&self) -> &str {
        "fake-jarvis"
    }

    fn search_notes(&mut self, vault: &Vault, query: &str) -> Vec<SearchHit> {
        vault.search(query).unwrap_or_default()
    }

    fn append_to_note(
        &mut self,
        vault: &mut Vault,
        rel_path: &str,
        text: &str,
    ) -> Result<(), VaultError> {
        vault.append_to_note(rel_path, text)?;
        self.appended.push((rel_path.to_string(), text.to_string()));
        Ok(())
    }
}

/// A fake Search-crate-style index consumer.
#[derive(Default)]
struct FakeConsumer {
    entries: Vec<VaultIndexEntry>,
}

impl VaultIndexConsumer for FakeConsumer {
    fn consume_entries(&mut self, entries: &[VaultIndexEntry]) {
        self.entries.extend_from_slice(entries);
    }
}

#[test]
fn assistant_searches_via_hook() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\n\nuniquekeyword here\n");
    let vault = test_vault(&fs, "/v", "/cache");
    let mut assistant = FakeAssistant {
        appended: Vec::new(),
    };
    let hits = vault.assistant_search(&mut assistant, "uniquekeyword");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "A.md");
    assert_eq!(assistant.name(), "fake-jarvis");
}

#[test]
fn assistant_appends_through_safe_write_path() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let mut assistant = FakeAssistant {
        appended: Vec::new(),
    };
    vault
        .assistant_append(&mut assistant, "A.md", "assistant was here")
        .unwrap();
    assert_eq!(assistant.appended.len(), 1);
    let text = String::from_utf8(fs.read_all(Path::new("/v/A.md")).unwrap()).unwrap();
    assert_eq!(text, "# A\nassistant was here");
    // The append updated the index (searchable immediately).
    assert_eq!(vault.search("assistant").unwrap().len(), 1);
    // Appending to a missing note fails explicitly.
    assert!(vault
        .assistant_append(&mut assistant, "Missing.md", "x")
        .is_err());
}

#[test]
fn search_crate_consumes_index_entries_via_hook() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\n\n#tag1\n");
    fs.put_file_direct(Path::new("/v/B.md"), b"# B\n");
    let vault = test_vault(&fs, "/v", "/cache");
    let mut consumer = FakeConsumer::default();
    vault.feed_index(&mut consumer);
    assert_eq!(consumer.entries.len(), 2);
    let a = consumer
        .entries
        .iter()
        .find(|e| e.rel_path == "A.md")
        .unwrap();
    assert_eq!(a.title, "A");
    assert!(a.tags.iter().any(|t| t == "tag1"));
    assert!(a.len_bytes > 0);
}

#[test]
fn index_entries_reflect_current_state() {
    let fs = Arc::new(FakeFs::new());
    let mut vault = test_vault(&fs, "/v", "/cache");
    assert!(vault.index_entries().is_empty());
    vault.create_note("N.md", "# N\n").unwrap();
    assert_eq!(vault.index_entries().len(), 1);
}
