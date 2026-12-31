//! What both desktops need: the window in front, the picture, the names of
//! the things in a window, and opening something.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use freefall_client_core::backend::{Accessibility, AxAction, FocusInfo, Frame, Input};
use freefall_client_core::open::{self, OpenRequest, OpenResult};
use freefall_client_core::plan::PlannedEvent;
use freefall_client_core::lines::Button;
use freefall_client_core::privacy::{AxNode, ProcessProbe, TargetBinding, WindowInfo};
use freefall_client_core::protocol::{AxElement, Mode};
use freefall_linux::atspi::{has_state, role, state, NodeInfo, ObjRef, Source};
use freefall_linux::atspi_dbus::DbusSource;
use freefall_linux::ax::AtspiAx;
use freefall_linux::pixels::{frame_width, Canvas, JPEG_QUALITY};
use freefall_linux::proc::{self, ProcProbe};

use super::apps::{self, App};

/// `[x, y, w, h]` on the desktop.
pub type Rect = [f64; 4];

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Window {
    pub id: String,
    pub pid: u32,
    pub title: String,
    /// The program's desktop file or window class.
    pub app: String,
    pub frame: Rect,
    /// Where the program counts from. `None`: from the corner of the desktop.
    pub inside: Option<Rect>,
    pub front: bool,
    /// The desktop itself or a panel: no place to work.
    pub shell: bool,
}

pub trait Desk {
    /// Every window that shows.
    fn windows(&self) -> Vec<Window>;
    fn raise(&self, id: &str);

    fn front(&self) -> Option<Window> {
        self.windows().into_iter().find(|window| window.front && !window.shell)
    }
}

/// The windows in which the system asks for a password are only for the person.
fn asks_for_password(window: &Window) -> bool {
    std::iter::once(window.app.clone()).chain(proc::names(window.pid)).any(|name| {
        let name = name.to_lowercase();
        !name.contains("kwalletmanager")
            && ["polkit", "policykit", "pinentry", "kwalletd", "ksecretd", "gcr-prompter", "askpass", "kdesu"]
                .iter()
                .any(|word| name.contains(word))
    })
}

// ----------------------------------------------------------------- who is in front

pub struct Probe(pub Rc<dyn Desk>);

impl ProcessProbe for Probe {
    fn start_time(&self, pid: u32) -> Option<u64> {
        ProcProbe.start_time(pid)
    }
    fn frontmost(&self) -> Option<TargetBinding> {
        let front = self.0.front().filter(|window| !asks_for_password(window))?;
        Some(TargetBinding { pid: front.pid, start_time: self.start_time(front.pid)? })
    }
    fn front_program(&self) -> Option<String> {
        proc::names(self.0.front()?.pid).last().map(|name| name.to_lowercase())
    }
    fn front_title(&self) -> Option<String> {
        self.0.front().map(|window| window.title)
    }
}

/// What a line was meant for. Never empty: with only the desktop there, an app can still be opened.
pub fn stamp(desk: &dyn Desk) -> Option<String> {
    let front = desk.windows().into_iter().find(|window| window.front);
    Some(front.map_or("desktop:0".into(), |w| format!("{}:{}:{:?}", w.id, w.pid, w.frame)))
}

/// From the top down, so that a click meant for one window never lands on another that came over it.
pub fn stack(desk: &dyn Desk) -> Vec<WindowInfo> {
    let owned = |window: Window| {
        let owner = TargetBinding { pid: window.pid, start_time: ProcProbe.start_time(window.pid)? };
        Some(WindowInfo { owner, rect: window.frame, on_screen: true })
    };
    desk.windows().into_iter().filter_map(owned).collect()
}

// ------------------------------------------------------------------- the picture

/// Two pictures further apart in time than this are both sent, also when equal.
const HEARTBEAT: Duration = Duration::from_secs(1);
/// A colour this near to the last one is the same colour.
const SAME: u8 = 8;

