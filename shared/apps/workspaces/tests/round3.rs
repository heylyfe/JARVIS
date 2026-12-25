use workspaces_core::*;

const A: &str = "mon-a";
const B: &str = "mon-b";

fn monitor(path: &str, left: i32, primary: bool) -> Monitor {
    Monitor {
        device_path: path.into(),
        bounds: Rect::new(left, 0, left + 1920, 1080),
        work_area: Rect::new(left, 0, left + 1920, 1040),
        dpi: 96,
        primary,
    }
}

fn desk() -> FakeDesktop {
    FakeDesktop {
        monitors: vec![monitor(A, 0, true), monitor(B, 1920, false)],
        ..Default::default()
    }
}

/// A: three columns. B: 2x2 grid. No gaps, so zone maths is easy to read.
fn ws() -> Workspace {
    Workspace::from_toml(&format!(
        r#"
name = "Dev"
[[monitors]]
id = "a"
device_path = "{A}"
layout = {{ kind = "custom", zones = [
  {{ left = 0.0, top = 0.0, right = 0.25, bottom = 1.0 }},
  {{ left = 0.25, top = 0.0, right = 0.75, bottom = 1.0 }},
  {{ left = 0.75, top = 0.0, right = 1.0, bottom = 1.0 }},
] }}
[[monitors]]
id = "b"
device_path = "{B}"
layout = {{ kind = "grid", columns = 2, rows = 2 }}
[[rules]]
exe = "code.exe"
monitor = "a"
zone = 1
"#
    ))
    .unwrap()
}

fn fullscreen(id: u64, exe: &str) -> FakeWindow {
    let mut w = FakeWindow::new(id, exe, Rect::new(0, 0, 1920, 1080));
    w.window.fullscreen = true;
    w
}

const GAME: &str = r"D:\SteamLibrary\steamapps\common\Game\game.exe";
const DENY: fn() -> DenyList = DenyList::default;

// ---------- game-safe mode ----------

#[test]
fn game_pause_reasons_and_labels() {
    let mut d = desk();
    assert_eq!(game_pause(&d, &DENY()).unwrap(), None);

    d.add(fullscreen(1, r"C:\x\vlc.exe"));
    assert_eq!(
        game_pause(&d, &DENY()).unwrap(),
        None,
        "a fullscreen video in the background is fine"
    );
    d.foreground = Some(WindowId(1));
    let p = game_pause(&d, &DENY()).unwrap().unwrap();
    assert_eq!(p.label(), "Paused: vlc.exe is fullscreen");

    let mut d = desk();
    d.add(fullscreen(2, GAME));
    let p = game_pause(&d, &DENY()).unwrap().unwrap();
    assert_eq!(p, PauseReason::GameFullscreen { exe: GAME.into() });
    assert_eq!(p.label(), "Paused for game: game.exe");

    let mut min = fullscreen(3, GAME);
    min.window.state = WindowState::Minimized;
    let mut d = desk();
    d.add(min);
    assert_eq!(
        game_pause(&d, &DENY()).unwrap(),
        None,
        "a minimised game does not pause"
    );

    d.exclusive_fullscreen = true;
    assert_eq!(
        game_pause(&d, &DENY()).unwrap(),
        Some(PauseReason::ExclusiveFullscreen)
    );
}

#[test]
fn every_action_stops_while_a_game_is_fullscreen() {
    let mut d = desk();
    d.add(fullscreen(9, GAME));
    d.add(FakeWindow::new(
        1,
        "code.exe",
        Rect::new(5000, 0, 5500, 500),
    ));
    d.foreground = Some(WindowId(1));
    let paused = Some(PauseReason::GameFullscreen { exe: GAME.into() });

    assert_eq!(apply(&ws(), &mut d, &DENY()).unwrap().paused, paused);
    assert_eq!(rescue_offscreen(&mut d, &DENY()).unwrap().paused, paused);
    assert_eq!(
        snap_focused(&ws(), &mut d, &DENY(), Direction::Left)
            .unwrap()
            .paused,
        paused
    );
    let mut h = History::default();
    h.push(Snapshot {
        windows: vec![SavedWindow {
            id: WindowId(1),
            frame: Rect::new(0, 0, 9, 9),
            state: WindowState::Normal,
        }],
    });
    assert_eq!(
        h.undo(&mut d, &DENY()).unwrap_err(),
        paused.clone().unwrap()
    );
    assert_eq!(h.len(), 1, "the undo waits for later");
    let mut opened = Folders(vec![]);
    let p = Project {
        name: "p".into(),
        workspace: "Dev".into(),
        terminal_session: None,
        audio_preset: None,
        folders: vec!["C:\\src".into()],
        ..Project::for_setup("")
    };
    let r = p.activate(
        &[ws()],
        &mut d,
        &DENY(),
        Integrations {
            folders: Some(&mut opened),
            agent: None,
            ..Default::default()
        },
    );
    assert_eq!(r.paused, paused);
    assert!(opened.0.is_empty(), "no folder opened over the game");
    assert!(d.moves.is_empty(), "nothing moved");
}

