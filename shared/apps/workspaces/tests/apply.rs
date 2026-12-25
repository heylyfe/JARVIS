use workspaces_core::*;

const LEFT: &str = r"\\?\DISPLAY#DEL1234#5&1&UID1#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
const RIGHT: &str = r"\\?\DISPLAY#AOC5678#5&2&UID2#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";

fn monitor(path: &str, left: i32, w: i32, h: i32, dpi: u32, primary: bool) -> Monitor {
    let bounds = Rect::new(left, 0, left + w, h);
    // 48 px taskbar at the bottom.
    Monitor {
        device_path: path.into(),
        bounds,
        work_area: Rect::new(left, 0, left + w, h - 48),
        dpi,
        primary,
    }
}

/// Left: 1920x1080 at 100 %. Right: 2560x1440 at 150 %, to the right.
fn desk() -> FakeDesktop {
    FakeDesktop {
        monitors: vec![
            monitor(LEFT, 0, 1920, 1080, 96, true),
            monitor(RIGHT, 1920, 2560, 1440, 144, false),
        ],
        ..Default::default()
    }
}

fn workspace() -> Workspace {
    Workspace::from_toml(&format!(
        r#"
name = "Coding"
hotkey = "Ctrl+Alt+1"

[[monitors]]
id = "left"
device_path = '{LEFT}'
last_work_area = {{ left = 0, top = 0, right = 1920, bottom = 1032 }}
layout = {{ kind = "grid", columns = 2, rows = 1, gap = 8 }}

[[monitors]]
id = "right"
device_path = '{RIGHT}'
last_work_area = {{ left = 1920, top = 0, right = 4480, bottom = 1392 }}
layout = {{ kind = "custom", gap = 8, zones = [
  {{ left = 0.0, top = 0.0, right = 0.66, bottom = 1.0 }},
  {{ left = 0.66, top = 0.0, right = 1.0, bottom = 1.0 }},
] }}

[[rules]]
exe = 'C:\Program Files\Microsoft VS Code\Code.exe'
monitor = "right"
zone = 0

[[rules]]
exe = "firefox.exe"
title = "*docs*"
monitor = "right"
zone = 1

[[rules]]
exe = "WindowsTerminal.exe"
class = "CASCADIA_HOSTING_WINDOW_CLASS"
monitor = "left"
zone = 1
"#
    ))
    .unwrap()
}

fn win(id: u64, exe: &str) -> FakeWindow {
    FakeWindow::new(id, exe, Rect::new(100, 100, 900, 700))
}

fn outcome(r: &ApplyReport, id: u64) -> &Outcome {
    &r.windows
        .iter()
        .find(|w| w.id == WindowId(id))
        .unwrap()
        .outcome
}

fn run(d: &mut FakeDesktop) -> ApplyReport {
    apply(&workspace(), d, &DenyList::default()).unwrap()
}

#[test]
fn places_matching_windows_and_ignores_the_rest() {
    let mut d = desk();
    d.add(win(1, r"C:\Program Files\Microsoft VS Code\Code.exe"));
    let mut ff = win(2, r"C:\Program Files\Mozilla Firefox\firefox.exe");
    ff.window.title = "Rust docs - Mozilla Firefox".into();
    d.add(ff);
    let mut other_ff = win(3, r"C:\Program Files\Mozilla Firefox\firefox.exe");
    other_ff.window.title = "Mail".into();
    d.add(other_ff);
    let mut term = win(
        4,
        r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal\WindowsTerminal.exe",
    );
    term.window.class = "cascadia_hosting_window_class".into();
    d.add(term);

    let r = run(&mut d);
    assert!(r.all_placed(), "{r:#?}");
    assert!(r.remaps.is_empty() && !r.topology_changed);
    assert_eq!(
        r.windows.len(),
        3,
        "window 3 matches no rule and is not reported"
    );
    assert_eq!(
        d.frame_of(3),
        Some(Rect::new(100, 100, 900, 700)),
        "unmatched window untouched"
    );

    // Right monitor is 150 %: gap 8 -> 12 px, half-gap margins of 6.
    let x = 1920 + (0.66f64 * 2560.0).round() as i32;
    assert_eq!(d.frame_of(1), Some(Rect::new(1926, 6, x - 6, 1392 - 6)));
    assert_eq!(d.frame_of(2), Some(Rect::new(x + 6, 6, 4480 - 6, 1392 - 6)));
    // Left monitor is 100 %: gap 8, margins 4.
    assert_eq!(d.frame_of(4), Some(Rect::new(964, 4, 1916, 1032 - 4)));
}

