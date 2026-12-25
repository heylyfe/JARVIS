//! Opening a setup, with stand-in programs that are late, missing or odd.

use std::cell::RefCell;
use std::collections::BTreeMap;
use workspaces_core::*;

const CODE: &str = r"C:\Apps\Code.exe";
const BRAVE: &str = r"C:\Apps\brave.exe";

type Log = RefCell<Vec<String>>;

struct Fake<'a>(&'a Log, &'a [&'a str]);

impl Fake<'_> {
    fn note(&self, what: String) -> Result<(), String> {
        let broken = self.1.iter().any(|bad| what.contains(bad));
        self.0.borrow_mut().push(what);
        if broken {
            Err("not found".into())
        } else {
            Ok(())
        }
    }
}

impl Opener for Fake<'_> {
    fn app(&mut self, app: &StoredApp, with: Option<&str>) -> Result<(), String> {
        self.note(format!("{} {}", app.label(), with.unwrap_or("-")))
    }
    fn terminal(&mut self, session: &str) -> Result<(), String> {
        self.note(session.into())
    }
    fn path(&mut self, path: &str) -> Result<(), String> {
        self.note(path.into())
    }
    fn pages(&mut self, pages: &[String]) -> Result<(), String> {
        self.note(pages.join(" "))
    }
    fn agent(&mut self, task: &str) -> Result<(), String> {
        self.note(task.into())
    }
}

/// A desktop where windows appear, and games start, after some looks at it.
#[derive(Default)]
struct Later {
    now: FakeDesktop,
    looks: std::cell::Cell<usize>,
    arrivals: BTreeMap<usize, Vec<FakeWindow>>,
    game_at: Option<usize>,
}

impl Later {
    fn beat(&mut self) {
        let look = self.looks.get() + 1;
        self.looks.set(look);
        for window in self.arrivals.remove(&look).unwrap_or_default() {
            self.now.add(window);
        }
        if self.game_at == Some(look) {
            self.now.exclusive_fullscreen = true;
        }
    }
}

struct Shared<'a>(&'a RefCell<Later>);

impl Desktop for Shared<'_> {
    fn exclusive_fullscreen_active(&self) -> Result<bool, DesktopError> {
        self.0.borrow().now.exclusive_fullscreen_active()
    }
    fn monitors(&self) -> Result<Vec<Monitor>, DesktopError> {
        self.0.borrow().now.monitors()
    }
    fn foreground(&self) -> Option<WindowId> {
        self.0.borrow().now.foreground()
    }
    fn windows(&self) -> Result<Vec<Window>, DesktopError> {
        self.0.borrow().now.windows()
    }
    fn move_window(&mut self, id: WindowId, frame: Rect) -> Result<(), MoveError> {
        self.0.borrow_mut().now.move_window(id, frame)
    }
    fn frame(&self, id: WindowId) -> Result<Rect, MoveError> {
        self.0.borrow().now.frame(id)
    }
    fn state(&self, id: WindowId) -> Result<WindowState, MoveError> {
        self.0.borrow().now.state(id)
    }
    fn set_state(&mut self, id: WindowId, state: WindowState) -> Result<(), MoveError> {
        self.0.borrow_mut().now.set_state(id, state)
    }
}

const LEFT: Rect = Rect::new(0, 0, 960, 1080);
const RIGHT: Rect = Rect::new(960, 0, 1920, 1080);
const AWAY: Rect = Rect::new(200, 200, 700, 600);

fn screen() -> FakeDesktop {
    let mut desktop = FakeDesktop::default();
    desktop
        .monitors
        .push(Monitor::virtual_screen("one", 0, 1920, 1080, 96));
    desktop
}

fn coding() -> Workspace {
    let mut desktop = screen();
    desktop.add(FakeWindow::new(1, CODE, LEFT));
    desktop.add(FakeWindow::new(2, BRAVE, RIGHT));
    capture_places(&desktop, "Coding", &DenyList::default()).unwrap()
}

struct Went {
    opening: Opening,
    started: Vec<String>,
    desktop: FakeDesktop,
}

fn run(later: Later, project: &Project, items: Option<Vec<OpenItem>>, broken: &[&str]) -> Went {
    let (log, ws) = (Log::default(), coding());
    let later = RefCell::new(later);
    let arrange = items.is_none();
    let opening = open_setup(
        project,
        &ws,
        items.unwrap_or_else(|| open_items(project, &ws)),
        arrange,
        &mut Shared(&later),
        &DenyList::default(),
        &mut Fake(&log, broken),
        &mut || {
            later.borrow_mut().beat();
            later.borrow().looks.get() < 40
        },
        &mut |_| {},
    )
    .unwrap();
    Went {
        opening,
        started: log.into_inner(),
        desktop: later.into_inner().now,
    }
}

fn states(opening: &Opening) -> Vec<StepState> {
    opening
        .steps
        .iter()
        .map(|step| step.state.clone())
        .collect()
}

fn failed(text: &str) -> StepState {
    StepState::Failed(text.into())
}