/// Says what is new in a picture, so that the agent waits as long as
/// something still moves and no longer.
#[derive(Default)]
pub struct Pictures {
    last: Option<(Canvas, Instant)>,
    pub force: bool,
}

impl Pictures {
    pub fn frame(&mut self, canvas: Canvas) -> Result<Frame, String> {
        let canvas = canvas.fit_width(frame_width());
        let (changed_rect, changed_pixels) = match &self.last {
            Some((last, _)) if (last.width, last.height) == (canvas.width, canvas.height) => {
                let (rect, count) = difference(last, &canvas);
                (Some(rect), Some(count))
            }
            _ => (None, None),
        };
        let recent = self.last.as_ref().is_some_and(|(_, sent)| sent.elapsed() < HEARTBEAT);
        let skip = changed_pixels == Some(0) && recent && !std::mem::take(&mut self.force);
        let frame = Frame {
            jpeg: if skip { Vec::new() } else { canvas.jpeg(JPEG_QUALITY)? },
            width: canvas.width,
            height: canvas.height,
            owner: None,
            changed_rect,
            changed_pixels,
        };
        if !skip {
            self.last = Some((canvas, Instant::now()));
        }
        Ok(frame)
    }
}

fn difference(old: &Canvas, new: &Canvas) -> (Vec<i64>, u64) {
    let width = new.width as usize;
    let (mut left, mut top, mut right, mut bottom, mut count) = (width, usize::MAX, 0, 0, 0);
    let rows = old.rgb.chunks_exact(width * 3).zip(new.rgb.chunks_exact(width * 3));
    for (y, (a, b)) in rows.enumerate() {
        if a == b {
            continue;
        }
        for (x, (a, b)) in a.chunks_exact(3).zip(b.chunks_exact(3)).enumerate() {
            if a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > SAME) {
                count += 1;
                (left, right) = (left.min(x), right.max(x));
                (top, bottom) = (top.min(y), y);
            }
        }
    }
    if count == 0 {
        return (Vec::new(), 0);
    }
    let edges = [left, top, right - left + 1, bottom - top + 1];
    (edges.iter().map(|edge| *edge as i64).collect(), count)
}

// ------------------------------------------------------------ the things in a window

const FRAME: u32 = 23;
const ACTIVE: u32 = 1;
const FOCUSED: u32 = 12;
const MULTI_LINE: u32 = 17;

/// AT-SPI, with every place counted from the corner of the desktop. On
/// Wayland a program does not know where its windows are and counts from
/// their own corner; the desktop does know.
struct Placed<S> {
    source: S,
    /// Most of a window is hidden menus and pages. One question finds out,
    /// instead of all seven about a thing.
    shows: Option<Shows>,
    desk: Rc<dyn Desk>,
    roots: Vec<ObjRef>,
    /// What to add to the places under each window of the program.
    windows: HashMap<ObjRef, [i32; 2]>,
    here: [i32; 2],
    focused: Option<(ObjRef, FocusInfo)>,
}

struct Shows(zbus::blocking::Connection);

impl Shows {
    fn connect() -> zbus::Result<Self> {
        let session = zbus::blocking::Connection::session()?;
        let bus = Some("org.a11y.Bus");
        let address: String = session.call_method(bus, "/org/a11y/bus", bus, "GetAddress", &())?.body().deserialize()?;
        let connection = zbus::blocking::connection::Builder::address(address.as_str())?;
        Ok(Self(connection.method_timeout(Duration::from_secs(1)).build()?))
    }

    fn ask(&self, object: &ObjRef) -> bool {
        let to = Some(object.bus.as_str());
        let states = self.0.call_method(to, object.path.as_str(), Some("org.a11y.atspi.Accessible"), "GetState", &());
        states.is_ok_and(|states| states.body().deserialize::<Vec<u32>>().is_ok_and(|states| has_state(&states, state::SHOWING)))
    }
}

