//! Several windows of one app keep their own places.

use workspaces_core::{
    apply, capture_places, DenyList, FakeWindow, HeadlessDesktop, Monitor, Rect, WindowId,
    Workspace,
};

const BRAVE: &str = r"C:\Apps\brave.exe";

fn desktop(titles: &[&str]) -> HeadlessDesktop {
    let mut desktop = HeadlessDesktop::default();
    desktop
        .monitors
        .push(Monitor::virtual_screen("one", 0, 1920, 1080, 96));
    for (id, title) in (1..).zip(titles) {
        add(&mut desktop, id, title, place(id));
    }
    desktop
}

fn place(id: u64) -> Rect {
    let left = (id as i32 - 1) * 640;
    Rect::new(left, 0, left + 640, 1080)
}

fn add(desktop: &mut HeadlessDesktop, id: u64, title: &str, frame: Rect) {
    let mut window = FakeWindow::new(id, BRAVE, frame);
    window.window.title = title.into();
    desktop.add(window);
}

fn scatter(desktop: &mut HeadlessDesktop) {
    for window in desktop.windows.values_mut() {
        window.window.frame = Rect::new(300, 200, 900, 700);
    }
}

fn frames(desktop: &HeadlessDesktop, ids: &[u64]) -> Vec<Rect> {
    ids.iter()
        .map(|id| desktop.frame_of(*id).unwrap())
        .collect()
}

#[test]
fn two_and_three_windows_go_back_to_their_own_places() {
    for titles in [&["Mail", "Maps"][..], &["Mail", "Maps", "Music"]] {
        let mut desktop = desktop(titles);
        let deny = DenyList::default();
        let saved = capture_places(&desktop, "Web", &deny).unwrap();
        // Through the file, as after a restart.
        let saved = Workspace::from_toml(&saved.to_toml()).unwrap();
        scatter(&mut desktop);
        let report = apply(&saved, &mut desktop, &deny).unwrap();
        assert!(report.all_placed());
        let ids: Vec<u64> = (1..=titles.len() as u64).collect();
        let homes: Vec<Rect> = ids.iter().map(|id| place(*id)).collect();
        assert_eq!(frames(&desktop, &ids), homes);
        report.undo.restore(&mut desktop);
        let away = Rect::new(300, 200, 900, 700);
        assert_eq!(frames(&desktop, &ids), vec![away; ids.len()]);
    }
}

#[test]
fn titles_win_and_the_rest_pair_in_order() {
    let mut desktop = desktop(&["Mail", "Maps", "Music"]);
    let deny = DenyList::default();
    let saved = capture_places(&desktop, "Web", &deny).unwrap();
    // Music moved to the first window; the other two pages changed.
    for (id, title) in [(1, "Music"), (2, "News"), (3, "Shop")] {
        let window = desktop.windows.get_mut(&WindowId(id)).unwrap();
        window.window.title = title.into();
    }
    scatter(&mut desktop);
    apply(&saved, &mut desktop, &deny).unwrap();
    assert_eq!(frames(&desktop, &[1, 2, 3]), [place(3), place(1), place(2)]);
}

#[test]
fn an_extra_window_stays_but_one_saved_place_takes_them_all() {
    let deny = DenyList::default();
    let mut two = desktop(&["Mail", "Maps"]);
    let saved = capture_places(&two, "Web", &deny).unwrap();
    let extra = Rect::new(500, 100, 1500, 800);
    add(&mut two, 9, "New", extra);
    let report = apply(&saved, &mut two, &deny).unwrap();
    assert_eq!(report.windows.len(), 2);
    assert_eq!(two.frame_of(9), Some(extra));

    let mut one = desktop(&["Mail"]);
    let saved = capture_places(&one, "Web", &deny).unwrap();
    assert!(!saved.to_toml().contains("Mail"), "no titles unless needed");
    add(&mut one, 9, "New", extra);
    apply(&saved, &mut one, &deny).unwrap();
    assert_eq!(frames(&one, &[1, 9]), [place(1), place(1)]);
}

#[test]
fn a_class_that_changes_with_every_start_is_not_saved() {
    let mut desktop = HeadlessDesktop::default();
    desktop
        .monitors
        .push(Monitor::virtual_screen("one", 0, 1920, 1080, 96));
    let classes = ["HwndWrapper[App.exe;;b1c2]", "Chrome_WidgetWin_1", ""];
    for (id, class) in (1..).zip(classes) {
        let exe = format!(r"C:\Apps\{id}.exe");
        desktop.add(FakeWindow::new(id, &exe, Rect::new(0, 0, 900, 900)));
        let window = desktop.windows.get_mut(&WindowId(id)).unwrap();
        window.window.class = class.into();
    }
    let saved = capture_places(&desktop, "Coding", &DenyList::default()).unwrap();
    let kept: Vec<_> = saved.rules.iter().map(|r| r.class.as_deref()).collect();
    assert_eq!(kept, [None, Some("Chrome_WidgetWin_1"), None]);
}
