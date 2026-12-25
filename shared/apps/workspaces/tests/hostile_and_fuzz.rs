use std::time::Instant;
use workspaces_core::*;

// ---------- hostile config ----------

fn base(extra_monitor: &str) -> String {
    format!("name = \"x\"\n[[monitors]]\nid = \"a\"\ndevice_path = \"p\"\n{extra_monitor}")
}

fn err(text: &str) -> String {
    Workspace::from_toml(text).expect_err(text).to_string()
}

#[test]
fn hostile_configs_are_rejected_with_a_reason() {
    let grid = "layout = { kind = \"grid\", columns = 2, rows = 1 }\n";
    let cases = [
        // NaN and infinity are valid TOML floats.
        base("layout = { kind = \"custom\", zones = [{ left = nan, top = 0.0, right = 1.0, bottom = 1.0 }] }\n"),
        base("layout = { kind = \"custom\", zones = [{ left = 0.0, top = 0.0, right = inf, bottom = 1.0 }] }\n"),
        base("layout = { kind = \"custom\", zones = [{ left = -0.5, top = 0.0, right = 0.5, bottom = 1.0 }] }\n"),
        base("layout = { kind = \"grid\", columns = 4294967296, rows = 1 }\n"),
        base("layout = { kind = \"grid\", columns = 2, rows = 1, gap = -1 }\n"),
        base("layout = { kind = \"grid\", columns = 2, rows = 1, gap = 100000 }\n"),
        base("layout = { kind = \"spiral\" }\n"),
        base(&format!("{grid}[[rules]]\nexe = \"a.exe\"\nmonitor = \"a\"\nzone = 18446744073709551615\n")),
        base(&format!("{grid}[[rules]]\nexe = \"a.exe\"\nmonitor = \"a\"\nzone = -1\n")),
        base(&format!("{grid}[[rules]]\nexe = \"   \"\nmonitor = \"a\"\nzone = 0\n")),
        base(&format!("{grid}[[monitors]]\nid = \"b\"\ndevice_path = \"P\"\n{grid}")),
        "name = \"x\"\n[[monitors]]\nid = \"a\"\ndevice_path = \"\"\nlayout = { kind = \"grid\", columns = 1, rows = 1 }\n".into(),
        format!("hotkey = \"Ctrl+Alt+Delete\"\n{}", base(grid)),
        format!("hotkey = 5\n{}", base(grid)),
        "name = \"   \"\n".into(),
        "\u{0}\u{1}garbage".into(),
        String::new(),
    ];
    for c in &cases {
        let e = err(c);
        assert!(!e.is_empty());
    }
}

#[test]
fn unicode_and_long_strings_are_fine() {
    let title = "*".repeat(5000) + "ß日本語" + &"*?".repeat(2000);
    let text = format!(
        "name = \"仕事 🗂\"\n[[monitors]]\nid = \"左\"\ndevice_path = \"{}\"\nlayout = {{ kind = \"grid\", columns = 1, rows = 1 }}\n[[rules]]\nexe = 'C:\\ユーザー\\アプリ.exe'\ntitle = \"{title}\"\nmonitor = \"左\"\nzone = 0\n",
        "x".repeat(100_000)
    );
    let ws = Workspace::from_toml(&text).unwrap();
    let w = Window {
        id: WindowId(1),
        exe: r"c:\ユーザー\アプリ.EXE".into(),
        class: String::new(),
        title: "a".repeat(50_000) + "ß日本語" + &"b".repeat(4000),
        app_id: None,
        frame: Rect::new(0, 0, 10, 10),
        fullscreen: false,
        elevated: false,
        state: WindowState::Normal,
        responding: true,
    };
    let t = Instant::now();
    // Matching is case-insensitive for ASCII and lower-cases the rest.
    assert_eq!(ws.assign(std::slice::from_ref(&w))[0], Some(0));
    assert!(
        t.elapsed().as_secs() < 5,
        "wildcard matching must stay polynomial"
    );
}

