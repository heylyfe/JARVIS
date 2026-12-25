use workspaces_core::*;

const A: &str = r"\\?\DISPLAY#AAA0001#1";
const B: &str = r"\\?\DISPLAY#BBB0002#2";
const C: &str = r"\\?\DISPLAY#CCC0003#3";

fn monitor(path: &str, left: i32, primary: bool) -> Monitor {
    Monitor {
        device_path: path.into(),
        bounds: Rect::new(left, 0, left + 1920, 1080),
        work_area: Rect::new(left, 0, left + 1920, 1040),
        dpi: 96,
        primary,
    }
}

fn desk(paths: &[&str]) -> FakeDesktop {
    FakeDesktop {
        monitors: paths
            .iter()
            .enumerate()
            .map(|(i, p)| monitor(p, i as i32 * 1920, i == 0))
            .collect(),
        ..Default::default()
    }
}

fn ws(name: &str, paths: &[&str], auto: bool) -> Workspace {
    let mut text = format!("name = \"{name}\"\nauto_apply = {auto}\n");
    for (i, p) in paths.iter().enumerate() {
        text += &format!("[[monitors]]\nid = \"m{i}\"\ndevice_path = '{p}'\nlayout = {{ kind = \"grid\", columns = 2, rows = 1 }}\n");
    }
    text += "[[rules]]\nexe = \"code.exe\"\nmonitor = \"m0\"\nzone = 1\n";
    Workspace::from_toml(&text).unwrap()
}

fn win(id: u64, exe: &str, frame: Rect) -> FakeWindow {
    FakeWindow::new(id, exe, frame)
}

// ---------- dry run ----------

#[test]
fn plan_moves_nothing_and_matches_apply() {
    let mut d = desk(&[A]);
    d.add(win(1, r"C:\x\Code.exe", Rect::new(10, 10, 500, 500)));
    let p = plan(&ws("w", &[A], false), &d, &DenyList::default()).unwrap();
    assert!(d.moves.is_empty());
    assert_eq!(p.moves.len(), 1);
    let target = p.moves[0].target.clone().unwrap();
    let r = execute(p, &mut d);
    assert_eq!(r.windows[0].outcome, Outcome::Placed { frame: target });
}

// ---------- undo ----------

#[test]
fn undo_puts_windows_back_including_maximised() {
    let mut d = desk(&[A]);
    let start = Rect::new(10, 10, 500, 500);
    d.add(win(1, "code.exe", start));
    d.set_state(WindowId(1), WindowState::Maximized).unwrap();
    let before = d.frame_of(1).unwrap();
    let mut history = History::default();
    let r = apply(&ws("w", &[A], false), &mut d, &DenyList::default()).unwrap();
    assert!(r.all_placed());
    assert_eq!(d.state(WindowId(1)).unwrap(), WindowState::Normal);
    history.push(r.undo);
    let back = history.undo(&mut d, &DenyList::default()).unwrap().unwrap();
    assert!(
        matches!(back[0].outcome, Outcome::Placed { .. }),
        "{back:?}"
    );
    assert_eq!(d.state(WindowId(1)).unwrap(), WindowState::Maximized);
    assert_eq!(d.frame_of(1), Some(before));
    assert!(history
        .undo(&mut d, &DenyList::default())
        .unwrap()
        .is_none());
}

#[test]
fn undo_reports_closed_and_refused_windows() {
    let mut d = desk(&[A]);
    d.add(win(1, "code.exe", Rect::new(10, 10, 500, 500)));
    let r = apply(&ws("w", &[A], false), &mut d, &DenyList::default()).unwrap();
    d.windows.remove(&WindowId(1));
    assert_eq!(r.undo.restore(&mut d)[0].outcome, Outcome::WindowClosed);
}

#[test]
fn history_is_bounded_and_ignores_empty_snapshots() {
    let mut h = History::new(2);
    let snap = |id| Snapshot {
        windows: vec![SavedWindow {
            id: WindowId(id),
            frame: Rect::new(0, 0, 1, 1),
            state: WindowState::Normal,
        }],
    };
    h.push(Snapshot::default());
    assert!(h.is_empty());
    h.push(snap(1));
    h.push(snap(2));
    h.push(snap(3));
    assert_eq!(h.len(), 2);
    let mut d = desk(&[A]);
    // Oldest (1) was dropped: the next undo restores 3 (gone -> closed).
    assert_eq!(
        h.undo(&mut d, &DenyList::default()).unwrap().unwrap()[0].id,
        WindowId(3)
    );
    assert_eq!(
        h.undo(&mut d, &DenyList::default()).unwrap().unwrap()[0].id,
        WindowId(2)
    );
}

