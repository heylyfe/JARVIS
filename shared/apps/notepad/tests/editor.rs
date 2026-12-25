mod common;

use common::test_app;
use notepad::editor::wrap_text;
use notepad::fake::FakeFs;
use notepad::fs::FsBackend;
use notepad::theme::Theme;
use std::path::Path;
use std::sync::Arc;

#[test]
fn new_tab_edit_save_as_open_round_trip() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    let id = app.new_tab();
    app.insert_text(id, "hello").unwrap();
    app.insert_newline(id).unwrap();
    app.insert_text(id, "world").unwrap();
    app.save_tab_as(id, Path::new("/out.txt")).unwrap();
    let saved = fs.read_all(Path::new("/out.txt")).unwrap();
    let expected: &[u8] = if cfg!(windows) {
        b"hello\r\nworld"
    } else {
        b"hello\nworld"
    };
    assert_eq!(saved, expected);
    assert!(!app.tab(id).unwrap().dirty);

    let id2 = app.open_file(Path::new("/out.txt")).unwrap();
    let text = {
        let tab = app.tab_mut(id2).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text.as_bytes(), expected);
}

#[test]
fn multi_cursor_insert_and_single_undo() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    let id = app.new_tab();
    app.insert_text(id, "ab").unwrap();
    // Primary caret to 0, secondary at 2.
    app.set_caret(id, 0).unwrap();
    app.add_cursor_at(id, 2).unwrap();
    app.insert_text(id, "X").unwrap();
    let text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "XabX");
    // Cursor order preserved: primary first.
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.cursors.len(), 2);
    assert_eq!(tab.cursors[0].caret, 1);
    assert_eq!(tab.cursors[1].caret, 3);
    // One undo removes both insertions.
    app.undo(id).unwrap();
    let text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "ab");
}

#[test]
fn multi_cursor_backspace() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    let id = app.new_tab();
    app.insert_text(id, "abc").unwrap();
    // Primary caret ends at 3; add another at 1.
    app.add_cursor_at(id, 1).unwrap();
    app.backspace(id).unwrap();
    let text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    // Backspace at 3 deletes 'c', backspace at 1 deletes 'a'.
    assert_eq!(text, "b");
}

#[test]
fn backspace_with_selection_deletes_selection() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.txt"), b"hello world");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.txt")).unwrap();
    app.find_next(id, "world", &Default::default(), false)
        .unwrap();
    app.backspace(id).unwrap();
    let text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "hello ");
}

#[test]
fn add_cursor_at_next_match() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.txt"), b"foo bar foo baz foo");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.txt")).unwrap();
    app.find_next(id, "foo", &Default::default(), false)
        .unwrap();
    assert!(app
        .add_cursor_at_next_match(id, "foo", &Default::default())
        .unwrap());
    assert!(app
        .add_cursor_at_next_match(id, "foo", &Default::default())
        .unwrap());
    assert_eq!(app.tab(id).unwrap().cursors.len(), 3);
    // Typing replaces all three selections in one undo step.
    app.insert_text(id, "qux").unwrap();
    let text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "qux bar qux baz qux");
    app.undo(id).unwrap();
    let text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "foo bar foo baz foo");
}

#[test]
fn goto_line_and_status() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.txt"), b"one\ntwo\nthree\n");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.txt")).unwrap();
    assert!(app.goto_line(id, 3).unwrap());
    let status = app.status_line(id).unwrap();
    assert_eq!((status.line, status.col), (3, 1));
    assert_eq!(status.line_count, Some(4)); // trailing newline = empty line 4
    assert!(!app.goto_line(id, 99).unwrap());
}

#[test]
fn wrap_text_breaks_at_words() {
    assert_eq!(wrap_text("hello world foo", 11), vec!["hello world", "foo"]);
    assert_eq!(wrap_text("aaaaaaaa", 3), vec!["aaa", "aaa", "aa"]);
    assert_eq!(wrap_text("a b c", 2), vec!["a", "b", "c"]);
    assert_eq!(wrap_text("", 5), vec![""]);
    assert_eq!(wrap_text("x\ny", 10), vec!["x", "y"]);
    assert_eq!(wrap_text("hello", 100), vec!["hello"]);
}

#[test]
fn zoom_is_clamped() {
    let fs = Arc::new(FakeFs::new());
    let mut app = test_app(&fs, "/data");
    let id = app.new_tab();
    app.set_zoom(id, 10.0).unwrap();
    assert_eq!(app.tab(id).unwrap().zoom, 3.0);
    app.set_zoom(id, 0.1).unwrap();
    assert_eq!(app.tab(id).unwrap().zoom, 0.5);
    app.set_zoom(id, 1.5).unwrap();
    assert_eq!(app.tab(id).unwrap().zoom, 1.5);
    let status = app.status_line(id).unwrap();
    assert_eq!(status.zoom, 1.5);
}

