mod common;

use common::test_app;
use notepad::fake::FakeFs;
use notepad::find::{find_all, find_next, replace_all, FindOptions};
use std::path::Path;
use std::sync::Arc;

fn opts(case_sensitive: bool, regex: bool, whole_word: bool) -> FindOptions {
    FindOptions {
        case_sensitive,
        regex,
        whole_word,
    }
}

#[test]
fn literal_case_insensitive_by_default() {
    let matches = find_all("Hello hello HELLO", "hello", &opts(false, false, false)).unwrap();
    assert_eq!(matches.len(), 3);
    assert_eq!(matches[0].start, 0);
    assert_eq!(matches[0].end, 5);
}

#[test]
fn literal_case_sensitive() {
    let matches = find_all("Hello hello", "hello", &opts(true, false, false)).unwrap();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].start, 6);
}

#[test]
fn whole_word_matching() {
    let matches = find_all("cat catalog cat", "cat", &opts(false, false, true)).unwrap();
    assert_eq!(matches.len(), 2);
}

#[test]
fn regex_with_groups() {
    let matches = find_all("abc123 def456", r"[a-z]+(\d+)", &opts(true, true, false)).unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].start, 0);
    assert_eq!(matches[0].end, 6);
}

#[test]
fn invalid_regex_is_error() {
    assert!(find_all("text", "([", &opts(false, true, false)).is_err());
}

#[test]
fn empty_query_is_error() {
    assert!(find_all("text", "", &FindOptions::default()).is_err());
}

#[test]
fn char_offsets_with_multibyte_text() {
    let text = "🦊🦊 target 中中";
    let matches = find_all(text, "target", &opts(true, false, false)).unwrap();
    assert_eq!(matches.len(), 1);
    // Two emoji + one space = 3 chars before the match.
    assert_eq!(matches[0].start, 3);
    assert_eq!(matches[0].end, 9);
}

#[test]
fn find_next_from_offset_and_wrap() {
    let text = "one two one two one";
    let m = find_next(text, "one", 1, &opts(true, false, false), false).unwrap();
    assert_eq!(m.map(|m| m.start), Some(8));
    // No match after the last one starts, without wrap.
    let m = find_next(text, "one", 17, &opts(true, false, false), false).unwrap();
    assert_eq!(m, None);
    // With wrap it continues from the start.
    let m = find_next(text, "one", 17, &opts(true, false, false), true).unwrap();
    assert_eq!(m.map(|m| m.start), Some(0));
}

#[test]
fn replace_all_literal() {
    let (text, count) = replace_all("aaa", "a", "b", &opts(true, false, false)).unwrap();
    assert_eq!(text, "bbb");
    assert_eq!(count, 3);
}

#[test]
fn replace_all_regex_expands_groups() {
    let (text, count) = replace_all(
        "abc123",
        r"([a-z]+)(\d+)",
        "$2-$1",
        &opts(true, true, false),
    )
    .unwrap();
    assert_eq!(text, "123-abc");
    assert_eq!(count, 1);
}

#[test]
fn replace_all_literal_does_not_expand_dollar() {
    let (text, _) = replace_all("aaa", "a", "$1", &opts(true, false, false)).unwrap();
    assert_eq!(text, "$1$1$1");
}

#[test]
fn replace_all_no_match_returns_original() {
    let (text, count) = replace_all("aaa", "z", "b", &opts(true, false, false)).unwrap();
    assert_eq!(text, "aaa");
    assert_eq!(count, 0);
}

#[test]
fn zero_width_matches_are_skipped() {
    let matches = find_all("abc", r"\b", &opts(true, true, false)).unwrap();
    assert_eq!(matches.len(), 0);
    let (text, count) = replace_all("abc", r"\b", "X", &opts(true, true, false)).unwrap();
    assert_eq!(text, "abc");
    assert_eq!(count, 0);
}

#[test]
fn app_replace_all_is_single_undo_step() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.txt"), b"foo bar foo baz foo");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.txt")).unwrap();
    let count = app
        .replace_all(id, "foo", "qux", &opts(true, false, false))
        .unwrap();
    assert_eq!(count, 3);
    let tab = app.tab(id).unwrap();
    let len = tab.buffer.scanned_len();
    let _ = len;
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
fn app_find_next_selects_match() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(Path::new("/f.txt"), b"alpha beta gamma");
    let mut app = test_app(&fs, "/data");
    let id = app.open_file(Path::new("/f.txt")).unwrap();
    let m = app
        .find_next(id, "beta", &FindOptions::default(), false)
        .unwrap()
        .expect("match");
    assert_eq!((m.start, m.end), (6, 10));
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.primary().range(), (6, 10));
    // Replace the selection.
    app.replace_current(id, "BETA").unwrap();
    let text = {
        let tab = app.tab_mut(id).unwrap();
        let len = tab.buffer.scanned_len();
        tab.buffer.slice(0, len).unwrap()
    };
    assert_eq!(text, "alpha BETA gamma");
}

#[test]
fn replace_next_replaces_only_a_selected_match() {
    use notepad::editor::{App, Config};
    let fs = std::sync::Arc::new(notepad::fake::FakeFs::new());
    let mut app = App::new(fs, Config::for_data_dir("/data".into()));
    let id = app.new_tab();
    app.insert_text(id, "cat dog cat").unwrap();
    app.set_selection(id, 4, 7).unwrap();
    let options = FindOptions::default();
    let mut step = || {
        let found = app.replace_next(id, "cat", "cow", &options).unwrap();
        let text = app.tab_mut(id).unwrap().buffer.text().unwrap();
        (found.map(|found| found.start), text)
    };
    assert_eq!(step(), (Some(8), "cat dog cat".into()));
    assert_eq!(step(), (Some(0), "cat dog cow".into()));
    assert_eq!(step(), (None, "cow dog cow".into()));
}
