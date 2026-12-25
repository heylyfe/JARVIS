mod common;

use common::test_vault;
use notepad::fake::FakeFs;
use notepad::fs::FsBackend;
use notepad::vault::ExternalChange;
use std::path::Path;
use std::sync::Arc;

#[test]
fn external_add_is_detected_and_indexed() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    assert!(vault.poll_external_changes().unwrap().is_empty());
    // Another program (e.g. Obsidian) creates a file.
    fs.put_file_direct(Path::new("/v/B.md"), b"# B\n");
    let changes = vault.poll_external_changes().unwrap();
    assert_eq!(changes, vec![ExternalChange::Added("B.md".to_string())]);
    assert!(vault.note("B.md").is_some());
}

#[test]
fn external_delete_removes_index_entry_but_never_recreates_file() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    fs.delete_direct(Path::new("/v/A.md"));
    let changes = vault.poll_external_changes().unwrap();
    assert_eq!(changes, vec![ExternalChange::Deleted("A.md".to_string())]);
    assert!(vault.note("A.md").is_none());
    assert!(!fs.exists(Path::new("/v/A.md")));
}

#[test]
fn external_modify_without_local_edits_accepts_cleanly() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\noriginal\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\nexternal edit\n");
    let changes = vault.poll_external_changes().unwrap();
    assert_eq!(changes, vec![ExternalChange::Modified("A.md".to_string())]);
    vault.accept_external_change("A.md").unwrap();
    assert_eq!(vault.search("external").unwrap().len(), 1);
    assert_eq!(
        fs.read_all(Path::new("/v/A.md")).unwrap(),
        b"# A\nexternal edit\n"
    );
}

#[test]
fn external_modify_with_local_unsaved_edits_makes_conflict_copy() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\noriginal\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    // The user has unsaved local edits (held in the editor, not on disk).
    let local_text = "# A\noriginal\nMY UNSAVED EDIT\n";
    // Another program edits the same file on disk.
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\nEXTERNAL EDIT\n");
    let changes = vault.poll_external_changes().unwrap();
    assert_eq!(changes, vec![ExternalChange::Modified("A.md".to_string())]);

    let conflict_rel = vault.conflict_copy("A.md", local_text).unwrap();
    assert!(conflict_rel.starts_with("A (conflict "));
    assert!(conflict_rel.ends_with(".md"));
    // The externally edited file is NOT clobbered.
    assert_eq!(
        fs.read_all(Path::new("/v/A.md")).unwrap(),
        b"# A\nEXTERNAL EDIT\n"
    );
    // The local unsaved text survives in the conflict copy.
    assert_eq!(
        fs.read_all(Path::new(&format!("/v/{conflict_rel}")))
            .unwrap(),
        local_text.as_bytes()
    );
    // Both files are indexed.
    assert!(vault.note("A.md").is_some());
    assert!(vault.note(&conflict_rel).is_some());
    assert_eq!(vault.search("UNSAVED").unwrap().len(), 1);
    assert_eq!(vault.search("EXTERNAL").unwrap().len(), 1);
}

#[test]
fn repeated_conflicts_get_unique_names() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let first = vault.conflict_copy("A.md", "local one").unwrap();
    let second = vault.conflict_copy("A.md", "local two").unwrap();
    assert_ne!(first, second);
    assert!(second.contains("-2"));
    assert_eq!(
        fs.read_all(Path::new(&format!("/v/{first}"))).unwrap(),
        b"local one"
    );
    assert_eq!(
        fs.read_all(Path::new(&format!("/v/{second}"))).unwrap(),
        b"local two"
    );
}

#[test]
fn same_content_new_timestamp_is_not_a_conflict() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    // Touch the file with identical content (new mtime, same bytes).
    let meta = fs.meta(Path::new("/v/A.md")).unwrap();
    fs.set_modified(Path::new("/v/A.md"), meta.modified_ms + 100);
    let changes = vault.poll_external_changes().unwrap();
    assert!(changes.is_empty(), "{changes:?}");
}

#[test]
fn conflict_copy_in_subfolder_stays_in_subfolder() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Sub/A.md"), b"# A\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let conflict = vault.conflict_copy("Sub/A.md", "local").unwrap();
    assert!(conflict.starts_with("Sub/A (conflict "));
    assert!(fs.exists(Path::new(&format!("/v/{conflict}"))));
}

#[test]
fn full_app_conflict_flow_with_editor_tab() {
    // End-to-end: editor has the note open with unsaved changes; an
    // external edit arrives; the app writes a conflict copy and keeps both.
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\nbase\n");
    let mut app = common::test_app(&fs, "/data");
    app.open_vault(Path::new("/v")).unwrap();
    let id = app.open_file(Path::new("/v/A.md")).unwrap();
    let len = app.tab(id).unwrap().buffer.scanned_len();
    app.set_caret(id, len).unwrap();
    app.insert_text(id, "local unsaved\n").unwrap();
    assert!(app.tab(id).unwrap().dirty);

    // External program edits the file.
    fs.put_file_direct(Path::new("/v/A.md"), b"# A\nexternal\n");
    let vault = app.vault.as_mut().unwrap();
    let changes = vault.poll_external_changes().unwrap();
    assert_eq!(changes.len(), 1);
    let local_text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    let conflict = app
        .vault
        .as_mut()
        .unwrap()
        .conflict_copy("A.md", &local_text)
        .unwrap();
    // External content on disk wins for the original file.
    assert_eq!(
        fs.read_all(Path::new("/v/A.md")).unwrap(),
        b"# A\nexternal\n"
    );
    // Local unsaved work is safe in the conflict copy.
    let saved =
        String::from_utf8(fs.read_all(Path::new(&format!("/v/{conflict}"))).unwrap()).unwrap();
    assert!(saved.contains("local unsaved"));
}