#[test]
fn ten_thousand_rules_parse_and_match_quickly() {
    let mut text = base("layout = { kind = \"grid\", columns = 16, rows = 16 }\n");
    for i in 0..10_000 {
        text += &format!(
            "[[rules]]\nexe = \"app{i}.exe\"\ntitle = \"*{i}*\"\nmonitor = \"a\"\nzone = {}\n",
            i % 256
        );
    }
    let t = Instant::now();
    let ws = Workspace::from_toml(&text).unwrap();
    let w = Window {
        id: WindowId(1),
        exe: r"C:\app9999.exe".into(),
        class: String::new(),
        title: "build 9999".into(),
        app_id: None,
        frame: Rect::new(0, 0, 10, 10),
        fullscreen: false,
        elevated: false,
        state: WindowState::Normal,
        responding: true,
    };
    assert_eq!(ws.assign(std::slice::from_ref(&w))[0], Some(9999));
    assert!(t.elapsed().as_secs() < 10);
}

#[test]
fn deny_list_cannot_be_dodged_by_case_or_slashes() {
    let d = DenyList::default();
    assert!(d.denies("C:/Program Files (x86)/Steam/STEAM.EXE"));
    assert!(d.denies(r"E:\SteamLibrary\SteamApps\Common\Game\bin\x64\game.exe"));
    assert!(d.denies("EasyAntiCheat.exe"));
    assert!(!d.denies(r"C:\Program Files\steam-tools\notsteam.exe"));
    assert!(!d.denies(""));
}

// ---------- monitor-change fuzzing ----------

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + (self.next() % (hi - lo + 1) as u64) as i64
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.next() % 100 < pct
    }
}

const PATHS: [&str; 4] = ["mon-a", "mon-b", "mon-c", "mon-d"];
const DPIS: [u32; 5] = [96, 120, 144, 192, 240];

fn random_monitors(rng: &mut Rng) -> Vec<Monitor> {
    let n = rng.range(1, 4) as usize;
    let mut x = rng.range(-3000, 0) as i32;
    (0..n)
        .map(|i| {
            let portrait = rng.chance(20);
            let (w, h) = if portrait {
                (1080, 1920)
            } else {
                (rng.range(1280, 3840) as i32, rng.range(720, 2160) as i32)
            };
            let y = rng.range(-500, 500) as i32;
            let m = Monitor {
                device_path: PATHS[i].into(),
                bounds: Rect::new(x, y, x + w, y + h),
                work_area: Rect::new(x, y, x + w, y + h - 48),
                dpi: DPIS[rng.range(0, 4) as usize],
                primary: i == 0,
            };
            x += w;
            m
        })
        .collect()
}

fn random_workspace(rng: &mut Rng) -> Workspace {
    let slots = rng.range(1, 4) as usize;
    let mut text = String::from("name = \"fuzz\"\n");
    for (i, path) in PATHS.iter().enumerate().take(slots) {
        let (c, r, g) = (rng.range(1, 4), rng.range(1, 3), rng.range(0, 16));
        let last = rng.range(-3000, 6000);
        text += &format!(
            "[[monitors]]\nid = \"s{i}\"\ndevice_path = \"{}\"\nlast_work_area = {{ left = {last}, top = 0, right = {}, bottom = 1000 }}\nlayout = {{ kind = \"grid\", columns = {c}, rows = {r}, gap = {g} }}\n",
            path,
            last + 1000
        );
        for z in 0..(c * r) {
            text +=
                &format!("[[rules]]\nexe = \"app{i}_{z}.exe\"\nmonitor = \"s{i}\"\nzone = {z}\n");
        }
    }
    Workspace::from_toml(&text).unwrap()
}