#[test]
fn wrap_setting_and_view_model() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.txt"), b"hello world this wraps");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.txt")).unwrap();
    app.set_wrap(id, true, 11).unwrap();
    let view = app.view(40, &Theme::dark()).unwrap();
    assert!(view.wrap);
    assert_eq!(view.lines.len(), 2);
    assert_eq!(view.lines[0].text, "hello world");
    assert_eq!(view.lines[1].text, "this wraps");
    // Plain text fast path: one span per line.
    assert_eq!(view.lines[0].spans.len(), 1);
}

#[test]
fn view_model_highlights_rust_with_syntax_colors() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(
        Path::new("/f.rs"),
        b"fn main() { let x = 42; } // comment\n",
    );
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.rs")).unwrap();
    let status = app.status_line(id).unwrap();
    assert_eq!(status.language, "Rust");
    let view = app.view(40, &Theme::dark()).unwrap();
    assert!(view.lines[0].spans.len() > 1);
    // Keyword color differs from comment color in the dark theme.
    let dark = Theme::dark();
    let light = Theme::light();
    assert_ne!(
        dark.syntax(notepad::highlight::Scope::Keyword),
        dark.syntax(notepad::highlight::Scope::Comment)
    );
    assert_ne!(
        dark.syntax(notepad::highlight::Scope::Keyword),
        light.syntax(notepad::highlight::Scope::Keyword)
    );
}

#[test]
fn unknown_extension_is_plain_text_fast_path() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.zzz"), b"fn main() {}");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.zzz")).unwrap();
    let status = app.status_line(id).unwrap();
    assert_eq!(status.language, "Plain text");
    let view = app.view(40, &Theme::dark()).unwrap();
    assert_eq!(view.lines[0].spans.len(), 1);
}

#[test]
fn tab_switching_and_cycling() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/a.txt"), b"a");
    fs.put_file_direct(Path::new("/b.txt"), b"b");
    let mut app = test_app(&fs, "/data");
    let a = app.open_file(Path::new("/a.txt")).unwrap();
    let b = app.open_file(Path::new("/b.txt")).unwrap();
    assert_eq!(app.active_tab_id(), Some(b));
    app.activate_tab(a).unwrap();
    assert_eq!(app.active_tab_id(), Some(a));
    app.cycle_tab();
    assert_eq!(app.active_tab_id(), Some(b));
    let view = app.view(10, &Theme::dark()).unwrap();
    assert_eq!(view.tabs, vec!["a.txt", "b.txt"]);
    assert_eq!(view.active_tab, 1);
}

#[test]
fn dirty_flag_tracks_save_point_precisely() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.txt"), b"base");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.txt")).unwrap();
    assert!(!app.tab(id).unwrap().dirty);
    app.insert_text(id, "x").unwrap();
    assert!(app.tab(id).unwrap().dirty);
    app.undo(id).unwrap();
    // Back at the save point: not dirty.
    assert!(!app.tab(id).unwrap().dirty);
    app.redo(id).unwrap();
    assert!(app.tab(id).unwrap().dirty);
    app.save_tab(id).unwrap();
    assert!(!app.tab(id).unwrap().dirty);
}

#[test]
fn large_file_status_shows_scan_progress() {
    let fs = Arc::new(FakeFs::new());
    let mut content = String::new();
    for i in 0..200_000 {
        content.push_str(&format!("line {i}\n"));
    }
    fs.put_file_direct(Path::new("/big.txt"), content.as_bytes());
    let mut config = notepad::editor::Config::for_data_dir(std::path::PathBuf::from("/data"));
    config.large_file_threshold = 1024; // force lazy open
    let mut app = notepad::editor::App::new(fs.clone(), config);
    app.set_clock(Some(1_000_000));
    let id = app.open_file(Path::new("/big.txt")).unwrap();
    let status = app.status_line(id).unwrap();
    assert!(!status.scan_complete);
    assert_eq!(status.line_count, None);
    assert!(status.total_chars.is_none());
    // Idle scan steps complete the scan.
    while app.scan_step(id).unwrap() {}
    let status = app.status_line(id).unwrap();
    assert!(status.scan_complete);
    assert_eq!(status.line_count, Some(200_001));
}

#[test]
fn encoding_indicator_visible_for_each_encoding() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/u8.txt"), "héllo".as_bytes());
    fs.put_file_direct(
        Path::new("/u16.txt"),
        &notepad::encoding::encode(notepad::Encoding::Utf16Le, true, "hi\r\n").unwrap(),
    );
    fs.put_file_direct(Path::new("/legacy.txt"), &[0xE9]);
    let mut app = test_app(&fs, "/data");
    let a = app.open_file(Path::new("/u8.txt")).unwrap();
    assert_eq!(app.status_line(a).unwrap().encoding_indicator, "UTF-8");
    let b = app.open_file(Path::new("/u16.txt")).unwrap();
    assert_eq!(
        app.status_line(b).unwrap().encoding_indicator,
        "UTF-16 LE (BOM)"
    );
    let c = app.open_file(Path::new("/legacy.txt")).unwrap();
    assert_eq!(
        app.status_line(c).unwrap().encoding_indicator,
        "Windows-1252"
    );
}
