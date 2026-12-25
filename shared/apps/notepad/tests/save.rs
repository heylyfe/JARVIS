mod common;

use common::test_app;
use notepad::editor::{App, EditorError};
use notepad::encoding::Encoding;
use notepad::fake::{Failure, FakeFs};
use notepad::fs::FsBackend;
use notepad::session::AutosaveKind;
use std::path::Path;
use std::sync::Arc;

#[test]
fn save_preserves_encoding_bom_and_line_endings() {
    let fs = Arc::new(FakeFs::new());
    // UTF-16 LE with BOM and CRLF endings.
    let original = "line one\r\nline two\r\n";
    let bytes = notepad::encoding::encode(Encoding::Utf16Le, true, original).unwrap();
    fs.put_file_direct(Path::new("/doc.txt"), &bytes);

    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/doc.txt")).unwrap();
    let status = app.status_line(id).unwrap();
    assert_eq!(status.encoding_indicator, "UTF-16 LE (BOM)");
    assert_eq!(status.line_ending, "CRLF");

    app.goto_line(id, 2).unwrap();
    app.insert_text(id, "added ").unwrap();
    app.save_tab(id).unwrap();

    let saved = fs.read_all(Path::new("/doc.txt")).unwrap();
    // Still UTF-16 LE with BOM.
    assert_eq!(&saved[..2], &[0xFF, 0xFE]);
    let text = notepad::encoding::decode(
        notepad::encoding::Detection {
            encoding: Encoding::Utf16Le,
            bom: true,
        },
        &saved,
    )
    .unwrap();
    assert_eq!(text, "line one\r\nadded line two\r\n");
    // CRLF preserved, not silently converted.
    assert!(text.contains("\r\n"));
    assert!(!text.replace("\r\n", "").contains('\n'));
}

#[test]
fn save_preserves_mixed_line_endings_in_unedited_regions() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/mixed.txt"), b"a\r\nb\nc\r\n");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/mixed.txt")).unwrap();
    let status = app.status_line(id).unwrap();
    assert_eq!(status.line_ending, "mixed");
    // Edit only line 2.
    app.goto_line(id, 2).unwrap();
    app.insert_text(id, "X").unwrap();
    app.save_tab(id).unwrap();
    let saved = fs.read_all(Path::new("/mixed.txt")).unwrap();
    assert_eq!(saved, b"a\r\nXb\nc\r\n");
}

#[test]
fn failed_atomic_write_leaves_original_intact() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/doc.txt"), b"original content");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/doc.txt")).unwrap();
    app.insert_text(id, "EDITED ").unwrap();
    fs.fail(Failure::AtomicWriteTimes(1));
    let result = app.save_tab(id);
    assert!(result.is_err());
    // Original file untouched, tab still dirty.
    assert_eq!(
        fs.read_all(Path::new("/doc.txt")).unwrap(),
        b"original content"
    );
    assert!(app.tab(id).unwrap().dirty);
    // A torn temp file was left behind, not a corrupted target.
    assert_eq!(fs.temp_files().len(), 1);
    // Retry succeeds.
    app.save_tab(id).unwrap();
    assert!(fs
        .read_all(Path::new("/doc.txt"))
        .unwrap()
        .starts_with(b"EDITED original"));
}

#[test]
fn unmappable_character_fails_save_explicitly() {
    let fs = Arc::new(FakeFs::new());
    // Windows-1252 file (0xE9 = é, invalid UTF-8).
    fs.put_file_direct(Path::new("/legacy.txt"), &[b'c', b'a', b'f', 0xE9]);
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/legacy.txt")).unwrap();
    let status = app.status_line(id).unwrap();
    assert_eq!(status.encoding_indicator, "Windows-1252");
    let len = app.tab(id).unwrap().buffer.scanned_len();
    app.set_caret(id, len).unwrap();
    app.insert_text(id, " →").unwrap();
    let result = app.save_tab(id);
    match result {
        Err(EditorError::Encode(e)) => {
            assert_eq!(e.unmappable[0].ch, '→');
        }
        other => panic!("expected encode error, got {other:?}"),
    }
    // File unchanged, tab still dirty: nothing was silently replaced.
    assert_eq!(
        fs.read_all(Path::new("/legacy.txt")).unwrap(),
        &[b'c', b'a', b'f', 0xE9]
    );
    assert!(app.tab(id).unwrap().dirty);
}