// ---------- hung apps ----------

#[test]
fn hung_window_is_skipped_not_moved() {
    let mut d = desk(&[A]);
    let mut w = win(1, "code.exe", Rect::new(10, 10, 500, 500));
    w.window.responding = false;
    d.add(w);
    let r = apply(&ws("w", &[A], false), &mut d, &DenyList::default()).unwrap();
    assert_eq!(
        r.windows[0].outcome,
        Outcome::Skipped(SkipReason::NotResponding)
    );
    assert!(d.moves.is_empty() && r.undo.is_empty());
}

// ---------- capture ----------

#[test]
fn capture_saves_the_current_arrangement_as_a_workspace() {
    let mut d = desk(&[A, B]);
    d.add(win(1, r"C:\x\Code.exe", Rect::new(1000, 0, 1900, 1000))); // right half of A
    d.add(win(2, r"C:\x\Code.exe", Rect::new(0, 0, 900, 1000))); // same app: its own place
    d.add(win(3, r"C:\y\firefox.exe", Rect::new(1920, 0, 2800, 1000))); // left half of B
    d.add(win(
        4,
        r"C:\Program Files (x86)\Steam\steam.exe",
        Rect::new(0, 0, 900, 1000),
    ));
    let mut min = win(5, r"C:\z\notes.exe", Rect::new(0, 0, 900, 1000));
    min.window.state = WindowState::Minimized;
    d.add(min);
    d.add(win(6, "", Rect::new(0, 0, 900, 1000)));

    let grid = |_: &Monitor| Layout::Grid {
        columns: 2,
        rows: 1,
        gap: 0,
    };
    let w = capture(&d, "Saved", &grid, &DenyList::default()).unwrap();
    w.validate().unwrap();
    assert_eq!(w.monitors.len(), 2);
    let rules: Vec<(&str, &str, usize)> = w
        .rules
        .iter()
        .map(|r| (r.exe.as_str(), r.monitor.as_str(), r.zone))
        .collect();
    assert_eq!(
        rules,
        vec![
            (r"C:\x\Code.exe", "m1", 1),
            (r"C:\x\Code.exe", "m1", 0),
            (r"C:\y\firefox.exe", "m2", 0)
        ]
    );
    assert_eq!(Workspace::from_toml(&w.to_toml()).unwrap(), w);

    // Applying the capture snaps the windows into the zones they were in.
    let r = apply(&w, &mut d, &DenyList::default()).unwrap();
    assert!(r.all_placed(), "{r:#?}");
    assert_eq!(d.frame_of(3), Some(Rect::new(1920, 0, 2880, 1040)));
}

// ---------- off-screen rescue ----------

#[test]
fn offscreen_detection() {
    let ms = [monitor(A, 0, true)];
    let at = |f| Window {
        id: WindowId(1),
        exe: "a.exe".into(),
        class: String::new(),
        title: String::new(),
        app_id: None,
        frame: f,
        fullscreen: false,
        elevated: false,
        state: WindowState::Normal,
        responding: true,
    };
    assert!(!is_offscreen(&at(Rect::new(100, 100, 600, 600)), &ms));
    assert!(
        is_offscreen(&at(Rect::new(3000, 100, 3500, 600)), &ms),
        "fully off"
    );
    assert!(
        is_offscreen(&at(Rect::new(100, -580, 600, 20)), &ms),
        "only the bottom is visible"
    );
    assert!(
        is_offscreen(&at(Rect::new(1900, 100, 2400, 600)), &ms),
        "20 px sliver"
    );
    assert!(
        !is_offscreen(&at(Rect::new(1800, 100, 2400, 600)), &ms),
        "120 px of title bar is enough"
    );
    assert!(
        is_offscreen(&at(Rect::new(100, 1050, 600, 1500)), &ms),
        "below the taskbar"
    );
    let mut min = at(Rect::new(-32000, -32000, -31840, -31972));
    min.state = WindowState::Minimized;
    assert!(!is_offscreen(&min, &ms), "minimised windows live at -32000");
    assert!(
        is_offscreen(&at(Rect::new(100, 100, 600, 600)), &[]),
        "no monitors"
    );
}

