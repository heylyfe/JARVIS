//! Owner test tool.
//!   check <file.toml>...        validate one or more workspaces (any OS)
//!   list                        monitors and windows (Windows)
//!   plan <file.toml>            dry run: what apply would do (Windows)
//!   apply <file.toml>           apply, then Enter undoes it (Windows)
//!   capture <name> <out.toml>   save the current arrangement (Windows)
//!   rescue                      bring off-screen windows back (Windows)
//!   watch <file.toml>...        auto-apply on monitor change (Windows)
//!   snap <file.toml> <left|right|up|down>  move the focused window after 3 s (Windows)
//!   game                        game-safe state (Windows)
//!   preview <file.toml>         print the layout-preview frames, moves nothing (Windows)
use workspaces_core::Workspace;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") => {
            let all = load_all(&args[1..]);
            Workspace::validate_set(&all).unwrap_or_else(|e| fail(&e.to_string()));
            for ws in &all {
                println!("ok: {}", ws.name);
            }
        }
        #[cfg(windows)]
        Some(cmd) => win::run(cmd, &args[1..]),
        _ => fail("usage: check|list|plan|apply|capture|rescue|watch (all but check need Windows)"),
    }
}

fn load_all(paths: &[String]) -> Vec<Workspace> {
    if paths.is_empty() {
        fail("give at least one workspace .toml path");
    }
    paths
        .iter()
        .map(|path| {
            let text =
                std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
            Workspace::from_toml(&text).unwrap_or_else(|e| fail(&format!("{path}: {e}")))
        })
        .collect()
}

fn fail(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(2)
}

#[cfg(windows)]
mod win {
    use super::{fail, load_all};
    use workspaces_core::*;

    pub fn run(cmd: &str, args: &[String]) {
        let deny = DenyList::default();
        let mut d = WindowsDesktop::new();
        match cmd {
            "list" => list(&d),
            "plan" => {
                let ws = load_all(&args[..1.min(args.len())]).remove(0);
                println!(
                    "{:#?}",
                    plan(&ws, &d, &deny).unwrap_or_else(|e| fail(&e.to_string()))
                );
            }
            "apply" => {
                let ws = load_all(&args[..1.min(args.len())]).remove(0);
                let r = apply(&ws, &mut d, &deny).unwrap_or_else(|e| fail(&e.to_string()));
                println!("{r:#?}\nall placed: {}", r.all_placed());
                println!("Press Enter to undo, or Ctrl+C to keep.");
                let _ = std::io::stdin().read_line(&mut String::new());
                println!("{:#?}", r.undo.restore(&mut d));
            }
            "capture" => {
                let (Some(name), Some(out)) = (args.first(), args.get(1)) else {
                    fail("capture <name> <out.toml>")
                };
                let grid = |_: &Monitor| Layout::Grid {
                    columns: 2,
                    rows: 1,
                    gap: 8,
                };
                let ws = capture(&d, name, &grid, &deny).unwrap_or_else(|e| fail(&e.to_string()));
                std::fs::write(out, ws.to_toml()).unwrap_or_else(|e| fail(&e.to_string()));
                println!("saved {} rule(s) to {out}", ws.rules.len());
            }
            "rescue" => println!(
                "{:#?}",
                rescue_offscreen(&mut d, &deny).unwrap_or_else(|e| fail(&e.to_string()))
            ),
            "snap" => {
                let ws = load_all(&args[..1.min(args.len())]).remove(0);
                let dir = match args.get(1).map(String::as_str) {
                    Some("left") => Direction::Left,
                    Some("right") => Direction::Right,
                    Some("up") => Direction::Up,
                    Some("down") => Direction::Down,
                    _ => fail("snap <file.toml> <left|right|up|down>"),
                };
                println!("Click the window to move; snapping in 3 s.");
                std::thread::sleep(std::time::Duration::from_secs(3));
                let r =
                    snap_focused(&ws, &mut d, &deny, dir).unwrap_or_else(|e| fail(&e.to_string()));
                println!("{r:#?}");
            }
            "game" => match game_pause(&d, &deny) {
                Ok(Some(p)) => println!("{}", p.label()),
                Ok(None) => println!("clear: no game detected"),
                Err(e) => fail(&e.to_string()),
            },
            "preview" => {
                let ws = load_all(&args[..1.min(args.len())]).remove(0);
                let p = plan(&ws, &d, &deny).unwrap_or_else(|e| fail(&e.to_string()));
                let ms = d.monitors().unwrap_or_else(|e| fail(&e.to_string()));
                let (zones, _) = zone_rects(&ws, &ms).unwrap_or_else(|e| fail(&e.to_string()));
                let zones: Vec<Rect> = zones.into_iter().flatten().collect();
                for f in layout_preview(&zones, &plan_motion(&p, &d), &MotionSpec::default()) {
                    println!("{f:?}");
                }
            }
            "watch" => watch(&mut d, &load_all(args), &deny),
            _ => fail("unknown command"),
        }
    }

    fn list(d: &WindowsDesktop) {
        println!(
            "exclusive fullscreen game running: {:?}",
            d.exclusive_fullscreen_active()
        );
        let monitors = d.monitors().unwrap_or_else(|e| fail(&e.to_string()));
        for m in &monitors {
            println!(
                "monitor {:?}\n  bounds {:?}\n  work   {:?}\n  dpi {} primary {}",
                m.device_path, m.bounds, m.work_area, m.dpi, m.primary
            );
        }
        for w in d.windows().unwrap_or_else(|e| fail(&e.to_string())) {
            println!(
                "window {:?} exe={:?} class={:?} title={:?} frame={:?} state={:?} fullscreen={} elevated={} responding={} offscreen={}",
                w.id.0, w.exe, w.class, w.title, w.frame, w.state, w.fullscreen, w.elevated, w.responding, is_offscreen(&w, &monitors)
            );
        }
    }

    // shortcut: the test tool polls every 2 s; the LyfeOS app calls
    // TopologyWatcher::observe from WM_DISPLAYCHANGE instead.
    fn watch(d: &mut WindowsDesktop, all: &[Workspace], deny: &DenyList) {
        Workspace::validate_set(all).unwrap_or_else(|e| fail(&e.to_string()));
        let start = std::time::Instant::now();
        let mut w = TopologyWatcher::new(&d.monitors().unwrap_or_default(), 1500);
        println!("watching; plug or unplug a monitor (Ctrl+C to stop)");
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let ms = d.monitors().unwrap_or_default();
            if w.observe(&ms, start.elapsed().as_millis() as u64) {
                match pick_workspace(all, &ms) {
                    Some(ws) => println!(
                        "monitors changed -> {}\n{:#?}",
                        ws.name,
                        apply(ws, d, deny).map(|r| r.windows)
                    ),
                    None => println!("monitors changed; no auto_apply workspace fits"),
                }
            }
        }
    }
}