/// Which window of the desktop the program means, by its size. The one in
/// front wins when two are as large.
fn place(extents: [i32; 4], windows: &[Window]) -> Option<&Window> {
    let size = |rect: Rect| [2, 3].iter().all(|i| (rect[*i] - f64::from(extents[*i])).abs() <= 2.0);
    let fits = |window: &&Window| size(window.frame) || window.inside.is_some_and(size);
    windows.iter().filter(fits).max_by_key(|window| window.front)
}

impl<S: Source> Placed<S> {
    /// Only what is in front: a second window of the same program may lie
    /// under it, and a click there would hit something else.
    fn in_front(&mut self, app: &ObjRef, all: Vec<ObjRef>) -> Vec<ObjRef> {
        let Some(pid) = self.source.pid(&app.bus) else { return Vec::new() };
        let mine: Vec<Window> = self.desk.windows().into_iter().filter(|window| window.pid == pid).collect();
        let front = mine.iter().find(|window| window.front);
        let tops: Vec<(ObjRef, NodeInfo)> = all
            .into_iter()
            .filter_map(|top| self.source.info(&top).ok().map(|info| (top, info)))
            .filter(|(_, info)| has_state(&info.states, state::SHOWING))
            .collect();
        let active = tops.iter().any(|(_, info)| has_state(&info.states, ACTIVE));
        let mut kept = Vec::new();
        for (top, info) in tops {
            if active && info.role == FRAME && !has_state(&info.states, ACTIVE) {
                continue;
            }
            let own = info.extents.and_then(|extents| place(extents, &mine)).or(front);
            let shift = own.and_then(|window| window.inside).map_or([0, 0], |inside| {
                // A frame of its own may begin past the corner (a shadow).
                [inside[0].round() as i32, inside[1].round() as i32]
            });
            self.windows.insert(top.clone(), shift);
            kept.push(top);
        }
        kept
    }
}

impl<S: Source> Source for Placed<S> {
    fn apps(&mut self) -> Result<Vec<ObjRef>, String> {
        self.focused = None;
        self.windows.clear();
        self.here = [0, 0];
        self.roots = self.source.apps()?;
        Ok(self.roots.clone())
    }
    fn pid(&mut self, bus: &str) -> Option<u32> {
        self.source.pid(bus)
    }
    fn info(&mut self, object: &ObjRef) -> Result<NodeInfo, String> {
        if self.shows.as_ref().is_some_and(|shows| !self.roots.contains(object) && !shows.ask(object)) {
            return Err("hidden".into());
        }
        let mut info = self.source.info(object)?;
        if let Some(shift) = self.windows.get(object) {
            self.here = *shift;
        }
        if let Some(extents) = &mut info.extents {
            extents[0] += self.here[0];
            extents[1] += self.here[1];
        }
        // GTK calls the names in a menu bar menus, and lists parts of a row that nobody sees.
        let seen = info.extents.is_none_or(|[_, _, w, h]| w > 0 && h > 0);
        match info.role_name.as_str() {
            "menu" if !info.name.is_empty() => info.role_name = "menu item".into(),
            "table cell" if info.name.is_empty() || !seen => info.role_name = "panel".into(),
            _ => {}
        }
        if has_state(&info.states, FOCUSED) {
            let (role, secure) = role(&info.role_name);
            let title = if secure { String::new() } else { info.name.clone() };
            let page = role == "field" && has_state(&info.states, MULTI_LINE);
            self.focused = Some((object.clone(), FocusInfo { role: role.into(), title, context: None, page }));
        }
        Ok(info)
    }
    fn children(&mut self, object: &ObjRef) -> Result<Vec<ObjRef>, String> {
        let children = self.source.children(object)?;
        Ok(if self.roots.contains(object) { self.in_front(object, children) } else { children })
    }
    fn text(&mut self, object: &ObjRef, max: i32) -> Option<String> {
        self.source.text(object, max)
    }
    fn do_action(&mut self, object: &ObjRef, preferred: &[&str]) -> Result<(), String> {
        self.source.do_action(object, preferred)
    }
    fn grab_focus(&mut self, object: &ObjRef) -> Result<(), String> {
        self.source.grab_focus(object)
    }
    fn insert_text(&mut self, object: &ObjRef, text: &str) -> Result<(), String> {
        self.source.insert_text(object, text)
    }
}

