mod common;

use common::test_vault;
use notepad::fake::FakeFs;
use notepad::fs::FsBackend;
use notepad::vault::wikilink::{apply_link_edits, parse_wikilinks, rewrite_links};
use notepad::vault::VaultError;
use std::path::Path;
use std::sync::Arc;

#[test]
fn parse_basic_alias_embed_and_heading_links() {
    let text = "see [[Note]] and [[Other|alias]] and ![[img.png]] and [[Note#Section]]";
    let links = parse_wikilinks(text);
    assert_eq!(links.len(), 4);
    assert_eq!(links[0].target, "Note");
    assert_eq!(links[0].alias, None);
    assert!(!links[0].embed);
    assert_eq!(links[1].target, "Other");
    assert_eq!(links[1].alias.as_deref(), Some("alias"));
    assert!(links[2].embed);
    assert_eq!(links[2].target, "img.png");
    assert_eq!(links[3].target_base(), "Note");
    assert_eq!(links[3].target, "Note#Section");
}

#[test]
fn parse_skips_code_fences_and_inline_code() {
    let text = "[[real]]\n```\n[[fake]]\n```\n`[[also fake]]` and [[real2]]\n";
    let links = parse_wikilinks(text);
    let targets: Vec<&str> = links.iter().map(|l| l.target.as_str()).collect();
    assert_eq!(targets, vec!["real", "real2"]);
}

#[test]
fn rewrite_preserves_alias_and_heading() {
    let text = "[[Old]] [[Old|keep me]] [[Old#Sec]] [[Other]]";
    let (new_text, edits) = rewrite_links(text, "Old", "New");
    assert_eq!(edits.len(), 3);
    assert_eq!(new_text, "[[New]] [[New|keep me]] [[New#Sec]] [[Other]]");
}

#[test]
fn rewrite_is_case_insensitive() {
    let text = "[[old]] [[OLD]] [[Old]]";
    let (new_text, edits) = rewrite_links(text, "Old", "New");
    assert_eq!(edits.len(), 3);
    assert_eq!(new_text, "[[New]] [[New]] [[New]]");
}

#[test]
fn apply_edits_verifies_old_text() {
    let text = "a [[Old]] b";
    let (_, edits) = rewrite_links(text, "Old", "New");
    // Unchanged text: applies.
    assert_eq!(apply_link_edits(text, &edits).unwrap(), "a [[New]] b");
    // Change inside the edited range: refused, never clobbered.
    assert!(apply_link_edits("a [[Xld]] b", &edits).is_none());
    // Change before the range shifts positions: refused.
    assert!(apply_link_edits("XYZ a [[Old]] b", &edits).is_none());
    // Change after the range: the edit itself still applies cleanly.
    assert_eq!(
        apply_link_edits("a [[Old]] b tail", &edits).unwrap(),
        "a [[New]] b tail"
    );
    assert_eq!(
        apply_link_edits("a [[Old]] CHANGED", &edits).unwrap(),
        "a [[New]] CHANGED"
    );
}

#[test]
fn rename_preview_lists_link_updates_without_touching_disk() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Old.md"), b"# Old\n");
    fs.put_file_direct(Path::new("/v/a.md"), b"see [[Old]] and [[Old|alias]]\n");
    fs.put_file_direct(Path::new("/v/b.md"), b"unrelated [[Other]]\n");
    let vault = test_vault(&fs, "/v", "/cache");
    let preview = vault.rename_preview("Old.md", "New.md").unwrap();
    assert_eq!(preview.total_edits, 2);
    assert_eq!(preview.link_edits.len(), 1);
    assert_eq!(preview.link_edits[0].rel_path, "a.md");
    let description = preview.describe().join("\n");
    assert!(description.contains("Move Old.md -> New.md"));
    assert!(description.contains("[[Old]] -> [[New]]"));
    // Disk untouched by the preview.
    assert!(fs.exists(Path::new("/v/Old.md")));
    assert!(!fs.exists(Path::new("/v/New.md")));
    assert_eq!(
        fs.read_all(Path::new("/v/a.md")).unwrap(),
        b"see [[Old]] and [[Old|alias]]\n"
    );
}

#[test]
fn rename_apply_updates_links_and_file_then_undo_restores() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Old.md"), b"# Old\n");
    fs.put_file_direct(Path::new("/v/a.md"), b"see [[Old]] and [[Old|alias]]\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let preview = vault.rename_preview("Old.md", "New.md").unwrap();
    let receipt = vault.rename_apply(&preview).unwrap();

    assert!(!fs.exists(Path::new("/v/Old.md")));
    assert!(fs.exists(Path::new("/v/New.md")));
    assert_eq!(
        fs.read_all(Path::new("/v/a.md")).unwrap(),
        b"see [[New]] and [[New|alias]]\n"
    );
    // Index follows the rename.
    assert!(vault.note("New.md").is_some());
    assert!(vault.note("Old.md").is_none());
    // Backlinks now point at the new name.
    let backlinks = vault.backlinks("New.md");
    assert_eq!(backlinks.len(), 2);
    assert_eq!(backlinks[0].from_rel, "a.md");

    vault.rename_undo(&receipt).unwrap();
    assert!(fs.exists(Path::new("/v/Old.md")));
    assert!(!fs.exists(Path::new("/v/New.md")));
    assert_eq!(
        fs.read_all(Path::new("/v/a.md")).unwrap(),
        b"see [[Old]] and [[Old|alias]]\n"
    );
    assert!(vault.note("Old.md").is_some());
}

