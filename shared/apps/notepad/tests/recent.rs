mod common;

use common::abs;
use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::recent::{RecentStore, MAX_RECENT_FILES};
use std::path::Path;
use std::sync::Arc;

#[test]
fn recent_store_is_mru_deduplicated_bounded_and_persistent() {
    let fs = Arc::new(FakeFs::new());
    let mut store = RecentStore::new(fs.clone(), abs("/data").as_path());
    for index in 0..25 {
        store.record(&abs(&format!("/file{index}.txt"))).unwrap();
    }
    let paths = store.paths().unwrap();
    assert_eq!(paths.len(), MAX_RECENT_FILES);
    assert_eq!(paths.first().unwrap(), &abs("/file24.txt"));
    assert_eq!(paths.last().unwrap(), &abs("/file5.txt"));
    store.record(abs("/file10.txt").as_path()).unwrap();
    let paths = store.paths().unwrap();
    assert_eq!(paths.first().unwrap(), &abs("/file10.txt"));
    assert_eq!(
        paths
            .iter()
            .filter(|path| path.as_path() == abs("/file10.txt").as_path())
            .count(),
        1
    );

    let mut reopened = RecentStore::new(fs, abs("/data").as_path());
    assert_eq!(reopened.paths().unwrap(), paths);
    assert!(reopened.record(Path::new("relative.txt")).is_err());
}

#[test]
fn app_records_opens_and_open_recent_moves_the_entry_to_the_front() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(abs("/a.txt").as_path(), b"a");
    fs.put_file_direct(abs("/b.txt").as_path(), b"b");
    let mut app = App::new(fs, Config::for_data_dir(abs("/data")));
    app.open_file(abs("/a.txt").as_path()).unwrap();
    app.open_file(abs("/b.txt").as_path()).unwrap();
    assert_eq!(
        app.recent_files().unwrap(),
        vec![abs("/b.txt"), abs("/a.txt")]
    );
    let id = app.open_recent(1).unwrap();
    assert_eq!(
        app.tab(id).unwrap().path.as_deref(),
        Some(abs("/a.txt").as_path())
    );
    assert_eq!(
        app.recent_files().unwrap(),
        vec![abs("/a.txt"), abs("/b.txt")]
    );
    assert!(app.open_recent(99).is_err());
}

#[test]
fn app_makes_relative_paths_absolute_before_recording_them() {
    let fs = Arc::new(FakeFs::new());
    let relative = Path::new("relative-recent.txt");
    let absolute = std::path::absolute(relative).unwrap();
    fs.put_file_direct(&absolute, b"relative");
    let mut app = App::new(fs, Config::for_data_dir(abs("/data")));
    let id = app.open_file(relative).unwrap();
    assert_eq!(
        app.tab(id).unwrap().path.as_deref(),
        Some(absolute.as_path())
    );
    assert_eq!(app.recent_files().unwrap(), vec![absolute]);
}

#[test]
fn corrupt_recent_history_is_explicit_and_does_not_block_opening_a_file() {
    let fs = Arc::new(FakeFs::new());
    fs.put_file_direct(abs("/data/recent.json").as_path(), b"not json");
    fs.put_file_direct(abs("/a.txt").as_path(), b"a");
    let mut app = App::new(fs, Config::for_data_dir(abs("/data")));
    let id = app.open_file(abs("/a.txt").as_path()).unwrap();
    let status = app.status_line(id).unwrap();
    assert!(
        status
            .message
            .as_deref()
            .is_some_and(|message| message.contains("recent history")),
        "{status:?}"
    );
    assert!(app.recent_files().is_err());
}
