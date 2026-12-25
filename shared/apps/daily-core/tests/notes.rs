mod common;

use common::TestDir;
use daily_core::notes::{NoteColor, Notes, NotesError};
use design_tokens::ui::UiTheme;
#[cfg(feature = "notepad-inbox")]
use notepad::fake::FakeFs;
use notepad::fs::RealFs;
use notepad::vault::Vault;
use std::sync::Arc;

#[test]
fn create_open_list_and_save_round_trip_markdown() {
    let dir = TestDir::new("notes-roundtrip");
    let notes = Notes::new(dir.path());
    let created = notes.create("Tea", "").unwrap();
    assert_eq!(created.path, "Tea.md");
    assert_eq!(created.markdown, "# Tea\n");
    let second = notes.create("Tea", "# Another\n\n- one\n").unwrap();
    assert_eq!(second.path, "Tea-2.md");
    assert_eq!(notes.list().unwrap().len(), 2);
    let saved = notes.save(&created.path, "# Tea\n\n**hot**\n").unwrap();
    assert_eq!(saved.title, "Tea");
    assert_eq!(
        notes.open(&created.path).unwrap().markdown,
        "# Tea\n\n**hot**\n"
    );
    assert!(notes.save("missing.md", "text").is_err());
}

#[test]
fn unicode_titles_and_plain_markdown_are_preserved() {
    let dir = TestDir::new("unicode");
    let notes = Notes::new(dir.path().join("Sticky Notes"));
    let note = notes
        .create("買い物 🍵", "# 買い物\n\n- 牛乳\n- コーヒー\n")
        .unwrap();
    assert!(note.path.ends_with(".md"));
    assert_eq!(notes.open(&note.path).unwrap().markdown, note.markdown);
    assert_eq!(notes.open(&note.path).unwrap().title, "買い物");
    assert_eq!(notes.create("CON", "reserved").unwrap().path, "note-CON.md");
    std::fs::write(notes.root().join("UPPER.MD"), "# Upper\n").unwrap();
    assert!(notes
        .list()
        .unwrap()
        .iter()
        .any(|note| note.path == "UPPER.MD"));
    let long_title = "𐐀".repeat(80);
    let long = notes.create(&long_title, "long").unwrap();
    assert!(long.path.len() <= 255);
    assert_eq!(notes.open(&long.path).unwrap().markdown, "long");
}

#[test]
fn paths_cannot_escape_the_notes_folder() {
    let dir = TestDir::new("paths");
    let notes = Notes::new(dir.path().join("notes"));
    for path in [
        "../outside.md",
        "/tmp/outside.md",
        "..\\outside.md",
        "C:\\outside.md",
        "folder/note.md",
        "folder\\note.md",
        ".hidden.md",
        "CON.md",
        "bad|name.md",
        "note.txt",
    ] {
        assert!(notes.open(path).is_err(), "{path}");
        assert!(notes.save(path, "bad").is_err(), "{path}");
        assert!(notes.delete(path).is_err(), "{path}");
    }
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed() {
    let dir = TestDir::new("symlink");
    let notes = Notes::new(dir.path().join("notes"));
    std::fs::create_dir_all(notes.root()).unwrap();
    let outside = dir.path().join("outside.md");
    std::fs::write(&outside, "secret").unwrap();
    std::os::unix::fs::symlink(&outside, notes.root().join("link.md")).unwrap();
    assert!(notes.open("link.md").is_err());
    assert!(notes.list().unwrap().is_empty());
}

#[test]
fn delete_moves_notes_to_recoverable_hidden_trash() {
    let dir = TestDir::new("trash");
    let notes = Notes::new(dir.path());
    let note = notes.create("disposable", "text").unwrap();
    let trash = notes.delete(&note.path).unwrap();
    assert!(trash.starts_with(notes.root().join(".trash")));
    assert!(trash.exists());
    assert!(!notes.root().join(&note.path).exists());
    assert!(notes.list().unwrap().is_empty());
    let second = notes.create("disposable", "new").unwrap();
    assert_eq!(second.path, note.path);
    let second_trash = notes.delete(&note.path).unwrap();
    assert_ne!(trash, second_trash);
    assert!(trash.exists() && second_trash.exists());
}

#[test]
fn invalid_utf8_large_notes_and_control_characters_fail_explicitly() {
    let dir = TestDir::new("invalid-notes");
    let notes = Notes::new(dir.path());
    std::fs::write(dir.path().join("bad.md"), [0xff, 0xfe]).unwrap();
    assert!(matches!(notes.open("bad.md"), Err(NotesError::Format(_))));
    assert!(notes.create("bad", "a\0b").is_err());
    assert!(notes.create("big", &"x".repeat(1024 * 1024 + 1)).is_err());
    // One bad file must not hide the good notes.
    notes.create("good", "text").unwrap();
    let list = notes.list().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].markdown.contains("could not be read"));
    assert_eq!(list[1].title, "good");
}