// ---------- smart zones ----------

#[test]
fn window_kinds() {
    assert_eq!(
        WindowKind::of(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
        WindowKind::Browser
    );
    assert_eq!(WindowKind::of("WindowsTerminal.EXE"), WindowKind::Terminal);
    assert_eq!(WindowKind::of("C:/x/Code.exe"), WindowKind::Editor);
    assert_eq!(WindowKind::of("Discord.exe"), WindowKind::Side);
    assert_eq!(WindowKind::of("notes.exe"), WindowKind::Other);
    assert_eq!(WindowKind::of(""), WindowKind::Other);
}

fn zones() -> Vec<Vec<Rect>> {
    let mut d = desk();
    d.add(FakeWindow::new(1, "x.exe", Rect::new(0, 0, 1, 1)));
    let p = plan(&ws(), &d, &DENY()).unwrap();
    let _ = p;
    vec![
        vec![
            Rect::new(0, 0, 480, 1040),
            Rect::new(480, 0, 1440, 1040),
            Rect::new(1440, 0, 1920, 1040),
        ],
        vec![
            Rect::new(1920, 0, 2880, 520),
            Rect::new(2880, 0, 3840, 520),
            Rect::new(1920, 520, 2880, 1040),
            Rect::new(2880, 520, 3840, 1040),
        ],
    ]
}

#[test]
fn smart_zone_respects_direction_kind_and_monitor_order() {
    let z = zones();
    let left = z[0][0];
    // From the narrow left column going right: the next zone on this
    // monitor, even for a browser (closest monitor first).
    assert_eq!(
        smart_zone(&z, &left, WindowKind::Browser, Direction::Right),
        Some(z[0][1])
    );
    // From the right column of A going right: monitor B. Both B zones in
    // the left column tie on direction; "Other" takes the nearest centre.
    let right = z[0][2];
    assert_eq!(
        smart_zone(&z, &right, WindowKind::Other, Direction::Right),
        Some(z[1][0])
    );
    // Edge of the last monitor.
    assert_eq!(
        smart_zone(&z, &z[1][1], WindowKind::Other, Direction::Right),
        None
    );
    assert_eq!(
        smart_zone(&z, &left, WindowKind::Other, Direction::Left),
        None
    );
    // Down from B's top-left goes to B's bottom-left.
    assert_eq!(
        smart_zone(&z, &z[1][0], WindowKind::Other, Direction::Down),
        Some(z[1][2])
    );
    // A loose window in A's right column, moving left: both zones to its
    // left are candidates; a browser takes the wider one, chat the smaller.
    let between = Rect::new(1500, 100, 1900, 900);
    assert_eq!(
        smart_zone(&z, &between, WindowKind::Browser, Direction::Left),
        Some(z[0][1])
    );
    assert_eq!(
        smart_zone(&z, &between, WindowKind::Side, Direction::Left),
        Some(z[0][0])
    );
    // A terminal prefers the tall narrow column over the wide middle.
    assert_eq!(
        smart_zone(&z, &between, WindowKind::Terminal, Direction::Left),
        Some(z[0][0])
    );
    assert_eq!(
        smart_zone(&[], &left, WindowKind::Other, Direction::Up),
        None
    );
}

#[test]
fn snap_focused_moves_verifies_and_can_be_undone() {
    let mut d = desk();
    let start = Rect::new(100, 100, 400, 400);
    d.add(FakeWindow::new(1, "WindowsTerminal.exe", start));
    d.foreground = Some(WindowId(1));
    let r = snap_focused(&ws(), &mut d, &DENY(), Direction::Right).unwrap();
    assert!(r.all_placed() && r.windows.len() == 1, "{r:#?}");
    // From x=100..400 going right on A, zones ahead are the middle and
    // right columns; a terminal takes the tall narrow right one.
    assert_eq!(d.frame_of(1), Some(Rect::new(1440, 0, 1920, 1040)));
    r.undo.restore(&mut d);
    assert_eq!(d.frame_of(1), Some(start));

    // Nothing focused, or an elevated window: no move.
    d.foreground = None;
    assert!(snap_focused(&ws(), &mut d, &DENY(), Direction::Right)
        .unwrap()
        .windows
        .is_empty());
    d.windows.get_mut(&WindowId(1)).unwrap().window.elevated = true;
    d.foreground = Some(WindowId(1));
    let r = snap_focused(&ws(), &mut d, &DENY(), Direction::Right).unwrap();
    assert_eq!(r.windows[0].outcome, Outcome::Skipped(SkipReason::Elevated));
    assert_eq!(d.frame_of(1), Some(start));
}

// ---------- headless / virtual screens ----------

#[test]
fn mirror_previews_without_touching_the_real_desktop() {
    let mut real = desk();
    real.add(FakeWindow::new(1, "code.exe", Rect::new(10, 10, 300, 300)));
    let mut copy = HeadlessDesktop::mirror(&real).unwrap();
    let r = apply(&ws(), &mut copy, &DENY()).unwrap();
    assert!(r.all_placed());
    assert_eq!(
        real.frame_of(1),
        Some(Rect::new(10, 10, 300, 300)),
        "real desktop untouched"
    );
    assert!(real.moves.is_empty());
    assert_eq!(copy.frame_of(1), Some(Rect::new(480, 0, 1440, 1040)));
}

#[test]
fn plan_for_a_virtual_screen_that_is_not_connected() {
    // Plan the "Dev" workspace as if only a 4K screen at 150 % existed.
    let mut d = HeadlessDesktop {
        monitors: vec![Monitor {
            primary: true,
            ..Monitor::virtual_screen("4k", 0, 3840, 2160, 144)
        }],
        ..Default::default()
    };
    d.add(FakeWindow::new(1, "code.exe", Rect::new(0, 0, 10, 10)));
    let p = plan(&ws(), &d, &DENY()).unwrap();
    assert_eq!(p.remaps.len(), 2, "both slots land on the virtual screen");
    assert!(p.remaps.iter().all(|r| r.used == "virtual:4k"));
    assert_eq!(p.moves[0].target, Ok(Rect::new(960, 0, 2880, 2160)));
}

// ---------- animation model ----------

#[test]
fn easing_matches_the_design_token_curve() {
    assert_eq!(ease_standard(0.0), 0.0);
    assert!((ease_standard(1.0) - 1.0).abs() < 1e-9);
    let mut last = 0.0;
    for i in 1..=100 {
        let v = ease_standard(f64::from(i) / 100.0);
        assert!(v >= last && v <= 1.0 + 1e-9, "monotonic");
        last = v;
    }
    assert!(
        ease_standard(0.5) > 0.8,
        "decelerating: most of the motion early"
    );
}

#[test]
fn preview_frames_follow_the_motion_tokens() {
    let zs = [Rect::new(0, 0, 960, 1040), Rect::new(960, 0, 1920, 1040)];
    let moves = [(
        WindowId(1),
        Rect::new(100, 100, 500, 500),
        Rect::new(960, 0, 1920, 1040),
    )];
    let frames = layout_preview(&zs, &moves, &MotionSpec::default());
    let times: Vec<u32> = frames.iter().map(|f| f.t_ms).collect();
    assert_eq!(
        times,
        vec![0, 50, 100, 150, 200],
        "200 ms at no more than 24 fps"
    );
    assert!(times.windows(2).all(|w| w[1] - w[0] >= 1000 / 24));
    // Start: doors closed, window where it is. End: open, window in zone.
    assert!(frames[0].zones.iter().all(|z| z.width() == 0));
    assert_eq!(frames[0].windows[0].1, moves[0].1);
    let last = frames.last().unwrap();
    assert_eq!(last.zones, zs.to_vec());
    assert_eq!(last.windows[0].1, moves[0].2);
    // Doors only open, the second never ahead of the first, and stay inside their zone.
    for pair in frames.windows(2) {
        for i in 0..zs.len() {
            assert!(pair[1].zones[i].width() >= pair[0].zones[i].width());
        }
    }
    for f in &frames {
        assert!(f.zones[1].width() <= f.zones[0].width());
        for (z, full) in f.zones.iter().zip(&zs) {
            assert!(z.left == full.left && z.right <= full.right && z.top == full.top);
        }
    }
}

#[test]
fn reduced_motion_is_one_final_frame() {
    let zs = [Rect::new(0, 0, 10, 10)];
    let moves = [(
        WindowId(1),
        Rect::new(50, 50, 60, 60),
        Rect::new(0, 0, 10, 10),
    )];
    let f = layout_preview(
        &zs,
        &moves,
        &MotionSpec {
            reduced_motion: true,
            ..Default::default()
        },
    );
    assert_eq!(
        f,
        vec![PreviewFrame {
            t_ms: 0,
            zones: zs.to_vec(),
            windows: vec![(WindowId(1), zs[0])]
        }]
    );
    // Many zones still all open within the duration.
    let many: Vec<Rect> = (0..40)
        .map(|i| Rect::new(i * 10, 0, i * 10 + 10, 10))
        .collect();
    let f = layout_preview(&many, &[], &MotionSpec::default());
    assert_eq!(f.last().unwrap().zones, many);
    assert!(
        f[f.len() - 2].zones.last().unwrap().width() > 0,
        "the last door has started before the end"
    );
}

#[test]
fn plan_motion_reads_current_frames() {
    let mut d = desk();
    d.add(FakeWindow::new(1, "code.exe", Rect::new(10, 10, 300, 300)));
    let p = plan(&ws(), &d, &DENY()).unwrap();
    assert_eq!(
        plan_motion(&p, &d),
        vec![(
            WindowId(1),
            Rect::new(10, 10, 300, 300),
            Rect::new(480, 0, 1440, 1040)
        )]
    );
}

// ---------- context switch ----------

struct Folders(Vec<String>);
impl FolderOpener for Folders {
    fn open(&mut self, f: &str) -> Result<String, String> {
        if f.contains("missing") {
            return Err(format!("{f} does not exist"));
        }
        self.0.push(f.into());
        Ok(format!("opened {f}"))
    }
}

#[test]
fn context_switch_opens_folders_and_reports_each() {
    let mut d = desk();
    d.add(FakeWindow::new(1, "code.exe", Rect::new(10, 10, 300, 300)));
    let p = Project {
        name: "LyfeOS".into(),
        workspace: "dev".into(),
        terminal_session: Some("lyfeos".into()),
        audio_preset: None,
        folders: vec![r"D:\LyfeOS".into(), r"D:\missing".into()],
        ..Project::for_setup("")
    };
    let (_, steps) = p.preview(&[ws()], &d, &DENY()).unwrap();
    assert_eq!(steps.len(), 4, "{steps:?}");
    let mut f = Folders(vec![]);
    let r = p.activate(
        &[ws()],
        &mut d,
        &DENY(),
        Integrations {
            folders: Some(&mut f),
            agent: None,
            ..Default::default()
        },
    );
    assert!(r.paused.is_none() && r.layout.as_ref().unwrap().all_placed());
    assert_eq!(r.terminal, StepResult::NotConnected);
    assert_eq!(r.folders[0].1, StepResult::Done(r"opened D:\LyfeOS".into()));
    assert_eq!(
        r.folders[1].1,
        StepResult::Failed(r"D:\missing does not exist".into())
    );
    assert_eq!(r.audio, StepResult::NotUsed);
    // The layout part of the switch can be undone.
    r.layout.unwrap().undo.restore(&mut d);
    assert_eq!(d.frame_of(1), Some(Rect::new(10, 10, 300, 300)));
    // Empty folder entries are rejected up front.
    let mut bad = p.clone();
    bad.folders.push(" ".into());
    assert!(validate_projects(&[bad], &[ws()])
        .unwrap_err()
        .contains("empty folder"));
}

#[test]
fn project_toml_round_trip() {
    let text = "name = \"LyfeOS\"\nworkspace = \"Dev\"\nterminal_session = \"lyfeos\"\naudio_preset = \"focus\"\nfolders = ['D:\\LyfeOS']\n";
    let p: Project = toml::from_str(text).unwrap();
    assert_eq!(p.folders, vec![r"D:\LyfeOS".to_string()]);
    assert!(toml::from_str::<Project>("name = \"x\"\nworkspace = \"y\"\ntypo = 1\n").is_err());
}