#[test]
fn fuzz_apply_and_undo_across_random_topology_changes() {
    let mut rng = Rng(0xF022);
    for case in 0..2000 {
        let ws = random_workspace(&mut rng);
        let mut d = FakeDesktop {
            monitors: random_monitors(&mut rng),
            ..Default::default()
        };
        let n = rng.range(0, 12) as u64;
        for id in 0..n {
            let slot = rng.range(0, ws.monitors.len() as i64 - 1) as usize;
            let zones = ws.monitors[slot].layout.zone_count() as i64;
            let exe = if rng.chance(85) {
                format!("app{slot}_{}.exe", rng.range(0, zones - 1))
            } else {
                "other.exe".into()
            };
            let (l, t) = (rng.range(-6000, 6000) as i32, rng.range(-2000, 2000) as i32);
            let mut w = FakeWindow::new(
                id,
                &exe,
                Rect::new(
                    l,
                    t,
                    l + rng.range(200, 3000) as i32,
                    t + rng.range(150, 2000) as i32,
                ),
            );
            w.min_size = rng
                .chance(10)
                .then(|| (rng.range(500, 4000) as i32, rng.range(300, 2500) as i32));
            w.refuse = rng.chance(5);
            w.close_on_move = rng.chance(5);
            w.first_move_offset = rng
                .chance(10)
                .then(|| (rng.range(-50, 50) as i32, rng.range(-50, 50) as i32));
            w.window.fullscreen = rng.chance(5);
            w.window.elevated = rng.chance(5);
            w.window.responding = !rng.chance(5);
            if rng.chance(10) {
                w.window.state = WindowState::Maximized;
            }
            d.add(w);
        }
        if rng.chance(30) && d.monitors.len() > 1 {
            let victim = d.monitors[rng.range(1, d.monitors.len() as i64 - 1) as usize]
                .device_path
                .clone();
            d.unplug_after = Some((rng.range(1, 4) as usize, victim));
        }
        let matching: usize = d
            .windows
            .values()
            .filter(|w| ws.assign(std::slice::from_ref(&w.window))[0].is_some())
            .count();

        let r = match apply(&ws, &mut d, &DenyList::default()) {
            Ok(r) => r,
            // Tiny monitor plus big gap: the whole apply is refused up front.
            Err(ApplyError::Layout { .. }) => {
                assert!(d.moves.is_empty(), "case {case}: error after moving");
                continue;
            }
            Err(e) => panic!("case {case}: {e}"),
        };
        assert_eq!(
            r.windows.len(),
            matching,
            "case {case}: every matching window is reported once"
        );
        for w in &r.windows {
            let now = d.frame_of(w.id.0);
            // After an unplug Windows moves windows again; the report then
            // says topology_changed (checked below) instead.
            if d.unplugged && !matches!(w.outcome, Outcome::WindowClosed) {
                continue;
            }
            match &w.outcome {
                Outcome::Placed { frame } => {
                    assert_eq!(
                        now,
                        Some(*frame),
                        "case {case}: Placed must be the real frame"
                    );
                }
                Outcome::Elsewhere { wanted, actual } => {
                    assert_eq!(now, Some(*actual), "case {case}");
                    assert!(!actual.close_to(wanted, TOLERANCE_PX));
                }
                Outcome::WindowClosed => assert_eq!(now, None, "case {case}"),
                Outcome::Skipped(_) | Outcome::Refused => {}
                Outcome::Failed(e) => panic!("case {case}: fake never fails: {e}"),
            }
        }
        if d.unplugged {
            assert!(r.topology_changed, "case {case}");
        }
        // Undo touches only windows that were moved, and reports each.
        let undo = r.undo.restore(&mut d);
        assert_eq!(undo.len(), r.undo.windows.len());
        for (u, saved) in undo.iter().zip(&r.undo.windows) {
            if let (Outcome::Placed { .. }, false) = (&u.outcome, d.unplugged) {
                if saved.state == WindowState::Normal {
                    assert!(
                        d.frame_of(u.id.0)
                            .unwrap()
                            .close_to(&saved.frame, TOLERANCE_PX),
                        "case {case}"
                    );
                }
                assert_eq!(d.state(u.id).unwrap(), saved.state, "case {case}");
            }
        }
    }
}

#[test]
fn fuzz_resolve_always_lands_on_a_connected_monitor() {
    let mut rng = Rng(99);
    for _ in 0..5000 {
        let ws = random_workspace(&mut rng);
        let ms = random_monitors(&mut rng);
        let r = resolve(&ws, &ms).unwrap();
        assert_eq!(r.targets.len(), ws.monitors.len());
        for (slot, t) in ws.monitors.iter().zip(&r.targets) {
            assert!(ms.iter().any(|m| m == *t));
            let present = ms.iter().any(|m| m.device_path == slot.device_path);
            assert_eq!(present, t.device_path == slot.device_path);
            assert_eq!(!present, r.remaps.iter().any(|x| x.slot == slot.id));
        }
        // pick never returns a workspace without a connected monitor.
        let mut auto = ws.clone();
        auto.auto_apply = true;
        if let Some(p) = pick_workspace(std::slice::from_ref(&auto), &ms) {
            assert!(p
                .monitors
                .iter()
                .any(|s| ms.iter().any(|m| m.device_path == s.device_path)));
        }
    }
    assert!(resolve(&random_workspace(&mut rng), &[]).is_none());
}