#[test]
fn starts_what_is_closed_and_places_it_when_it_appears() {
    let mut now = screen();
    now.add(FakeWindow::new(7, CODE, AWAY));
    let later = Later {
        now,
        // A splash screen first, then the real window.
        arrivals: BTreeMap::from([
            (3, vec![FakeWindow::new(20, BRAVE, AWAY)]),
            (6, vec![FakeWindow::new(21, BRAVE, AWAY)]),
        ]),
        ..Default::default()
    };
    let mut project = Project::for_setup("Coding");
    project
        .open_with
        .insert("BRAVE.exe".into(), "https://a.example".into());
    let went = run(later, &project, None, &[]);
    assert_eq!(went.started, ["Brave https://a.example"]);
    assert_eq!(
        states(&went.opening),
        [StepState::AlreadyOpen, StepState::Opened]
    );
    assert_eq!(went.desktop.frame_of(7), Some(LEFT));
    assert_eq!(went.desktop.frame_of(21), Some(RIGHT));
}

#[test]
fn one_failure_does_not_stop_the_rest_and_can_be_tried_alone() {
    let later = || Later {
        now: screen(),
        arrivals: BTreeMap::from([(2, vec![FakeWindow::new(20, BRAVE, AWAY)])]),
        ..Default::default()
    };
    let mut project = Project::for_setup("Coding");
    project.folders = vec![r"D:\gone".into(), r"D:\LyfeOS".into()];
    project.pages = vec!["https://a.example".into(), "file:///c:/x".into()];
    let went = run(later(), &project, None, &["Code", "gone"]);
    assert_eq!(
        states(&went.opening),
        [
            failed("not found"),
            StepState::Opened,
            failed("not found"),
            StepState::Opened,
            failed("file:///c:/x is not a web address"),
        ]
    );

    let again = vec![went.opening.steps[0].item.clone()];
    let went = run(later(), &project, Some(again), &[]);
    assert_eq!(went.started, ["Code -"]);
    assert_eq!(
        states(&went.opening),
        [failed("it was started, but no window appeared")]
    );
}

#[test]
fn a_game_stops_it_before_or_halfway() {
    let mut now = screen();
    now.exclusive_fullscreen = true;
    let project = Project::for_setup("Coding");
    let went = run(
        Later {
            now,
            ..Default::default()
        },
        &project,
        None,
        &[],
    );
    assert!(went.opening.paused.is_some() && went.started.is_empty());

    let later = Later {
        now: screen(),
        arrivals: BTreeMap::from([(4, vec![FakeWindow::new(20, BRAVE, AWAY)])]),
        game_at: Some(4),
        ..Default::default()
    };
    let went = run(later, &project, None, &[]);
    assert!(went.opening.paused.is_some());
    assert_eq!(went.desktop.frame_of(20), Some(AWAY));
}

#[test]
fn the_rest_is_minimised_and_undo_brings_it_back() {
    let mut now = screen();
    now.add(FakeWindow::new(1, CODE, AWAY));
    now.add(FakeWindow::new(2, BRAVE, AWAY));
    now.add(FakeWindow::new(3, r"C:\Apps\chat.exe", AWAY));
    now.add(FakeWindow::new(
        4,
        r"C:\Program Files (x86)\Steam\steam.exe",
        AWAY,
    ));
    let mut project = Project::for_setup("Coding");
    project.tidy = true;
    let later = Later {
        now,
        ..Default::default()
    };
    let mut went = run(later, &project, None, &[]);
    assert_eq!(went.opening.minimised, 1);
    let state = |desktop: &FakeDesktop, id| desktop.state(WindowId(id)).unwrap();
    assert_eq!(state(&went.desktop, 3), WindowState::Minimized);
    assert_eq!(state(&went.desktop, 4), WindowState::Normal);
    went.opening.undo.restore(&mut went.desktop);
    for id in 1..=3 {
        assert_eq!(state(&went.desktop, id), WindowState::Normal);
        assert_eq!(went.desktop.frame_of(id), Some(AWAY));
    }
}

#[test]
fn only_whole_paths_to_programs_start() {
    let deny = DenyList::default();
    let ask = |exe: &str, id: Option<&str>| {
        let app = StoredApp {
            exe: exe.into(),
            app_id: id.map(Into::into),
        };
        can_start(&app, &deny).is_ok()
    };
    assert!(ask(CODE, None));
    assert!(ask("ApplicationFrameHost.exe", Some("Maker.Paint_x!App")));
    for bad in [
        "Code.exe",
        r"C:\x\run.bat",
        r"\\server\x.exe",
        r"C:\Program Files (x86)\Steam\steam.exe",
        "",
    ] {
        assert!(!ask(bad, None), "{bad}");
    }
    for good in ["https://a.example/?q=1&b=2", "HTTP://localhost:3000"] {
        assert!(web_page(good), "{good}");
    }
    for bad in [
        "https://",
        "javascript:1",
        "https://a b",
        "a.example",
        "http:///x",
        "--x",
    ] {
        assert!(!web_page(bad), "{bad}");
    }
}