#[test]
fn explicit_encoding_change_is_allowed() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/legacy.txt"), &[b'c', b'a', b'f', 0xE9]);
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/legacy.txt")).unwrap();
    app.set_encoding(id, Encoding::Utf8, false).unwrap();
    let len = app.tab(id).unwrap().buffer.scanned_len();
    app.set_caret(id, len).unwrap();
    app.insert_text(id, " →").unwrap();
    app.save_tab(id).unwrap();
    let saved = fs.read_all(Path::new("/legacy.txt")).unwrap();
    let text = String::from_utf8(saved).unwrap();
    assert_eq!(text, "café →");
}

#[test]
fn crash_recovery_restores_unsaved_file_tab_via_script() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/doc.txt"), b"base text\n");
    let data = "/data";
    let edited = {
        let mut app = test_app(&fs, data);
        let id = app.open_file(Path::new("/doc.txt")).unwrap();
        app.goto_line(id, 1).unwrap();
        let len = app.tab(id).unwrap().buffer.scanned_len();
        app.set_caret(id, len).unwrap();
        app.insert_text(id, "unsaved edit ").unwrap();
        app.autosave_now(id).unwrap();
        assert_eq!(app.tab(id).unwrap().autosave_kind, AutosaveKind::Script);
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    }; // app dropped without saving: simulated crash

    let mut app2 = test_app(&fs, data);
    let report = app2.restore_session().unwrap();
    assert_eq!(report.restored, 1);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let tab = app2.active_tab().expect("restored tab");
    assert!(tab.dirty);
    let text = {
        let tab = app2.active_tab_mut().unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, edited);
    assert!(text.contains("unsaved edit"));
    // The on-disk file was never touched by the crash.
    assert_eq!(fs.read_all(Path::new("/doc.txt")).unwrap(), b"base text\n");
}

#[test]
fn crash_recovery_restores_unnamed_tab_via_full_text() {
    let fs = Arc::new(FakeFs::new());
    let data = "/data";
    {
        let mut app = test_app(&fs, data);
        let id = app.new_tab();
        app.insert_text(id, "draft note text").unwrap();
        app.autosave_now(id).unwrap();
        assert_eq!(app.tab(id).unwrap().autosave_kind, AutosaveKind::FullText);
    }
    let mut app2 = test_app(&fs, data);
    let report = app2.restore_session().unwrap();
    assert_eq!(report.restored, 1);
    let tab = app2.active_tab().expect("restored tab");
    assert!(tab.dirty);
    assert!(tab.path.is_none());
    let text = {
        let tab = app2.active_tab_mut().unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "draft note text");
}

#[test]
fn restore_does_not_replay_script_onto_externally_changed_file() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/doc.txt"), b"base\n");
    let data = "/data";
    {
        let mut app = test_app(&fs, data);
        let id = app.open_file(Path::new("/doc.txt")).unwrap();
        let len = app.tab(id).unwrap().buffer.scanned_len();
        app.set_caret(id, len).unwrap();
        app.insert_text(id, "local edit").unwrap();
        app.autosave_now(id).unwrap();
    }
    // Another program changes the file before recovery.
    fs.put_file_direct(Path::new("/doc.txt"), b"EXTERNAL CHANGE\n");
    let mut app2 = test_app(&fs, data);
    let report = app2.restore_session().unwrap();
    assert_eq!(report.restored, 1); // opened clean
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].contains("changed externally"));
    let tab = app2.active_tab().unwrap();
    assert!(!tab.dirty);
    let text = {
        let tab = app2.active_tab_mut().unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "EXTERNAL CHANGE\n");
}

#[test]
fn clean_tabs_reopen_after_crash() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/a.txt"), b"aaa");
    fs.put_file_direct(Path::new("/b.txt"), b"bbb");
    let data = "/data";
    {
        let mut app = test_app(&fs, data);
        app.open_file(Path::new("/a.txt")).unwrap();
        app.open_file(Path::new("/b.txt")).unwrap();
    }
    let mut app2 = test_app(&fs, data);
    let report = app2.restore_session().unwrap();
    assert_eq!(report.restored, 2);
    assert_eq!(app2.tabs().len(), 2);
    assert!(app2.tabs().iter().all(|t| !t.dirty));
}