#[test]
fn window_closing_mid_apply_is_reported_not_fatal() {
    let mut d = desk();
    let mut code = win(1, "c:/program files/microsoft vs code/code.exe");
    code.close_on_move = true;
    d.add(code);
    let r = run(&mut d);
    assert_eq!(outcome(&r, 1), &Outcome::WindowClosed);
    assert!(!r.all_placed());
}

#[test]
fn minimum_size_is_reported_as_elsewhere_with_the_real_rectangle() {
    let mut d = desk();
    let mut code = win(1, r"C:\Program Files\Microsoft VS Code\Code.exe");
    code.min_size = Some((2000, 400));
    d.add(code);
    let r = run(&mut d);
    match outcome(&r, 1) {
        Outcome::Elsewhere { wanted, actual } => {
            assert_eq!(actual.width(), 2000);
            assert_ne!(wanted, actual);
            assert_eq!(Some(*actual), d.frame_of(1));
        }
        o => panic!("expected Elsewhere, got {o:?}"),
    }
}

#[test]
fn dpi_rescale_after_first_move_is_retried_once() {
    let mut d = desk();
    let mut code = win(1, r"C:\Program Files\Microsoft VS Code\Code.exe");
    code.first_move_offset = Some((37, -11));
    d.add(code);
    let r = run(&mut d);
    assert!(matches!(outcome(&r, 1), Outcome::Placed { .. }), "{r:#?}");
    assert_eq!(d.moves.len(), 2);
}

#[test]
fn refused_elevated_denied_and_fullscreen_windows() {
    let mut d = desk();
    let mut refused = win(1, r"C:\Program Files\Microsoft VS Code\Code.exe");
    refused.refuse = true;
    d.add(refused);
    let mut elevated = win(2, r"C:\Program Files\Mozilla Firefox\firefox.exe");
    elevated.window.title = "docs".into();
    elevated.window.elevated = true;
    d.add(elevated);
    let mut full = win(3, r"C:\x\WindowsTerminal.exe");
    full.window.class = "CASCADIA_HOSTING_WINDOW_CLASS".into();
    full.window.fullscreen = true;
    d.add(full);

    let r = run(&mut d);
    assert_eq!(outcome(&r, 1), &Outcome::Refused);
    assert_eq!(outcome(&r, 2), &Outcome::Skipped(SkipReason::Elevated));
    assert_eq!(outcome(&r, 3), &Outcome::Skipped(SkipReason::Fullscreen));
    assert!(d.moves.is_empty(), "nothing moved");
}

#[test]
fn deny_list_beats_a_matching_rule() {
    let mut ws = workspace();
    ws.rules.push(Rule {
        exe: "steam.exe".into(),
        class: None,
        title: None,
        last_title: None,
        app_id: None,
        monitor: "left".into(),
        zone: 0,
    });
    ws.rules.push(Rule {
        exe: "game.exe".into(),
        class: None,
        title: None,
        last_title: None,
        app_id: None,
        monitor: "left".into(),
        zone: 0,
    });
    let mut d = desk();
    d.add(win(1, r"C:\Program Files (x86)\Steam\steam.exe"));
    d.add(win(
        2,
        r"D:\SteamLibrary\steamapps\common\Some Game\game.exe",
    ));
    let r = apply(&ws, &mut d, &DenyList::default()).unwrap();
    assert_eq!(outcome(&r, 1), &Outcome::Skipped(SkipReason::DenyList));
    assert_eq!(outcome(&r, 2), &Outcome::Skipped(SkipReason::DenyList));
    assert!(d.moves.is_empty());
}