#[test]
fn rename_aborts_when_file_changed_since_preview() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Old.md"), b"# Old\n");
    fs.put_file_direct(Path::new("/v/a.md"), b"see [[Old]]\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let preview = vault.rename_preview("Old.md", "New.md").unwrap();
    // External edit between preview and apply shifts the link position.
    fs.put_file_direct(Path::new("/v/a.md"), b"EXTERNAL PREFIX see [[Old]]\n");
    match vault.rename_apply(&preview) {
        Err(VaultError::Conflict(_)) => {}
        other => panic!("expected conflict, got {other:?}"),
    }
    // Nothing was overwritten.
    assert_eq!(
        fs.read_all(Path::new("/v/a.md")).unwrap(),
        b"EXTERNAL PREFIX see [[Old]]\n"
    );
    assert!(fs.exists(Path::new("/v/Old.md")));
}

#[test]
fn rename_aborts_when_link_retargeted_since_preview() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Old.md"), b"# Old\n");
    fs.put_file_direct(Path::new("/v/a.md"), b"see [[Old]]\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let preview = vault.rename_preview("Old.md", "New.md").unwrap();
    // External edit retargets the link to a different note.
    fs.put_file_direct(Path::new("/v/a.md"), b"see [[Other]]\n");
    assert!(matches!(
        vault.rename_apply(&preview),
        Err(VaultError::Conflict(_))
    ));
    assert_eq!(
        fs.read_all(Path::new("/v/a.md")).unwrap(),
        b"see [[Other]]\n"
    );
}

#[test]
fn rename_merges_cleanly_when_edit_is_outside_links() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Old.md"), b"# Old\n");
    fs.put_file_direct(Path::new("/v/a.md"), b"see [[Old]]\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let preview = vault.rename_preview("Old.md", "New.md").unwrap();
    // External edit after the link: positions and link text unchanged, so
    // the fresh edit map still matches the preview and the rename applies,
    // preserving the external edit.
    fs.put_file_direct(Path::new("/v/a.md"), b"see [[Old]]\nexternal tail\n");
    vault.rename_apply(&preview).unwrap();
    assert_eq!(
        fs.read_all(Path::new("/v/a.md")).unwrap(),
        b"see [[New]]\nexternal tail\n"
    );
    assert!(fs.exists(Path::new("/v/New.md")));
}

#[test]
fn rename_rejects_existing_target_and_missing_source() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Old.md"), b"# Old\n");
    fs.put_file_direct(Path::new("/v/Exists.md"), b"# Exists\n");
    let vault = test_vault(&fs, "/v", "/cache");
    assert!(matches!(
        vault.rename_preview("Old.md", "Exists.md"),
        Err(VaultError::AlreadyExists(_))
    ));
    assert!(matches!(
        vault.rename_preview("Missing.md", "New.md"),
        Err(VaultError::NotFound(_))
    ));
}

#[test]
fn rename_to_subfolder_updates_path_links() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Note.md"), b"# Note\n");
    fs.put_file_direct(Path::new("/v/a.md"), b"[[Note]] and [[Note]]\n");
    let mut vault = test_vault(&fs, "/v", "/cache");
    let preview = vault.rename_preview("Note.md", "Sub/Note.md").unwrap();
    // Same stem: link text is unchanged, so there are no link edits.
    assert_eq!(preview.total_edits, 0);
    vault.rename_apply(&preview).unwrap();
    assert!(fs.exists(Path::new("/v/Sub/Note.md")));
    assert_eq!(
        fs.read_all(Path::new("/v/a.md")).unwrap(),
        b"[[Note]] and [[Note]]\n"
    );
    // Links still resolve to the moved note.
    assert_eq!(vault.resolve_link("Note"), Some("Sub/Note.md".to_string()));
}

#[test]
fn path_validation_blocks_escapes() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Old.md"), b"# Old\n");
    let vault = test_vault(&fs, "/v", "/cache");
    for bad in [
        "../evil.md",
        "/abs.md",
        "C:/evil.md",
        "a/../../evil.md",
        "note.txt",
    ] {
        assert!(
            matches!(
                vault.rename_preview("Old.md", bad),
                Err(VaultError::InvalidPath(_))
            ),
            "path {bad} should be rejected"
        );
    }
}

#[test]
fn backlinks_panel_data_includes_context() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/v/Target.md"), b"# Target\n");
    fs.put_file_direct(
        Path::new("/v/source.md"),
        b"line one\nsee [[Target]] here\n",
    );
    let vault = test_vault(&fs, "/v", "/cache");
    let backlinks = vault.backlinks("Target.md");
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backlinks[0].from_rel, "source.md");
    assert_eq!(backlinks[0].line, 2);
    assert!(backlinks[0].line_text.contains("[[Target]]"));
}