#[test]
fn successful_save_clears_autosave() {
    let fs = Arc::new(FakeFs::new());
    let data = "/data";
    let mut app = test_app(&fs, data);
    let id = app.new_tab();
    app.insert_text(id, "text").unwrap();
    app.autosave_now(id).unwrap();
    let autosave = app.tab(id).unwrap().autosave_file.clone().unwrap();
    assert!(fs.exists(&autosave));
    app.save_tab_as(id, Path::new("/saved.txt")).unwrap();
    assert!(!fs.exists(&autosave));
    assert_eq!(app.tab(id).unwrap().autosave_kind, AutosaveKind::None);
    assert!(!app.tab(id).unwrap().dirty);
}

#[test]
fn close_tab_refuses_unsaved_changes() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    let id = app.new_tab();
    app.insert_text(id, "dirty").unwrap();
    match app.close_tab(id) {
        Err(EditorError::UnsavedChanges(tid)) => assert_eq!(tid, id),
        other => panic!("expected UnsavedChanges, got {other:?}"),
    }
    app.close_tab_force(id).unwrap();
    assert_eq!(app.tabs().len(), 0);
}

#[test]
fn autosave_threshold_triggers_automatically() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/doc.txt"), b"base");
    let mut app = test_app(&fs, "/data");
    // Threshold is 8 edits by default.
    let id = app.open_file(Path::new("/doc.txt")).unwrap();
    for _ in 0..7 {
        app.insert_text(id, "x").unwrap();
    }
    assert_eq!(app.tab(id).unwrap().autosave_kind, AutosaveKind::None);
    app.insert_text(id, "x").unwrap();
    assert_eq!(app.tab(id).unwrap().autosave_kind, AutosaveKind::Script);
}

/// The window's timer stops when this is false, so nothing may wait behind it.
#[test]
fn timed_work_ends_only_when_the_text_is_kept() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    let id = app.new_tab();
    assert!(!app.has_timed_work());
    app.insert_text(id, "x").unwrap();
    app.maybe_autosave(id).unwrap();
    assert!(app.has_timed_work(), "the copy is not due yet");
    app.set_clock(Some(100_000_000));
    app.maybe_autosave(id).unwrap();
    assert!(app.tab(id).unwrap().autosave_file.is_some());
    assert!(!app.has_timed_work());
    app.undo(id).unwrap();
    app.maybe_autosave(id).unwrap();
    assert!(!app.has_timed_work());
}

fn text_of(app: &mut notepad::editor::App, index: usize) -> String {
    let id = app.tabs()[index].id;
    app.tab_mut(id).unwrap().buffer.text().unwrap()
}

/// A lazy buffer drops parts of a big file and reads them again. After a save
/// the old positions no longer fit the file.
#[test]
fn a_second_save_of_a_big_file_keeps_the_text() {
    for lazy in [false, true] {
        let fs = Arc::new(FakeFs::new());
        let original: String = (0..500_000).map(|i| format!("line {i}\n")).collect();
        fs.put_file_direct(Path::new("/big.txt"), original.as_bytes());
        let mut config = notepad::editor::Config::for_data_dir("/data".into());
        if lazy {
            config.large_file_threshold = 1024;
        }
        let mut app = notepad::editor::App::new(fs.clone(), config);
        let id = app.open_file(Path::new("/big.txt")).unwrap();
        app.set_caret(id, 0).unwrap();
        app.insert_text(id, "first ").unwrap();
        app.save_tab(id).unwrap();
        app.insert_text(id, "second ").unwrap();
        app.save_tab(id).unwrap();
        let saved = String::from_utf8(fs.read_all(Path::new("/big.txt")).unwrap()).unwrap();
        assert!(saved == format!("first second {original}"), "lazy: {lazy}");
        app.undo(id).unwrap();
        assert!(text_of(&mut app, 0) == format!("first {original}"));
    }
}

#[test]
fn a_late_accent_in_an_old_file_does_not_stop_it_from_opening() {
    let fs = Arc::new(FakeFs::new());
    let mut bytes = b"plain line\n".repeat(20_000);
    bytes.extend_from_slice(b"caf\xE9\n");
    fs.put_file_direct(Path::new("/log.txt"), &bytes);
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/log.txt")).unwrap();
    assert_eq!(app.tab(id).unwrap().encoding, Encoding::Windows1252);
    assert!(text_of(&mut app, 0).ends_with("café\n"));
}