/// The window that a click at this place would reach. It goes through the pill of JARVIS.
fn on_top(windows: &[Window], x: f64, y: f64) -> Option<&Window> {
    let there = |rect: &Rect| x >= rect[0] && x < rect[0] + rect[2] && y >= rect[1] && y < rect[1] + rect[3];
    windows.iter().find(|window| there(&window.frame) && window.app != "org.lyfeos.jarvis")
}

pub struct Things {
    ax: AtspiAx<Placed<DbusSource>>,
    hand: Box<dyn Input>,
    desk: Rc<dyn Desk>,
    /// The part of the desktop and the picture that the last places are in.
    seen: (Rect, [u32; 2]),
}

impl Things {
    pub fn new(desk: Rc<dyn Desk>, hand: Box<dyn Input>) -> Result<Self, String> {
        let placed = Placed {
            source: DbusSource::connect()?,
            shows: Shows::connect().ok(),
            desk: desk.clone(),
            roots: Vec::new(),
            windows: HashMap::new(),
            here: [0, 0],
            focused: None,
        };
        Ok(Things { ax: AtspiAx::new(placed, Box::new(ProcProbe)), hand, desk, seen: ([0.0, 0.0, 1.0, 1.0], [1, 1]) })
    }
}

impl Accessibility for Things {
    fn tree(&mut self, target: TargetBinding, region: Rect, frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.seen = (region, frame);
        self.ax.tree(target, region, frame)
    }
    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        let (region, frame) = self.seen;
        let x = region[0] + (element.x + element.w / 2) as f64 * region[2] / f64::from(frame[0]);
        let y = region[1] + (element.y + element.h / 2) as f64 * region[3] / f64::from(frame[1]);
        // A real click, where one would reach it. Wayland opens a menu for
        // nothing else, and a button pressed by its name does not answer until
        // the window that it opens is closed again.
        let clear = element.w > 0 && element.h > 0 && on_top(&self.desk.windows(), x, y).is_some_and(|window| window.pid == target.pid);
        if !matches!(action, AxAction::Press) || !clear {
            return match self.ax.act(target, element, action) {
                Err(why) if matches!(action, AxAction::Press) && why.contains("timed out") => Ok("ax-press"),
                done => done,
            };
        }
        let button = Button::Left;
        let click = [PlannedEvent::MouseMove { x, y }, PlannedEvent::MouseDown { button }, PlannedEvent::MouseUp { button }];
        self.hand.post(&click, Mode::Drive, Some(target))
    }
    fn focus(&mut self, target: TargetBinding) -> Option<FocusInfo> {
        let still = |this: &mut Self| {
            let (object, focus) = this.ax.src.focused.clone()?;
            let info = this.ax.src.source.info(&object).ok()?;
            has_state(&info.states, FOCUSED).then_some(focus)
        };
        // The keys may have moved it since the last look.
        still(self).or_else(|| {
            self.ax.tree(target, [0.0, 0.0, 1.0, 1.0], [1, 1]).ok()?;
            still(self)
        })
    }
}

// ------------------------------------------------------- the mouse, the keys, opening

/// The mouse and keys of one desktop, and opening things, which is the same in all.
pub struct Hands<I> {
    pub input: I,
    pub desk: Rc<dyn Desk>,
}

