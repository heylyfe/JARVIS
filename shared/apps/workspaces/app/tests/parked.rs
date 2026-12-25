use workspaces_app::chats::Program;
use workspaces_app::parked::{choices, pick, Parked, ParkedStore};
use workspaces_core::{DenyList, FakeDesktop, FakeWindow, Rect, WindowId, WindowState};

fn parked(window: u64, at: u64) -> Parked {
    Parked {
        window,
        program: Program::default(),
        exe: r"C:\notes.exe".into(),
        title: "Notes".into(),
        at,
    }
}

#[test]
fn parked_windows_are_kept_until_they_come_back() {
    let folder = tempfile::tempdir().unwrap();
    let store = ParkedStore::new(folder.path().join("parked"));
    assert!(store.load(|_| true).is_empty());
    for (window, at) in [(1, 10), (2, 30), (3, 20), (1, 40)] {
        store.add(&parked(window, at)).unwrap();
    }
    let order = |all: Vec<Parked>| all.iter().map(|one| one.window).collect::<Vec<_>>();
    assert_eq!(order(store.load(|_| true)), [1, 2, 3]);
    // Restored from the taskbar, and never listed again.
    assert_eq!(order(store.load(|one| one.window != 2)), [1, 3]);
    assert_eq!(order(store.load(|_| true)), [1, 3]);
    std::fs::write(folder.path().join("parked/9.json"), "nonsense").unwrap();
    assert_eq!(store.load(|_| true).len(), 2);
}

#[test]
fn games_admin_and_fullscreen_windows_are_left_alone() {
    let mut desk = FakeDesktop::default();
    let programs = [
        r"C:\notes.exe",
        r"C:\admin.exe",
        r"D:\steamapps\common\game\game.exe",
        r"C:\gone.exe",
    ];
    for (id, exe) in programs.into_iter().enumerate() {
        let mut one = FakeWindow::new(id as u64, exe, Rect::new(0, 0, 800, 600));
        one.window.title = exe.into();
        desk.add(one);
    }
    let id = |number| WindowId(number);
    desk.windows.get_mut(&id(1)).unwrap().window.elevated = true;
    desk.windows.get_mut(&id(3)).unwrap().window.state = WindowState::Minimized;
    let deny = DenyList::default();
    let left = choices(&desk, &deny).unwrap();
    assert_eq!(left.iter().map(|one| one.id).collect::<Vec<_>>(), [id(0)]);
    assert!(pick(&desk, &deny, id(0)).is_ok());
    assert!(pick(&desk, &deny, id(2)).is_err());
    // Nothing at all while a game fills the screen.
    desk.windows.get_mut(&id(2)).unwrap().window.fullscreen = true;
    assert!(choices(&desk, &deny).is_err());
}