#[test]
fn fuzz_rescue_leaves_nothing_offscreen_that_it_could_move() {
    let mut rng = Rng(5);
    for case in 0..2000 {
        let mut d = FakeDesktop {
            monitors: random_monitors(&mut rng),
            ..Default::default()
        };
        for id in 0..rng.range(0, 10) as u64 {
            let (l, t) = (
                rng.range(-20000, 20000) as i32,
                rng.range(-20000, 20000) as i32,
            );
            let mut w = FakeWindow::new(
                id,
                "app.exe",
                Rect::new(
                    l,
                    t,
                    l + rng.range(1, 5000) as i32,
                    t + rng.range(1, 3000) as i32,
                ),
            );
            w.min_size = rng
                .chance(10)
                .then(|| (rng.range(100, 9000) as i32, rng.range(100, 9000) as i32));
            d.add(w);
        }
        let r = rescue_offscreen(&mut d, &DenyList::default()).unwrap();
        for w in &r.windows {
            if let Outcome::Placed { frame } = w.outcome {
                let fw = d.windows[&w.id].window.clone();
                assert_eq!(fw.frame, frame);
                assert!(
                    !is_offscreen(&fw, &d.monitors),
                    "case {case}: still off-screen after rescue"
                );
            }
        }
    }
}

#[test]
fn fuzz_smart_zone_and_preview() {
    let mut rng = Rng(77);
    let dirs = [
        Direction::Left,
        Direction::Right,
        Direction::Up,
        Direction::Down,
    ];
    let kinds = [
        WindowKind::Browser,
        WindowKind::Terminal,
        WindowKind::Editor,
        WindowKind::Side,
        WindowKind::Other,
    ];
    for case in 0..3000 {
        let ms = random_monitors(&mut rng);
        let ws = random_workspace(&mut rng);
        let zones: Vec<Vec<Rect>> = match resolve(&ws, &ms) {
            Some(r) => ws
                .monitors
                .iter()
                .zip(&r.targets)
                .filter_map(|(s, m)| s.layout.rects(m.work_area, m.dpi).ok())
                .collect(),
            None => continue,
        };
        let (l, t) = (rng.range(-4000, 8000) as i32, rng.range(-1000, 3000) as i32);
        let w = Rect::new(
            l,
            t,
            l + rng.range(1, 2000) as i32,
            t + rng.range(1, 2000) as i32,
        );
        let dir = dirs[rng.range(0, 3) as usize];
        if let Some(z) = smart_zone(&zones, &w, kinds[rng.range(0, 4) as usize], dir) {
            let ((wx, wy), (zx, zy)) = (w.center2(), z.center2());
            let ahead = match dir {
                Direction::Left => zx < wx,
                Direction::Right => zx > wx,
                Direction::Up => zy < wy,
                Direction::Down => zy > wy,
            };
            assert!(ahead, "case {case}: {z:?} is not {dir:?} of {w:?}");
            assert!(zones.iter().flatten().any(|x| *x == z));
        }
        let flat: Vec<Rect> = zones.into_iter().flatten().collect();
        let spec = MotionSpec {
            duration_ms: rng.range(0, 1000) as u32,
            max_fps: rng.range(0, 240) as u32,
            stagger_ms: rng.range(0, 200) as u32,
            reduced_motion: rng.chance(10),
        };
        let frames = layout_preview(
            &flat,
            &[(WindowId(1), w, flat.first().copied().unwrap_or(w))],
            &spec,
        );
        let last = frames.last().unwrap();
        assert_eq!(
            last.zones, flat,
            "case {case}: preview must end on the real layout"
        );
        assert!(frames.windows(2).all(|p| p[0].t_ms < p[1].t_ms));
        if spec.max_fps > 0 && frames.len() > 1 {
            assert!(
                frames
                    .windows(2)
                    .all(|p| (p[1].t_ms - p[0].t_ms) * spec.max_fps >= 1000 - spec.max_fps),
                "case {case}: fps cap"
            );
        }
    }
}