#[test]
fn rescue_target_centres_and_shrinks() {
    let home = Rect::new(0, 0, 1920, 1040);
    assert_eq!(
        rescue_target(Rect::new(5000, 5000, 5800, 5600), home),
        Rect::new(560, 220, 1360, 820)
    );
    assert_eq!(rescue_target(Rect::new(0, 0, 4000, 3000), home), home);
    assert_eq!(rescue_target(Rect::new(0, 0, 0, 0), home).width(), 1);
}

#[test]
fn rescue_brings_lost_windows_home_and_skips_games() {
    let mut d = desk(&[A]);
    d.add(win(1, "code.exe", Rect::new(4000, 100, 4800, 700)));
    d.add(win(
        2,
        r"D:\SteamLibrary\steamapps\common\G\g.exe",
        Rect::new(4000, 100, 4800, 700),
    ));
    d.add(win(3, "notes.exe", Rect::new(100, 100, 800, 700)));
    let mut refused = win(4, "admin.exe", Rect::new(-3000, 0, -2000, 500));
    refused.refuse = true;
    d.add(refused);
    let r = rescue_offscreen(&mut d, &DenyList::default()).unwrap();
    let get = |id| {
        r.windows
            .iter()
            .find(|w| w.id == WindowId(id))
            .map(|w| w.outcome.clone())
    };
    assert_eq!(
        get(1),
        Some(Outcome::Placed {
            frame: Rect::new(560, 220, 1360, 820)
        })
    );
    assert_eq!(get(2), Some(Outcome::Skipped(SkipReason::DenyList)));
    assert_eq!(get(3), None, "on-screen windows are not touched");
    assert_eq!(get(4), Some(Outcome::Refused));
    assert_eq!(d.frame_of(2), Some(Rect::new(4000, 100, 4800, 700)));
}

// ---------- monitor change -> layout switch ----------

#[test]
fn pick_workspace_prefers_exact_then_most_present() {
    let set = vec![
        ws("Laptop", &[A], true),
        ws("Desk", &[A, B], true),
        ws("Manual", &[A, B, C], false),
        ws("Big", &[A, B, C], true),
    ];
    let name =
        |paths: &[&str]| pick_workspace(&set, &desk(paths).monitors).map(|w| w.name.as_str());
    assert_eq!(name(&[A]), Some("Laptop"));
    assert_eq!(name(&[A, B]), Some("Desk"));
    assert_eq!(
        name(&[A, B, C]),
        Some("Big"),
        "auto_apply = false is never picked"
    );
    assert_eq!(
        name(&[B, C]),
        Some("Big"),
        "two of three present beats one of two"
    );
    assert_eq!(name(&["other"]), None);
    assert_eq!(name(&[]), None);
}

#[test]
fn topology_watcher_debounces_dock_flapping() {
    let one = desk(&[A]).monitors;
    let two = desk(&[A, B]).monitors;
    let mut w = TopologyWatcher::new(&one, 1500);
    assert!(!w.observe(&one, 0), "start-up is not a change");
    assert!(!w.observe(&two, 100));
    assert_eq!(w.next_check_ms(), Some(1600));
    assert!(!w.observe(&one, 300), "flapped back: change cancelled");
    assert_eq!(w.next_check_ms(), None);
    assert!(!w.observe(&two, 400));
    assert!(!w.observe(&two, 1800));
    assert!(w.observe(&two, 1900), "stable for 1.5 s");
    assert!(!w.observe(&two, 5000), "reported once");
    // Order and case of device paths do not matter.
    let mut swapped = two.clone();
    swapped.reverse();
    swapped[0].device_path = swapped[0].device_path.to_uppercase();
    assert!(!w.observe(&swapped, 6000));
}

// ---------- projects ----------