impl<I: Input> Input for Hands<I> {
    fn name(&self) -> &'static str {
        self.input.name()
    }
    fn post(&mut self, events: &[PlannedEvent], mode: Mode, target: Option<TargetBinding>) -> Result<&'static str, String> {
        if self.desk.front().is_some_and(|window| asks_for_password(&window)) {
            return Err("bad_command: a password window is in front; only the person may answer it".into());
        }
        self.input.post(events, mode, target)
    }
    fn held(&self) -> Vec<String> {
        self.input.held()
    }
    fn release_all(&mut self) -> Result<Vec<String>, String> {
        self.input.release_all()
    }
    fn let_go(&mut self) -> Result<Vec<String>, String> {
        self.input.let_go()
    }
    fn pointer(&self) -> Option<(f64, f64)> {
        self.input.pointer()
    }
    fn can_open(&self) -> bool {
        true
    }
    fn open(&mut self, wanted: &OpenRequest) -> Result<OpenResult, String> {
        open_it(&wanted.name, self.desk.as_ref())
    }
}

#[derive(Debug, PartialEq)]
enum Goal {
    Link(String),
    Folder(String),
    /// A file, in the program the person chose for it.
    File(String),
    App(Box<App>),
}

/// The rules are Echo's own (`open`); only the places are Linux's.
fn goal(name: &str, home: &str, known: &dyn Fn(&str) -> Option<String>, apps: &[(String, App)]) -> Result<Goal, String> {
    // The brain may name a page of the Windows settings: here there is one window for all.
    let plain = if name.trim().starts_with("ms-settings:") { "Settings" } else { name.trim() };
    if let Some(link) = open::link_url(plain)? {
        return Ok(Goal::Link(link));
    }
    if let Some(folder) = open::known_folder(plain) {
        let path = if folder.is_empty() { Some(home.into()) } else { known(folder) };
        return path.map(Goal::Folder).ok_or_else(|| open::NOT_FOUND.into());
    }
    let path = match open::known_subfolder(plain) {
        Some((folder, rest)) => known(folder).map(|start| format!("{start}/{}", rest.replace('\\', "/"))),
        None if plain == "~" => Some(home.to_string()),
        None => plain.strip_prefix("~/").map(|rest| format!("{home}/{rest}")),
    };
    if let Some(path) = path.or_else(|| plain.starts_with('/').then(|| plain.to_string())) {
        let found = std::path::Path::new(&path);
        return match () {
            _ if found.is_dir() => Ok(Goal::Folder(path)),
            _ if found.is_file() && open::is_document(&path) => Ok(Goal::File(path)),
            _ => Err(open::NOT_FOUND.into()),
        };
    }
    let names: Vec<String> = apps.iter().map(|(name, _)| name.clone()).collect();
    if let Some(found) = open::match_app(plain, &names) {
        return Ok(Goal::App(Box::new(apps[found].1.clone())));
    }
    open::bare_web_address(plain)
        .or_else(|| open::known_website(plain).map(Into::into))
        .or_else(|| open::website_fallback(plain))
        .map(Goal::Link)
        .ok_or_else(|| open::NOT_FOUND.into())
}

/// `Downloads` is `Téléchargements` on a French computer.
fn known_place(folder: &str) -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let key = if folder == "Downloads" { "DOWNLOAD".into() } else { folder.to_uppercase() };
    let asked = std::process::Command::new("xdg-user-dir").arg(key).output().ok();
    let own = asked.map(|asked| String::from_utf8_lossy(&asked.stdout).trim().to_string());
    // It says the home folder when it does not know.
    let own = own.filter(|path| *path != home);
    own.into_iter()
        .chain([format!("{home}/{folder}")])
        .find(|path| std::path::Path::new(path).is_dir())
}

