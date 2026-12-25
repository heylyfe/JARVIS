use std::fs;
use std::path::Path;
use std::time::Duration;
use workspaces_app::*;
use workspaces_core::{
    DenyList, FakeDesktop, FakeWindow, History, Monitor, OpenItem, OpenStep, Opening, Rect,
    Snapshot, StepState, WindowId, Workspace,
};

const CODE: &str = r"C:\Apps\Code.exe";
const FRAME: Rect = Rect::new(20, 20, 500, 600);

fn desktop() -> FakeDesktop {
    let mut desktop = FakeDesktop {
        monitors: vec![Monitor::virtual_screen("main", 0, 1920, 1080, 96)],
        ..Default::default()
    };
    desktop.add(FakeWindow::new(1, CODE, FRAME));
    desktop
}

fn workspace(name: &str) -> Workspace {
    capture_current(&desktop(), name, &DenyList::default()).unwrap()
}

fn store(folder: &Path) -> SetupStore {
    SetupStore::new(folder.join("setups"), folder.join("notes"))
}

fn names(store: &SetupStore) -> Vec<String> {
    let setups = store.load().unwrap().setups;
    setups
        .into_iter()
        .map(|saved| saved.workspace.name)
        .collect()
}

#[test]
fn create_rename_edit_delete_and_reload() {
    let folder = tempfile::tempdir().unwrap();
    let store = store(folder.path());
    let mut coding = store.create(&workspace("Coding")).unwrap();
    let study = store.create(&workspace("Study")).unwrap();
    assert_eq!(names(&store), ["Coding", "Study"]);
    assert_eq!(free_name(names(&store).into_iter()), "New setup 1");
    assert!(store.create(&workspace("CODING")).is_err());

    let mut taken = coding.clone();
    taken.workspace.name = "study".into();
    let error = store.save(&mut taken).unwrap_err();
    assert!(error.contains("Nothing changed"), "{error}");
    assert_eq!(names(&store), ["Coding", "Study"]);

    coding.workspace.name = " Focus ".into();
    coding.project.pages = vec!["https://a.example".into()];
    coding
        .project
        .open_with
        .insert("Code.exe".into(), r"D:\x".into());
    coding.project.tidy = true;
    store.save(&mut coding).unwrap();
    let loaded = store.load().unwrap();
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    assert_eq!(loaded.setups[0].workspace.name, "Focus");
    assert_eq!(loaded.setups[0].project, coding.project);
    assert_eq!(loaded.setups[0].path, coding.path);

    store.delete(&coding).unwrap();
    store.delete(&study).unwrap();
    assert!(names(&store).is_empty());
    let left = fs::read_dir(folder.path().join("setups/Projects")).unwrap();
    assert_eq!(left.count(), 0);
}

#[test]
fn bad_files_are_skipped_with_a_clear_message() {
    let folder = tempfile::tempdir().unwrap();
    let store = store(folder.path());
    let saved = store.create(&workspace("Coding")).unwrap();
    let setups = folder.path().join("setups");
    fs::write(setups.join("broken.toml"), "not valid = [").unwrap();
    fs::write(setups.join("same.toml"), workspace("coding").to_toml()).unwrap();
    fs::write(setups.join("notes.txt"), "leave this alone").unwrap();
    fs::create_dir(setups.join("Projects")).unwrap();
    let extras = setups
        .join("Projects")
        .join(saved.path.file_name().unwrap());
    fs::write(extras, "junk").unwrap();

    let loaded = store.load().unwrap();
    assert_eq!(loaded.setups.len(), 1);
    for part in ["broken.toml", "two workspaces", "What opens with Coding"] {
        let named = loaded.problems.iter().any(|problem| problem.contains(part));
        assert!(named, "{part}: {:?}", loaded.problems);
    }

    let mut outside = saved.clone();
    outside.path = folder.path().join("outside.toml");
    fs::write(&outside.path, "").unwrap();
    assert!(store.save(&mut outside).unwrap_err().contains("Refusing"));
    assert!(store.delete(&outside).is_err() && outside.path.exists());
}