#[test]
fn quick_capture_uses_utc_and_never_reuses_a_filename() {
    let dir = TestDir::new("quick-capture");
    let notes = Notes::new(dir.path());
    let first = notes.quick_capture(0).unwrap();
    let second = notes.quick_capture(0).unwrap();
    assert_eq!(first.title, "Quick capture 1970-01-01 00:00:00 UTC");
    assert_eq!(first.path, "Quick capture 1970-01-01 00-00-00 UTC.md");
    assert_eq!(second.path, "Quick capture 1970-01-01 00-00-00 UTC-2.md");
    assert_eq!(notes.list().unwrap().len(), 2);
}

#[test]
fn every_note_colour_preserves_text_contrast_and_high_contrast() {
    for theme_name in ["light", "dark", "high-contrast"] {
        let theme = UiTheme::named(theme_name);
        let minimum = if theme_name == "high-contrast" {
            7.0
        } else {
            4.5
        };
        let default = NoteColor::Theme.colors(theme);
        for color in NoteColor::ALL {
            let colors = color.colors(theme);
            let ratio = colors.text.contrast_ratio(&colors.surface);
            assert!(
                ratio >= minimum,
                "{theme_name} {} contrast was {ratio}",
                color.label()
            );
            if theme_name == "high-contrast" {
                assert_eq!(colors, default);
            }
        }
    }
}

#[cfg(feature = "notepad-inbox")]
#[test]
fn inbox_handoff_preserves_source_and_existing_target_with_fake_fs() {
    let dir = TestDir::new("inbox-handoff");
    let vault_root = dir.path().join("vault");
    let notes = Notes::new(vault_root.join("Sticky Notes"));
    let note = notes.create("Idea", "# Original\n").unwrap();
    let fs = FakeFs::new();
    let existing = vault_root.join("Inbox/Idea.md");
    fs.put_file_direct(&existing, b"do not overwrite");

    let created = notes.send_to_inbox_with_fs(&note.path, &fs).unwrap();

    assert_eq!(created, "Inbox/Idea-2.md");
    assert_eq!(
        notepad::fs::FsBackend::read_all(&fs, &existing).unwrap(),
        b"do not overwrite"
    );
    assert_eq!(
        notepad::fs::FsBackend::read_all(&fs, &vault_root.join(created)).unwrap(),
        b"# Original\n"
    );
    assert_eq!(notes.open(&note.path).unwrap().markdown, "# Original\n");
}

#[test]
fn notepad_vault_reads_daily_notes_and_ignores_trash() {
    let dir = TestDir::new("notepad-compatible");
    let vault_root = dir.path().join("vault");
    let notes = Notes::new(vault_root.join("Sticky Notes"));
    let note = notes
        .create("Shared", "# Shared\n\nDaily == Notepad\n")
        .unwrap();
    notes.create("Old", "old").unwrap();
    notes.delete("Old.md").unwrap();

    let mut vault = Vault::open(
        Arc::new(RealFs::new()),
        &vault_root,
        &dir.path().join("cache"),
    )
    .unwrap();
    let relative = format!("Sticky Notes/{}", note.path);
    assert_eq!(vault.read_note(&relative).unwrap(), note.markdown);
    assert_eq!(vault.rebuild_index().unwrap(), 1);
    assert!(vault.read_note("Sticky Notes/Old.md").is_err());
}