#[test]
fn exclusive_fullscreen_game_blocks_everything() {
    let mut d = desk();
    d.exclusive_fullscreen = true;
    d.add(win(1, r"C:\Program Files\Microsoft VS Code\Code.exe"));
    let r = run(&mut d);
    assert!(
        r.paused == Some(PauseReason::ExclusiveFullscreen)
            && r.windows.is_empty()
            && !r.all_placed()
    );
    assert!(d.moves.is_empty());
}

#[test]
fn missing_monitor_maps_to_closest_and_restores_when_back() {
    let mut d = desk();
    let right = d.monitors.pop().unwrap();
    d.add(win(1, r"C:\Program Files\Microsoft VS Code\Code.exe"));
    let r = run(&mut d);
    assert_eq!(
        r.remaps,
        vec![Remap {
            slot: "right".into(),
            wanted: RIGHT.into(),
            used: LEFT.into()
        }]
    );
    let f = d.frame_of(1).unwrap();
    assert!(
        d.monitors[0].work_area.contains(&f),
        "zone used the stand-in monitor"
    );

    d.monitors.push(right);
    let r = run(&mut d);
    assert!(r.remaps.is_empty() && r.all_placed());
    assert!(
        d.frame_of(1).unwrap().left >= 1920,
        "back on the right monitor"
    );
}

#[test]
fn monitor_unplugged_mid_apply_is_flagged() {
    let mut d = desk();
    d.unplug_after = Some((1, RIGHT.into()));
    d.add(win(1, r"C:\Program Files\Microsoft VS Code\Code.exe"));
    let mut ff = win(2, r"C:\Program Files\Mozilla Firefox\firefox.exe");
    ff.window.title = "docs".into();
    d.add(ff);
    let r = run(&mut d);
    assert!(r.topology_changed);
    // Window 1 was pulled back onto the left monitor after the unplug;
    // window 2's zone no longer exists. Neither may claim success.
    assert!(!matches!(outcome(&r, 2), Outcome::Placed { .. }), "{r:#?}");
    assert!(!r.all_placed());
}

#[test]
fn no_monitors_is_an_error() {
    let mut d = FakeDesktop::default();
    assert!(apply(&workspace(), &mut d, &DenyList::default()).is_err());
}

#[test]
fn toml_round_trips_and_bad_files_name_the_problem() {
    let ws = workspace();
    assert_eq!(Workspace::from_toml(&ws.to_toml()).unwrap(), ws);

    let err = |text: &str| Workspace::from_toml(text).unwrap_err().to_string();
    let base = "name = \"x\"\n[[monitors]]\nid = \"a\"\ndevice_path = \"p\"\nlayout = { kind = \"grid\", columns = 2, rows = 1 }\n";
    assert!(err(&format!(
        "{base}[[rules]]\nexe = \"a.exe\"\nmonitor = \"b\"\nzone = 0\n"
    ))
    .contains("monitor \"b\""));
    assert!(err(&format!(
        "{base}[[rules]]\nexe = \"a.exe\"\nmonitor = \"a\"\nzone = 2\n"
    ))
    .contains("zone 2"));
    assert!(err(&format!("hotkey = \"Q\"\n{base}")).contains("hotkey"));
    assert!(err(&format!("{base}[[monitors]]\nid = \"a\"\ndevice_path = \"q\"\nlayout = {{ kind = \"grid\", columns = 1, rows = 1 }}\n")).contains("twice"));
    assert!(err("name = \"x\"\nmonitors = []\n").contains("no monitors"));
    assert!(err(&base.replace("columns = 2", "columns = 0")).contains("grid 0x1"));
    assert!(err(&format!("{base}typo = 1\n")).contains("TOML"));
}

#[test]
fn shipped_sample_is_valid() {
    Workspace::from_toml(include_str!("../examples/sample.toml")).unwrap();
}