#[test]
fn the_first_line_of_the_note_is_where_you_left_off() {
    let folder = tempfile::tempdir().unwrap();
    let store = store(folder.path());
    let mut saved = store.create(&workspace("A/B")).unwrap();
    assert_eq!(saved.left_off, None);
    let note = store.leave_off(&mut saved, "fix the folder bug").unwrap();
    assert_eq!(note, folder.path().join("notes/Projects/A_B.md"));
    store.save(&mut saved).unwrap();

    fs::write(&note, "\u{feff}\r\n# fix the folder bug\r\n\r\nMore\r\n").unwrap();
    store.leave_off(&mut saved, "write\r\ntests").unwrap();
    let text = fs::read_to_string(&note).unwrap();
    assert_eq!(text, "\u{feff}\r\n# write  tests\r\n\r\nMore\r\n");
    let left_off = store.load().unwrap().setups[0].left_off.clone().unwrap();
    assert_eq!(left_off.line, "write  tests");

    // Another setup with the same safe name gets its own note.
    let mut other = store.create(&workspace("A_B")).unwrap();
    assert_ne!(store.leave_off(&mut other, "x").unwrap(), note);
    for bad in ["../x.md", "/etc/x.md", "x.exe", ""] {
        other.project.note = Some(bad.into());
        assert_eq!(store.note_path(&other.project), None, "{bad}");
    }
    let day = Duration::from_secs(86_400);
    let said = [0, 1, 5, 90].map(|days| how_long_ago(day * days));
    assert_eq!(said, ["today", "yesterday", "5 days ago", "3 months ago"]);
}

#[test]
fn typed_lines_become_pages_and_paths() {
    let typed =
        "https://a.example/x\r\n\r\n \"D:\\My files\\plan.pdf\"\nexample.com\n\\\\nas\\film";
    let (pages, paths) = sort_extras(typed).unwrap();
    assert_eq!(pages, ["https://a.example/x", "https://example.com"]);
    assert_eq!(paths, [r"D:\My files\plan.pdf", r"\\nas\film"]);
    for bad in ["my notes", "javascript://x.y", "file:///c:/x"] {
        assert!(sort_extras(bad).is_err(), "{bad}");
    }
}

#[test]
fn undo_and_results_are_said_in_plain_words() {
    let mut desktop = desktop();
    let mut history = History::default();
    let deny = DenyList::default();
    let nothing = undo_setup(&mut desktop, &mut history, &deny);
    assert_eq!(nothing, "There is nothing to undo.");
    history.push(Snapshot::take(&desktop, &[WindowId(1)]));
    desktop.windows.get_mut(&WindowId(1)).unwrap().window.frame = Rect::new(0, 0, 99, 99);
    let back = undo_setup(&mut desktop, &mut history, &deny);
    assert!(back.contains("back where they were"), "{back}");
    assert_eq!(desktop.frame_of(1), Some(FRAME));

    let step = |state| OpenStep {
        item: OpenItem::Path("x".into()),
        state,
    };
    let mut opening = Opening {
        steps: vec![step(StepState::Opened), step(StepState::Failed("x".into()))],
        minimised: 2,
        ..Default::default()
    };
    assert_eq!(
        opening_text("Coding", &opening),
        "Coding is open, except for one thing. 2 other windows were minimised."
    );
    opening.paused = Some("a game is running".into());
    let paused = opening_text("Coding", &opening);
    assert_eq!(paused, "Coding stopped: a game is running.");
}

#[test]
fn this_window_is_not_saved_as_part_of_a_setup() {
    let mut desktop = desktop();
    let own = std::env::current_exe().unwrap();
    desktop.add(FakeWindow::new(3, &own.to_string_lossy(), FRAME));
    let captured = capture_current(&desktop, "Coding", &left_alone()).unwrap();
    assert_eq!(captured.rules.len(), 1);
    assert_eq!(captured.rules[0].exe, CODE);
}