fn open_it(name: &str, desk: &dyn Desk) -> Result<OpenResult, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let done = |kind, app: Option<&App>| OpenResult { kind, opened_app: app.map(|app| app.name().into()), note: None };
    match goal(name, &home, &known_place, &apps::spoken())? {
        Goal::Link(link) => {
            let kind = if link.starts_with("mailto:") { "draft" } else { "url" };
            apps::start("xdg-open", &[&link]).map(|()| done(kind, None))
        }
        Goal::Folder(path) => apps::start("xdg-open", &[&path]).map(|()| done("folder", None)),
        Goal::File(path) => apps::start("xdg-open", &[&path]).map(|()| done("app", None)),
        Goal::App(app) => {
            // As a click on it in the panel: a program that is open comes forward.
            let open = desk.windows().into_iter().find(|window| !window.shell && app.owns(&window.app));
            match open {
                Some(window) => desk.raise(&window.id),
                None => apps::start("gio", &["launch", &app.file.to_string_lossy()])?,
            }
            Ok(done("app", Some(&app)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_client_core::privacy::element_table;

    struct Screen(Vec<Window>);
    impl Desk for Screen {
        fn windows(&self) -> Vec<Window> {
            self.0.clone()
        }
        fn raise(&self, _: &str) {}
    }

    fn window(id: &str, frame: Rect, inside: Option<Rect>, front: bool) -> Window {
        Window { id: id.into(), pid: 7, app: "org.kde.kate".into(), frame, inside, front, ..Default::default() }
    }

    /// Two windows of one program and an open menu, each counted from its own corner.
    struct Program;
    impl Program {
        fn node(role: u32, name: &str, states: &[u32], extents: [i32; 4]) -> NodeInfo {
            let mut bits = vec![0u32; 2];
            for bit in states.iter().chain(&[state::SHOWING, state::ENABLED]) {
                bits[(bit / 32) as usize] |= 1 << (bit % 32);
            }
            let role_name = if role == FRAME { "frame" } else { "push button" };
            NodeInfo { role, role_name: role_name.into(), name: name.into(), states: bits, extents: Some(extents), ..Default::default() }
        }
    }
    impl Source for Program {
        fn apps(&mut self) -> Result<Vec<ObjRef>, String> {
            Ok(vec![at("/")])
        }
        fn pid(&mut self, _: &str) -> Option<u32> {
            Some(7)
        }
        fn info(&mut self, object: &ObjRef) -> Result<NodeInfo, String> {
            Ok(match object.path.as_str() {
                "/front" => Self::node(FRAME, "Front", &[ACTIVE], [0, 0, 400, 300]),
                "/back" => Self::node(FRAME, "Back", &[], [0, 0, 500, 300]),
                "/menu" => Self::node(0, "Menu", &[], [0, 0, 90, 60]),
                "/front/save" => Self::node(0, "Save", &[FOCUSED], [10, 20, 60, 20]),
                "/menu/copy" => Self::node(0, "Copy", &[], [5, 5, 80, 20]),
                "/back/hidden" => Self::node(0, "Hidden", &[], [0, 0, 10, 10]),
                _ => Self::node(75, "kate", &[], [0, 0, 0, 0]),
            })
        }
        fn children(&mut self, object: &ObjRef) -> Result<Vec<ObjRef>, String> {
            Ok(match object.path.as_str() {
                "/" => vec![at("/back"), at("/front"), at("/menu")],
                "/front" => vec![at("/front/save")],
                "/back" => vec![at("/back/hidden")],
                "/menu" => vec![at("/menu/copy")],
                _ => vec![],
            })
        }
        fn text(&mut self, _: &ObjRef, _: i32) -> Option<String> {
            None
        }
        fn do_action(&mut self, _: &ObjRef, _: &[&str]) -> Result<(), String> {
            Ok(())
        }
        fn grab_focus(&mut self, _: &ObjRef) -> Result<(), String> {
            Ok(())
        }
        fn insert_text(&mut self, _: &ObjRef, _: &str) -> Result<(), String> {
            Ok(())
        }
    }
    fn at(path: &str) -> ObjRef {
        ObjRef { bus: ":1.9".into(), path: path.into() }
    }

    struct Alive;
    impl ProcessProbe for Alive {
        fn start_time(&self, _: u32) -> Option<u64> {
            Some(1)
        }
    }

    #[test]
    fn things_are_where_the_desktop_put_their_window() {
        let desk = Rc::new(Screen(vec![
            window("back", [0.0, 0.0, 500.0, 330.0], Some([0.0, 30.0, 500.0, 300.0]), false),
            window("front", [100.0, 50.0, 400.0, 330.0], Some([100.0, 80.0, 400.0, 300.0]), true),
            window("menu", [110.0, 120.0, 90.0, 60.0], Some([110.0, 120.0, 90.0, 60.0]), false),
        ]));
        let placed = Placed { source: Program, shows: None, desk, roots: vec![], windows: HashMap::new(), here: [0, 0], focused: None };
        let mut ax = AtspiAx::new(placed, Box::new(Alive));
        let target = TargetBinding { pid: 7, start_time: 1 };
        let tree = ax.tree(target, [0.0, 0.0, 800.0, 600.0], [800, 600]).unwrap();
        let (table, _) = element_table(&tree, target, [800, 600]);
        let find = |name: &str| table.iter().find(|e| e.title.as_deref() == Some(name)).map(|e| [e.x, e.y]);
        assert_eq!(find("Save"), Some([110, 100]));
        assert_eq!(find("Copy"), Some([115, 125]));
        assert_eq!(find("Hidden"), None, "a window that is not in front");
        assert_eq!(ax.src.focused.as_ref().map(|(_, focus)| focus.title.as_str()), Some("Save"));
    }

    #[test]
    fn a_click_reaches_what_lies_on_top() {
        let named = |id: &str, app: &str, frame| Window { app: app.into(), ..window(id, frame, None, false) };
        let all = [
            named("pill", "org.lyfeos.jarvis", [0.0, 0.0, 100.0, 50.0]),
            named("small", "a", [0.0, 0.0, 50.0, 50.0]),
            named("large", "b", [0.0, 0.0, 200.0, 200.0]),
        ];
        let at = |x, y| on_top(&all, x, y).map(|window| window.id.as_str());
        assert_eq!((at(10.0, 10.0), at(60.0, 10.0), at(300.0, 0.0)), (Some("small"), Some("large"), None));
    }

    #[test]
    fn a_picture_says_what_moved() {
        let mut pictures = Pictures::default();
        let black = Canvas::black(40, 30);
        let first = pictures.frame(black.clone()).unwrap();
        assert!(!first.jpeg.is_empty() && first.changed_rect.is_none());
        let same = pictures.frame(black.clone()).unwrap();
        assert!(same.jpeg.is_empty() && same.changed_rect == Some(vec![]));
        pictures.force = true;
        assert!(!pictures.frame(black.clone()).unwrap().jpeg.is_empty());
        let mut other = black;
        for (x, y) in [(3, 4), (9, 5)] {
            other.rgb[(y * 40 + x) * 3] = 200;
        }
        let moved = pictures.frame(other).unwrap();
        assert_eq!((moved.changed_rect, moved.changed_pixels), (Some(vec![3, 4, 7, 2]), Some(2)));
    }

    #[test]
    fn what_a_name_opens() {
        let home = std::env::temp_dir().join(format!("echo-open-{}", std::process::id()));
        std::fs::create_dir_all(home.join("Musique/Live")).unwrap();
        std::fs::write(home.join("run.sh"), "").unwrap();
        std::fs::write(home.join("list.txt"), "").unwrap();
        let home = home.to_string_lossy().into_owned();
        let known = |folder: &str| (folder == "Music").then(|| format!("{home}/Musique"));
        let of = |name: &str| goal(name, &home, &known, &[]);
        assert_eq!(of("youtube.com"), Ok(Goal::Link("https://youtube.com".into())));
        assert_eq!(of("music"), Ok(Goal::Folder(format!("{home}/Musique"))));
        assert_eq!(of("Music/Live"), Ok(Goal::Folder(format!("{home}/Musique/Live"))));
        assert_eq!(of("~/list.txt"), Ok(Goal::File(format!("{home}/list.txt"))));
        for no in ["~/run.sh", "/usr/bin/bash", "calculator", "file:///etc/passwd"] {
            assert!(of(no).is_err(), "{no}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}