#[test]
fn opening_an_open_file_shows_its_tab() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/a.txt"), b"a");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/a.txt")).unwrap();
    app.new_tab();
    assert_eq!(app.open_file(Path::new("/a.txt")).unwrap(), id);
    assert_eq!(app.tabs().len(), 2);
    assert_eq!(app.active_tab_id(), Some(id));
}

#[test]
fn unsaved_text_survives_when_its_file_is_gone_or_changed() {
    for changed in [false, true] {
        let fs = Arc::new(FakeFs::new());
        fs.put_file_direct(Path::new("/doc.txt"), b"base\n");
        {
            let mut app = test_app(&fs, "/data");
            let id = app.open_file(Path::new("/doc.txt")).unwrap();
            app.set_caret(id, 0).unwrap();
            app.insert_text(id, "my edit ").unwrap();
            app.autosave_now(id).unwrap();
        }
        if changed {
            fs.put_file_direct(Path::new("/doc.txt"), b"someone else\n");
        } else {
            fs.remove_file(Path::new("/doc.txt")).unwrap();
        }
        // Twice: the text must still be there after another crash.
        for _ in 0..2 {
            let mut app = test_app(&fs, "/data");
            app.restore_session().unwrap();
            let copy = usize::from(changed);
            assert_eq!(text_of(&mut app, copy), "my edit base\n");
            let tab = &app.tabs()[copy];
            assert!(tab.dirty && tab.path.is_none());
            assert_eq!(app.tabs().len(), 1 + usize::from(changed));
        }
    }
}

#[test]
fn a_new_tab_does_not_overwrite_the_autosave_of_a_restored_one() {
    let fs = Arc::new(FakeFs::new());
    {
        let mut app = test_app(&fs, "/data");
        let first = app.new_tab();
        let second = app.new_tab();
        app.insert_text(second, "keep me").unwrap();
        app.autosave_now(second).unwrap();
        app.close_tab(first).unwrap();
    }
    {
        let mut app = test_app(&fs, "/data");
        app.restore_session().unwrap();
        let new = app.new_tab();
        assert_eq!(app.tab(new).unwrap().title, "Untitled-3");
        app.insert_text(new, "other").unwrap();
        app.autosave_now(new).unwrap();
    }
    let mut app = test_app(&fs, "/data");
    app.restore_session().unwrap();
    assert_eq!(text_of(&mut app, 0), "keep me");
    assert_eq!(text_of(&mut app, 1), "other");
}

#[test]
fn a_damaged_session_file_still_starts_and_keeps_unsaved_text() {
    let fs = Arc::new(FakeFs::new());
    {
        let mut app = test_app(&fs, "/data");
        let id = app.new_tab();
        app.insert_text(id, "keep me").unwrap();
        app.autosave_now(id).unwrap();
    }
    fs.put_file_direct(Path::new("/data/session.json"), b"{ torn");
    for _ in 0..2 {
        let mut app = test_app(&fs, "/data");
        assert_eq!(app.restore_session().unwrap().restored, 1);
        assert_eq!(text_of(&mut app, 0), "keep me");
    }
}

#[test]
fn a_session_file_that_cannot_be_read_or_moved_keeps_unsaved_text() {
    let fs = Arc::new(FakeFs::new());
    {
        let mut app = test_app(&fs, "/data");
        let id = app.new_tab();
        app.insert_text(id, "keep me").unwrap();
        app.autosave_now(id).unwrap();
    }
    // As when a virus scanner holds the file while Notepad starts.
    fs.fail(Failure::ReadPathTimes("/data/session.json".into(), 1));
    fs.fail(Failure::RenameTimes(1));
    let mut app = test_app(&fs, "/data");
    assert_eq!(app.restore_session().unwrap().restored, 1);
    let new = app.new_tab();
    app.insert_text(new, "other").unwrap();
    app.autosave_now(new).unwrap();
    drop(app);
    let mut app = test_app(&fs, "/data");
    assert_eq!(app.restore_session().unwrap().restored, 2);
    assert_eq!(text_of(&mut app, 0), "keep me");
    assert_eq!(text_of(&mut app, 1), "other");
}