struct Term(Vec<String>, bool);
impl TerminalSessions for Term {
    fn launch(&mut self, s: &str) -> Result<String, String> {
        self.0.push(s.into());
        if self.1 {
            Ok(format!("launched {s}"))
        } else {
            Err("wt.exe not found".into())
        }
    }
}
struct Audio(Vec<String>);
impl AudioPresets for Audio {
    fn apply_preset(&mut self, p: &str) -> Result<String, String> {
        self.0.push(p.into());
        Ok(format!("preset {p}"))
    }
}

fn project(t: Option<&str>, a: Option<&str>) -> Project {
    Project {
        name: "LyfeOS".into(),
        workspace: "w".into(),
        terminal_session: t.map(Into::into),
        audio_preset: a.map(Into::into),
        ..Project::for_setup("w")
    }
}

#[test]
fn project_runs_every_step_and_reports_each() {
    let all = vec![ws("w", &[A], false)];
    let mut d = desk(&[A]);
    d.add(win(1, "code.exe", Rect::new(10, 10, 500, 500)));
    let (mut t, mut a) = (Term(vec![], false), Audio(vec![]));
    let p = project(Some("lyfeos-dev"), Some("focus"));

    let (plan, steps) = p.preview(&all, &d, &DenyList::default()).unwrap();
    assert_eq!(plan.moves.len(), 1);
    assert_eq!(steps.len(), 3);
    assert!(
        d.moves.is_empty() && t.0.is_empty() && a.0.is_empty(),
        "preview has no side effects"
    );

    let r = p.activate(
        &all,
        &mut d,
        &DenyList::default(),
        Integrations {
            terminal: Some(&mut t),
            audio: Some(&mut a),
            folders: None,
            agent: None,
        },
    );
    assert!(r.layout.unwrap().all_placed());
    assert_eq!(r.terminal, StepResult::Failed("wt.exe not found".into()));
    assert_eq!(
        r.audio,
        StepResult::Done("preset focus".into()),
        "a failed terminal does not stop audio"
    );
    assert_eq!(
        (t.0, a.0),
        (vec!["lyfeos-dev".to_string()], vec!["focus".to_string()])
    );
}

#[test]
fn project_without_adapters_or_steps() {
    let all = vec![ws("w", &[A], false)];
    let mut d = desk(&[A]);
    let r = project(Some("x"), None).activate(
        &all,
        &mut d,
        &DenyList::default(),
        Integrations::default(),
    );
    assert_eq!(r.terminal, StepResult::NotConnected);
    assert_eq!(r.audio, StepResult::NotUsed);

    let mut bad = project(None, None);
    bad.workspace = "missing".into();
    let r = bad.activate(&all, &mut d, &DenyList::default(), Integrations::default());
    assert!(r.layout.unwrap_err().contains("missing"));
    assert!(validate_projects(&[bad], &all).is_err());
    assert!(
        validate_projects(&[project(None, None), project(None, None)], &all)
            .unwrap_err()
            .contains("two projects")
    );
    assert!(validate_projects(&[project(None, None)], &all).is_ok());
}

#[test]
fn project_preview_says_when_a_game_blocks_the_layout() {
    let all = vec![ws("w", &[A], false)];
    let mut d = desk(&[A]);
    d.exclusive_fullscreen = true;
    let (_, steps) = project(None, None)
        .preview(&all, &d, &DenyList::default())
        .unwrap();
    assert!(steps[0].contains("Paused for game"), "{steps:?}");
}

// ---------- workspace sets ----------

#[test]
fn workspace_set_rejects_duplicate_names_and_hotkeys() {
    let mut a = ws("One", &[A], false);
    let mut b = ws("Two", &[A], false);
    a.hotkey = Some("Ctrl+Alt+1".into());
    b.hotkey = Some("alt + ctrl + 1".into());
    let e = Workspace::validate_set(&[a.clone(), b.clone()])
        .unwrap_err()
        .to_string();
    assert!(e.contains("both use hotkey"), "{e}");
    b.hotkey = Some("Ctrl+Alt+2".into());
    Workspace::validate_set(&[a.clone(), b]).unwrap();
    let e = Workspace::validate_set(&[a.clone(), ws("one", &[A], false)])
        .unwrap_err()
        .to_string();
    assert!(e.contains("two workspaces"), "{e}");
}