/// Close and open again, the way the window does it.
fn reopened(fs: &Arc<FakeFs>, app: App) -> App {
    let mut app = app;
    let dirty: Vec<_> = app
        .tabs()
        .iter()
        .filter(|t| t.dirty)
        .map(|t| t.id)
        .collect();
    for id in dirty {
        app.autosave_now(id).unwrap();
    }
    app.save_session_now().unwrap();
    let mut app = test_app(fs, "/data");
    let report = app.restore_session().unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    app
}

#[test]
fn edits_after_a_save_come_back_once() {
    let fs = Arc::new(FakeFs::new());
    let path = common::abs("/doc.txt");
    fs.put_file_direct(&path, b"base");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(&path).unwrap();
    app.insert_text(id, "one ").unwrap();
    app.save_tab(id).unwrap();
    app.insert_text(id, "two ").unwrap();
    let mut app = reopened(&fs, app);
    assert_eq!(text_of(&mut app, 0), "one two base");
    // Again, now that the text on disk is not where the undo steps start.
    let id = app.tabs()[0].id;
    app.insert_text(id, "three ").unwrap();
    let mut app = reopened(&fs, app);
    assert_eq!(text_of(&mut app, 0), "one two three base");
    assert_eq!(app.tabs()[0].path.as_deref(), Some(path.as_path()));
    // Undone past the save, the file on disk is the newer one.
    let id = app.tabs()[0].id;
    app.save_tab(id).unwrap();
    app.insert_text(id, "four ").unwrap();
    app.save_tab(id).unwrap();
    app.undo(id).unwrap();
    let mut app = reopened(&fs, app);
    assert_eq!(text_of(&mut app, 0), "one two three base");
    assert!(app.tabs()[0].dirty);
}

#[test]
fn a_restored_text_stays_unsaved_when_typing_is_undone() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    let id = app.new_tab();
    app.insert_text(id, "keep me").unwrap();
    let mut app = reopened(&fs, app);
    let id = app.tabs()[0].id;
    app.insert_text(id, "typo").unwrap();
    app.autosave_now(id).unwrap();
    app.undo(id).unwrap();
    assert!(app.tabs()[0].dirty);
    let mut app = reopened(&fs, app);
    assert_eq!(text_of(&mut app, 0), "keep me");
}

#[test]
fn text_undone_to_nothing_does_not_come_back() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    app.new_tab();
    let id = app.new_tab();
    app.insert_text(id, "never mind").unwrap();
    app.autosave_now(id).unwrap();
    let kept = app.tabs()[1].autosave_file.clone().unwrap();
    app.undo(id).unwrap();
    assert!(!fs.exists(&kept));
    let mut app = reopened(&fs, app);
    assert_eq!(text_of(&mut app, 1), "");
}

#[test]
fn every_tab_comes_back_in_its_place() {
    let fs = Arc::new(FakeFs::new());
    let path = common::abs("/doc.txt");
    fs.put_file_direct(&path, b"some text");
    let mut app = test_app(&fs, "/data");
    app.new_tab();
    let draft = app.new_tab();
    app.insert_text(draft, "draft").unwrap();
    let doc = app.open_file(&path).unwrap();
    app.set_selection(doc, 5, 9).unwrap();
    app.tab_mut(doc).unwrap().zoom = 1.5;
    app.new_tab();
    app.activate_tab(doc).unwrap();
    let app = reopened(&fs, app);
    let titles: Vec<_> = app.tabs().iter().map(|tab| tab.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Untitled-1", "Untitled-2", "doc.txt", "Untitled-3"]
    );
    let tab = app.active_tab().unwrap();
    assert_eq!(
        (tab.title.as_str(), tab.primary().range()),
        ("doc.txt", (5, 9))
    );
    assert_eq!(tab.zoom, 1.5);
}

#[test]
fn a_lost_file_does_not_move_the_active_tab_or_vanish_silently() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    for name in ["/a.txt", "/b.txt", "/c.txt"] {
        fs.put_file_direct(&common::abs(name), name.as_bytes());
        app.open_file(&common::abs(name)).unwrap();
    }
    let b = app.tabs()[1].id;
    app.activate_tab(b).unwrap();
    app.save_session_now().unwrap();
    fs.remove_file(&common::abs("/a.txt")).unwrap();
    let mut app = test_app(&fs, "/data");
    let report = app.restore_session().unwrap();
    assert!(
        report.warnings[0].contains("a.txt"),
        "{:?}",
        report.warnings
    );
    assert_eq!(app.active_tab().unwrap().title, "b.txt");
}
