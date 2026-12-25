#![allow(unsafe_code)]

use crate::opener::{open_path, review_app, review_folder, WindowsOpener};
use crate::view::Pictures;
use crate::Start;
use design_tokens::ui::win32::canvas::{
    self, button_face, palette, Canvas, Look, CENTER, LEFT, RIGHT,
};
use design_tokens::ui::win32::panel::Mark;
use design_tokens::ui::win32::smooth::{centered, inset, mix};
use design_tokens::ui::win32::{self, AppClass, Brushes, IconKind};
use design_tokens::ui::Metrics;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as keys;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;
use workspaces_app::chats::{now, since, Agent, ChatState, ChatStore, Listed, Section};
use workspaces_app::connect::{linked, set, settings_file, shown_line, Link};
use workspaces_app::parked::{choices, pick, Parked, ParkedStore};
use workspaces_app::programs;
use workspaces_app::{
    capture_current, free_name, how_long_ago, left_alone, opening_text, sort_extras, undo_setup,
    SavedSetup, SetupStore,
};
use workspaces_core::{
    default_folder, layout_map, open_items, open_setup, DenyList, Desktop, History, OpenItem,
    OpenStep, Opening, StepState, StoredApp, WindowId, WindowsDesktop, Workspace,
};

const CLASS: &str = "LyfeOS.Workspaces.Window";
const SIZE: (i32, i32) = (980, 700);
const SMALLEST: (i32, i32) = (760, 620);
const EDGE: i32 = 20;
/// A setup on the wall, with the room around it.
const CARD: (i32, i32) = (296, 212);
const ROW: i32 = 60;
/// A chat, with the room around it.
const CHAT: i32 = 160;
const PASTELS: [&str; 5] = ["lilac", "mint", "butter", "sky", "sakura"];
/// How long to wait for the window of an app that was started.
const PATIENCE: Duration = Duration::from_secs(20);

/// A click on a card: its place in the list, and 1 for its dots.
const WM_CARD: u32 = ui::WM_APP + 1;
/// How far a card's own corner button reaches from its right edge.
const CORNER: i32 = 56;
/// The button beside it that opens Review.
const REVIEW: (i32, i32) = (68, 24);
/// The worker has news.
const WM_NEWS: u32 = ui::WM_APP + 2;
/// Open the setup that `--open` named.
const WM_OPEN_NAMED: u32 = ui::WM_APP + 3;
/// Show the parked windows.
const WM_SHOW_PARKED: u32 = ui::WM_APP + 4;
/// Marks a name sent from a second start of this app.
const OPEN_NAME: usize = 0x4C57_534F;

const IDC_WALL: i32 = 100;
const IDC_CAPTURE: i32 = 101;
const IDC_EDIT: i32 = 102;
const IDC_UNDO: i32 = 103;
const IDC_NAME: i32 = 110;
const IDC_APPS: i32 = 111;
const IDC_WITH: i32 = 112;
const IDC_TAKE_OUT: i32 = 113;
const IDC_LEFT_OFF: i32 = 114;
const IDC_NOTE: i32 = 115;
const IDC_EXTRAS: i32 = 116;
const IDC_START: i32 = 117;
const IDC_TIDY: i32 = 118;
const IDC_DONE: i32 = 119;
const IDC_CANCEL: i32 = 120;
const IDC_AGAIN: i32 = 121;
const IDC_DELETE: i32 = 122;
const IDC_STEPS: i32 = 130;
const IDC_BACK: i32 = 131;
const IDC_RETRY: i32 = 132;
/// The tabs, in the order of `TABS`.
const IDC_TAB: i32 = 140;
const IDC_LAST_TAB: i32 = 144;
const IDC_CHATS: i32 = 150;
const IDC_GO: i32 = 151;
const IDC_SETTLE: i32 = 152;
const IDC_UNSETTLE: i32 = 153;
const IDC_AGENTS: i32 = 154;
const IDC_REVIEW: i32 = 155;
/// The agents, in the order of `Agent::ALL`, and then the cards.
const IDC_AGENT: i32 = 160;
const IDC_CARDS: i32 = 162;
const IDC_LINES: i32 = 163;
const IDC_AGENTS_DONE: i32 = 164;
const IDC_PARKED: i32 = 170;
const IDC_UNPARK: i32 = 171;
const IDC_PARK: i32 = 172;
const IDC_VIEW: i32 = 173;
const IDC_HOTKEY: i32 = 180;

/// Looks for news of the chats.
const TIMER_CHATS: usize = 1;
/// The end of the time to undo.
const TIMER_UNDO: usize = 2;
const TABS: [(&str, Tab); 5] = [
    ("Setups", Tab::Setups),
    ("Parked", Tab::Parked),
    ("Chats", Tab::Chats(Section::Chats)),
    ("Working", Tab::Chats(Section::Working)),
    ("Settled", Tab::Chats(Section::Settled)),
];

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Setups,
    Parked,
    Chats(Section),
}

struct Fonts {
    title: gdi::HFONT,
    strong: gdi::HFONT,
    body: gdi::HFONT,
    small: gdi::HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        let metrics = Metrics::standard();
        Self {
            title: win32::create_font(dpi, 22, true),
            strong: win32::create_font(dpi, 15, true),
            body: win32::create_font(dpi, metrics.font_body, false),
            small: win32::create_font(dpi, metrics.font_small, false),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.title, self.strong, self.body, self.small] {
            unsafe {
                gdi::DeleteObject(font);
            }
        }
    }
}

/// What the window shows.
enum View {
    Wall,
    Edit(Box<SavedSetup>),
    Steps(Box<Run>),
    Chats(Section),
    Agents,
    Parked,
}

/// A setup that is opening, or was just opened.
struct Run {
    saved: SavedSetup,
    steps: Vec<OpenStep>,
    /// The step that is tried again alone.
    only: Option<usize>,
    busy: bool,
}

enum News {
    Steps(Vec<OpenStep>),
    Done(Result<Opening, String>),
}

struct Wall {
    list: HWND,
    capture: HWND,
    edit: HWND,
    undo: HWND,
}

struct Editor {
    name: HWND,
    hotkey: HWND,
    apps: HWND,
    with: HWND,
    take_out: HWND,
    left_off: HWND,
    note: HWND,
    extras: HWND,
    start: HWND,
    tidy: HWND,
    done: HWND,
    cancel: HWND,
    again: HWND,
    delete: HWND,
}

struct Steps {
    list: HWND,
    back: HWND,
    retry: HWND,
}

struct Chats {
    list: HWND,
    go: HWND,
    settle: HWND,
    review: HWND,
    undo: HWND,
    agents: HWND,
}

struct ParkedPage {
    list: HWND,
    back: HWND,
    park: HWND,
    view: HWND,
}

struct Agents {
    agents: [HWND; 2],
    cards: HWND,
    lines: HWND,
    done: HWND,
}

struct State {
    hwnd: HWND,
    store: SetupStore,
    setups: Vec<SavedSetup>,
    view: View,
    notice: String,
    /// Boxes are being filled, so their changes are not the user's.
    filling: bool,
    desktop: WindowsDesktop,
    deny: DenyList,
    history: History,
    asked: Option<String>,
    news: (Sender<News>, Receiver<News>),
    icons: RefCell<HashMap<String, ui::HICON>>,
    wall: Wall,
    editor: Editor,
    steps: Steps,
    tabs: [HWND; 5],
    parked: ParkedPage,
    parked_store: ParkedStore,
    /// The parked windows, and the ones whose chat needs you.
    away: Vec<(Parked, bool)>,
    pictures: RefCell<Pictures>,
    chats: Chats,
    agents: Agents,
    chat_store: ChatStore,
    /// Every chat, and the places in it of the ones that show.
    listed: Vec<Listed>,
    shown: Vec<usize>,
    /// The chat that was just moved, and where it was.
    moved: Option<(Listed, bool)>,
    links: [Link; 2],
    fonts: Fonts,
    brushes: Brushes,
    dpi: u32,
}

/// Sets the window in front aside.
pub fn park_front() -> Result<(), String> {
    let desk = WindowsDesktop::new();
    let front = desk.foreground();
    // The window for the parked ones is not one to park, and nothing opens
    // here, because the key can be pressed in the middle of anything.
    let done = front.map_or(Err("No window is in front.".into()), |id| {
        park(&desk, &left_alone(), &ParkedStore::for_user()?, id)
    });
    if done.is_err() {
        unsafe { MessageBeep(ui::MB_ICONWARNING) };
    }
    done
}

fn park(
    desk: &dyn Desktop,
    deny: &DenyList,
    store: &ParkedStore,
    id: WindowId,
) -> Result<(), String> {
    let window = pick(desk, deny, id)?;
    let hwnd = id.0 as HWND;
    // Kept first, so a window never goes away without being listed.
    store.add(&Parked {
        window: id.0,
        program: programs::program_of(id.0),
        exe: window.exe,
        title: window.title,
        at: now(),
    })?;
    // It is their window, so do not wait for it.
    unsafe { ui::ShowWindowAsync(hwnd, ui::SW_MINIMIZE) };
    Ok(())
}

/// Opens the window, or the one that is open already, and then what was asked.
pub fn run(start: Start) -> Result<(), String> {
    let existing = unsafe { ui::FindWindowW(win32::wide(CLASS).as_ptr(), null()) };
    if !existing.is_null() {
        return hand_over(existing, start);
    }
    let class = AppClass::register(CLASS, IconKind::Workspaces, Some(window_proc))?;
    let hwnd = class.create("Workspaces", SIZE.0, SIZE.1, null::<c_void>())?;
    if let Some(state) = unsafe { state_of(hwnd) } {
        win32::focus(state.wall.list);
        match start {
            Start::Setup(name) => {
                state.asked = Some(name);
                unsafe { ui::PostMessageW(hwnd, WM_OPEN_NAMED, 0, 0) };
            }
            Start::Parked => state.show_parked(),
            _ => {}
        }
    }
    win32::message_loop()
}

fn hand_over(existing: HWND, start: Start) -> Result<(), String> {
    unsafe {
        if ui::IsIconic(existing) != 0 {
            ui::ShowWindow(existing, ui::SW_RESTORE);
        }
        ui::SetForegroundWindow(existing);
        let name = match start {
            Start::Setup(name) => name,
            Start::Parked => {
                ui::PostMessageW(existing, WM_SHOW_PARKED, 0, 0);
                return Ok(());
            }
            _ => return Ok(()),
        };
        let name: Vec<u16> = name.encode_utf16().collect();
        let data = COPYDATASTRUCT {
            dwData: OPEN_NAME,
            cbData: (name.len() * 2) as u32,
            lpData: name.as_ptr() as *mut _,
        };
        let (message, data) = (ui::WM_COPYDATA, &raw const data as isize);
        let (flags, mut answer) = (ui::SMTO_ABORTIFHUNG, 0);
        let sent = ui::SendMessageTimeoutW(existing, message, 0, data, flags, 3000, &mut answer);
        (sent != 0 && answer == 1)
            .then_some(())
            .ok_or("Workspaces is open but busy".into())
    }
}

fn notes_folder() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE").ok_or("USERPROFILE is not set")?;
    // Notepad's own folder.
    Ok(PathBuf::from(home).join("Documents").join("LyfeOS Notes"))
}

fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { ui::SendMessageW(hwnd, message, wparam, lparam) }
}

fn chosen(list: HWND) -> Option<usize> {
    usize::try_from(send(list, ui::LB_GETCURSEL, 0, 0)).ok()
}

/// Puts names in a list for screen readers. The rows are painted by us.
fn fill(list: HWND, names: impl Iterator<Item = String>, choose: Option<usize>) {
    let top = send(list, ui::LB_GETTOPINDEX, 0, 0).max(0) as usize;
    send(list, ui::WM_SETREDRAW, 0, 0);
    send(list, ui::LB_RESETCONTENT, 0, 0);
    for name in names {
        send(
            list,
            ui::LB_ADDSTRING,
            0,
            win32::wide(&name).as_ptr() as isize,
        );
    }
    if let Some(index) = choose {
        send(list, ui::LB_SETCURSEL, index, 0);
    }
    send(list, ui::LB_SETTOPINDEX, top, 0);
    send(list, ui::WM_SETREDRAW, 1, 0);
    win32::invalidate_tree(list);
}

/// Helper owns the hotkeys, so it has to look again.
fn tell_helper() {
    unsafe {
        let helper = ui::FindWindowW(win32::wide("LyfeOS.Helper.Window").as_ptr(), null());
        let news = ui::RegisterWindowMessageW(win32::wide("LyfeOS.Helper.Reload").as_ptr());
        if !helper.is_null() && news != 0 {
            ui::PostMessageW(helper, news, 0, 0);
        }
    }
}

fn can_review(one: &Listed) -> bool {
    !one.chat.folder.is_empty() && review_app().is_some()
}

fn parked_text((one, needs): &(Parked, bool)) -> String {
    let ago = since(now().saturating_sub(one.at));
    let state = if *needs {
        "Needs you, parked"
    } else {
        "Parked"
    };
    format!("{}, {state} {ago}", one.title)
}

fn item_text(list: HWND, index: usize) -> String {
    let length = send(list, ui::LB_GETTEXTLEN, index, 0).max(0) as usize;
    let mut text = vec![0_u16; length + 1];
    let length = send(list, ui::LB_GETTEXT, index, text.as_mut_ptr() as isize).max(0) as usize;
    String::from_utf16_lossy(&text[..length.min(text.len())])
}

fn list_box(hwnd: HWND, id: i32, wall: bool) -> HWND {
    let mut style =
        ui::LBS_OWNERDRAWFIXED | ui::LBS_HASSTRINGS | ui::LBS_NOTIFY | ui::LBS_NOINTEGRALHEIGHT;
    if wall {
        style |= ui::LBS_MULTICOLUMN;
    }
    let scroll = if wall { ui::WS_HSCROLL } else { ui::WS_VSCROLL };
    let style = ui::WS_CHILD | ui::WS_TABSTOP | scroll | style as u32;
    let list = win32::control(hwnd, id, "ListBox", "", style, 0, 0, 1, 1);
    if wall {
        unsafe { SetWindowSubclass(list, Some(wall_proc), 0, 0) };
    }
    list
}

/// Names for the apps of a setup, such as "Brave, Code and 2 more".
fn app_names(workspace: &Workspace) -> String {
    let mut names: Vec<String> = Vec::new();
    for rule in &workspace.rules {
        let name = stored(rule).label();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    match &names[..] {
        [] => "No apps".into(),
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, second, third] => format!("{first}, {second} and {third}"),
        [first, second, rest @ ..] => format!("{first}, {second} and {} more", rest.len()),
    }
}

fn stored(rule: &workspaces_core::Rule) -> StoredApp {
    StoredApp {
        exe: rule.exe.clone(),
        app_id: rule.app_id.clone(),
    }
}

impl State {
    fn create(hwnd: HWND) -> Result<Box<Self>, String> {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let button = |id, text: &str| {
            let button = win32::button(hwnd, id, text, 0, 0, 1, 1);
            canvas::watch_mouse(button);
            button
        };
        let line = |id| win32::edit(hwnd, id, "", 0, 0, 1, 1, false, false);
        let mut tab = IDC_TAB - 1;
        // Made in the order that Tab goes through them.
        let state = Box::new(Self {
            hwnd,
            store: SetupStore::new(default_folder()?, notes_folder()?),
            setups: Vec::new(),
            view: View::Wall,
            notice: String::new(),
            filling: false,
            desktop: WindowsDesktop::new(),
            deny: left_alone(),
            history: History::default(),
            asked: None,
            news: channel(),
            icons: RefCell::default(),
            tabs: TABS.map(|(name, _)| {
                tab += 1;
                button(tab, name)
            }),
            wall: Wall {
                list: list_box(hwnd, IDC_WALL, true),
                capture: button(IDC_CAPTURE, "Save open windows"),
                edit: button(IDC_EDIT, "Edit"),
                undo: button(IDC_UNDO, "Undo"),
            },
            editor: Editor {
                name: line(IDC_NAME),
                hotkey: line(IDC_HOTKEY),
                apps: list_box(hwnd, IDC_APPS, false),
                with: line(IDC_WITH),
                take_out: button(IDC_TAKE_OUT, "Take out"),
                left_off: line(IDC_LEFT_OFF),
                note: button(IDC_NOTE, "Open note"),
                extras: win32::page_text(hwnd, IDC_EXTRAS, "", false),
                start: button(IDC_START, "Start its apps when they are closed"),
                tidy: button(IDC_TIDY, "Minimise all other windows"),
                done: button(IDC_DONE, "Done"),
                cancel: button(IDC_CANCEL, "Cancel"),
                again: button(IDC_AGAIN, "Use my open windows"),
                delete: button(IDC_DELETE, "Delete"),
            },
            steps: Steps {
                list: list_box(hwnd, IDC_STEPS, false),
                back: button(IDC_BACK, "Done"),
                retry: button(IDC_RETRY, "Try again"),
            },
            parked: ParkedPage {
                list: list_box(hwnd, IDC_PARKED, true),
                back: button(IDC_UNPARK, "Bring back"),
                park: button(IDC_PARK, "Park a window"),
                view: button(IDC_VIEW, "Keep in view"),
            },
            parked_store: ParkedStore::for_user()?,
            away: Vec::new(),
            pictures: RefCell::new(Pictures::new(hwnd)),
            chats: Chats {
                list: list_box(hwnd, IDC_CHATS, true),
                go: button(IDC_GO, "Go to chat"),
                settle: button(IDC_SETTLE, "Settle"),
                review: button(IDC_REVIEW, "Review changes"),
                undo: button(IDC_UNSETTLE, "Undo"),
                agents: button(IDC_AGENTS, "Agents"),
            },
            agents: Agents {
                agents: [
                    button(IDC_AGENT, Agent::ALL[0].name()),
                    button(IDC_AGENT + 1, Agent::ALL[1].name()),
                ],
                cards: button(IDC_CARDS, "Show a card when a chat needs me"),
                lines: win32::page_text(hwnd, IDC_LINES, "", true),
                done: button(IDC_AGENTS_DONE, "Done"),
            },
            chat_store: ChatStore::for_user()?,
            listed: Vec::new(),
            shown: Vec::new(),
            moved: None,
            links: [Link::Off; 2],
            fonts: Fonts::new(dpi),
            brushes: Brushes::new(),
            dpi,
        });
        if state
            .controls()
            .iter()
            .any(|(_, control)| control.is_null())
        {
            return Err("Windows could not make the window".into());
        }
        state.set_fonts();
        Ok(state)
    }

    /// Every control, with the number of the view it belongs to.
    fn controls(&self) -> [(u8, HWND); 41] {
        let (wall, editor, steps) = (&self.wall, &self.editor, &self.steps);
        let (chats, agents) = (&self.chats, &self.agents);
        [
            (0, wall.list),
            (0, wall.capture),
            (0, wall.edit),
            // Also after opening.
            (3, wall.undo),
            (1, editor.name),
            (1, editor.hotkey),
            (1, editor.apps),
            (1, editor.with),
            (1, editor.take_out),
            (1, editor.left_off),
            (1, editor.note),
            (1, editor.extras),
            (1, editor.start),
            (1, editor.tidy),
            (1, editor.done),
            (1, editor.cancel),
            (1, editor.again),
            (1, editor.delete),
            (2, steps.list),
            (2, steps.back),
            (2, steps.retry),
            // Above the setups and the chats.
            (6, self.tabs[0]),
            (6, self.tabs[1]),
            (6, self.tabs[2]),
            (6, self.tabs[3]),
            (6, self.tabs[4]),
            (7, self.parked.list),
            (7, self.parked.back),
            (7, self.parked.park),
            (7, self.parked.view),
            (4, chats.list),
            (4, chats.go),
            (4, chats.settle),
            (4, chats.review),
            (4, chats.undo),
            (4, chats.agents),
            (5, agents.agents[0]),
            (5, agents.agents[1]),
            (5, agents.cards),
            (5, agents.lines),
            (5, agents.done),
        ]
    }

    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    fn set_fonts(&self) {
        for (_, control) in self.controls() {
            win32::set_font(control, self.fonts.body);
        }
        send(
            self.editor.apps,
            ui::LB_SETITEMHEIGHT,
            0,
            self.px(48) as isize,
        );
        send(
            self.steps.list,
            ui::LB_SETITEMHEIGHT,
            0,
            self.px(ROW) as isize,
        );
    }

    fn refresh_theme(&mut self) {
        self.brushes.refresh();
        let theme = self.brushes.theme();
        canvas::blend_title_bar(self.hwnd, &theme);
        let lists = [self.wall.list, self.editor.apps, self.steps.list];
        let more = [
            self.editor.extras,
            self.chats.list,
            self.agents.lines,
            self.parked.list,
        ];
        for list in lists.into_iter().chain(more) {
            canvas::theme_scroll_bars(list, &theme);
        }
        win32::invalidate_tree(self.hwnd);
    }

    fn say(&mut self, notice: impl Into<String>) {
        self.notice = notice.into();
        unsafe { gdi::InvalidateRect(self.hwnd, null(), 0) };
    }

    fn confirm(&self, question: &str) -> bool {
        let (question, title) = (win32::wide(question), win32::wide("Workspaces"));
        let how = ui::MB_YESNO | ui::MB_ICONWARNING | ui::MB_DEFBUTTON2;
        let answer = unsafe { ui::MessageBoxW(self.hwnd, question.as_ptr(), title.as_ptr(), how) };
        answer == ui::IDYES
    }

    /// Reads the setups again, and keeps `path` chosen.
    fn reload(&mut self, path: Option<PathBuf>) {
        let path = path.or_else(|| {
            let index = chosen(self.wall.list)?;
            Some(self.setups.get(index)?.path.clone())
        });
        match self.store.load() {
            Ok(loaded) => {
                self.setups = loaded.setups;
                if !loaded.problems.is_empty() {
                    self.notice = loaded.problems.join(" ");
                }
            }
            Err(error) => {
                self.setups.clear();
                self.notice = error;
            }
        }
        let index = self
            .setups
            .iter()
            .position(|saved| Some(&saved.path) == path.as_ref());
        let names = self.setups.iter().map(|saved| saved.workspace.name.clone());
        fill(self.wall.list, names, index);
        self.enable();
    }

    fn show(&mut self, view: View) {
        self.view = view;
        let number = match self.view {
            View::Wall => 0,
            View::Edit(_) => 1,
            View::Steps(_) => 2,
            View::Chats(_) => 4,
            View::Agents => 5,
            View::Parked => 7,
        };
        for (of, control) in self.controls() {
            let seen = of == number
                || (of == 3 && matches!(number, 0 | 2))
                || (of == 6 && matches!(number, 0 | 4 | 7));
            // An empty wall shows a picture in place of the list.
            let seen = seen && !(control == self.wall.list && self.setups.is_empty());
            let seen = seen && !(control == self.chats.list && self.shown.is_empty());
            let seen = seen && !(control == self.parked.list && self.away.is_empty());
            let seen = seen && !(control == self.chats.undo && self.moved.is_none());
            let seen = seen && !(control == self.chats.review && review_app().is_none());
            let how = if seen { ui::SW_SHOWNA } else { ui::SW_HIDE };
            unsafe { ui::ShowWindow(control, how) };
        }
        self.enable();
        self.arrange();
        self.place_pictures();
        win32::focus(match self.view {
            View::Wall if self.setups.is_empty() => self.wall.capture,
            View::Wall => self.wall.list,
            View::Edit(_) => self.editor.name,
            View::Steps(_) => self.steps.list,
            View::Chats(_) if self.shown.is_empty() => self.chats.agents,
            View::Chats(_) => self.chats.list,
            View::Agents => self.agents.agents[0],
            View::Parked if self.away.is_empty() => self.parked.park,
            View::Parked => self.parked.list,
        });
    }

    fn enable(&self) {
        let set = |button: HWND, on: bool| unsafe {
            if !on && keys::GetFocus() == button {
                win32::focus(self.hwnd);
            }
            keys::EnableWindow(button, i32::from(on));
        };
        let busy = matches!(&self.view, View::Steps(run) if run.busy);
        set(self.wall.edit, chosen(self.wall.list).is_some());
        set(self.wall.undo, !self.history.is_empty() && !busy);
        set(self.steps.back, !busy);
        set(self.steps.retry, self.failed_step().is_some());
        set(self.parked.back, chosen(self.parked.list).is_some());
        let chat = self.chosen_chat();
        set(self.chats.go, chat.is_some());
        set(self.chats.review, chat.is_some_and(can_review));
        set(
            self.chats.settle,
            chat.is_some_and(|chat| chat.can_settle() || chat.section == Section::Settled),
        );
        // Nothing to change until an app is chosen.
        let app = matches!(self.view, View::Edit(_)) && self.editing_app().is_some();
        for control in [self.editor.with, self.editor.take_out] {
            let how = if app { ui::SW_SHOWNA } else { ui::SW_HIDE };
            unsafe { ui::ShowWindow(control, how) };
        }
        set(
            self.editor.with,
            self.editing_app().is_some_and(|app| app.app_id.is_none()),
        );
    }

    // The wall.

    fn capture(&mut self) {
        let name = free_name(self.setups.iter().map(|saved| saved.workspace.name.clone()));
        let made = capture_current(&self.desktop, &name, &self.deny)
            .and_then(|workspace| self.store.create(&workspace));
        match made {
            Ok(saved) => {
                self.reload(Some(saved.path.clone()));
                self.edit(saved);
                self.say("Saved. Now give it a name.");
            }
            Err(error) => self.say(error),
        }
    }

    fn undo(&mut self) {
        let text = undo_setup(&mut self.desktop, &mut self.history, &self.deny);
        self.enable();
        self.say(text);
    }

    // Opening.

    fn open_named(&mut self) {
        let Some(name) = self.asked.take() else {
            return;
        };
        if matches!(&self.view, View::Steps(run) if run.busy) {
            return;
        }
        if let View::Edit(_) = self.view {
            return self.say("Finish editing first, then open a setup.");
        }
        self.reload(None);
        let wanted = name.trim().to_lowercase();
        let found = self
            .setups
            .iter()
            .position(|saved| saved.workspace.name.to_lowercase() == wanted);
        match found {
            Some(index) => self.open(index),
            None => {
                self.show(View::Wall);
                self.say(format!("There is no setup called \"{name}\"."));
            }
        }
    }

    fn open(&mut self, index: usize) {
        let Some(saved) = self.setups.get(index).cloned() else {
            return;
        };
        let items = open_items(&saved.project, &saved.workspace);
        self.notice = match &saved.left_off {
            Some(note) => format!("You left off at: {}", note.line),
            None => "Opening.".into(),
        };
        let waiting = |item| OpenStep {
            item,
            state: StepState::Waiting,
        };
        self.show(View::Steps(Box::new(Run {
            steps: items.iter().cloned().map(waiting).collect(),
            saved: saved.clone(),
            only: None,
            busy: true,
        })));
        self.fill_steps(None);
        self.enable();
        self.work(saved, items, true);
    }

    fn retry(&mut self) {
        let Some(index) = self.failed_step() else {
            return;
        };
        let View::Steps(run) = &mut self.view else {
            return;
        };
        run.only = Some(index);
        run.busy = true;
        run.steps[index].state = StepState::Waiting;
        let (saved, item) = (run.saved.clone(), run.steps[index].item.clone());
        self.fill_steps(Some(index));
        self.enable();
        win32::focus(self.steps.list);
        self.work(saved, vec![item], false);
    }

    /// Opens in another thread, so that this window stays alive.
    fn work(&self, saved: SavedSetup, items: Vec<OpenItem>, arrange: bool) {
        let (news, deny) = (self.news.0.clone(), self.deny.clone());
        let hwnd = self.hwnd as isize;
        std::thread::spawn(move || {
            let tell = |what: News| unsafe {
                let _ = news.send(what);
                ui::PostMessageW(hwnd as HWND, WM_NEWS, 0, 0);
            };
            let end = Instant::now() + PATIENCE;
            let opening = open_setup(
                &saved.project,
                &saved.workspace,
                items,
                arrange,
                &mut WindowsDesktop::new(),
                &deny,
                &mut WindowsOpener,
                &mut || {
                    std::thread::sleep(Duration::from_millis(250));
                    Instant::now() < end
                },
                &mut |steps| tell(News::Steps(steps.to_vec())),
            );
            tell(News::Done(opening));
        });
    }

    fn hear(&mut self) {
        while let Ok(news) = self.news.1.try_recv() {
            let View::Steps(run) = &mut self.view else {
                continue;
            };
            let mut put = |steps: Vec<OpenStep>| match run.only {
                Some(index) => {
                    if let Some(step) = steps.into_iter().next() {
                        run.steps[index] = step;
                    }
                }
                None => run.steps = steps,
            };
            match news {
                News::Steps(steps) => {
                    put(steps);
                    win32::invalidate_tree(self.steps.list);
                }
                News::Done(result) => {
                    let text = match result {
                        Ok(mut opening) => {
                            if opening.paused.is_none() {
                                put(std::mem::take(&mut opening.steps));
                            }
                            opening.steps = run.steps.clone();
                            self.history.push(std::mem::take(&mut opening.undo));
                            opening_text(&run.saved.workspace.name, &opening)
                        }
                        Err(error) => format!("It stopped: {error}."),
                    };
                    run.busy = false;
                    let failed = |step: &OpenStep| matches!(step.state, StepState::Failed(_));
                    let first = run.steps.iter().position(failed);
                    self.fill_steps(first);
                    self.enable();
                    self.say(text);
                }
            }
        }
    }

    fn fill_steps(&self, choose: Option<usize>) {
        if let View::Steps(run) = &self.view {
            let names = run.steps.iter().map(|step| {
                let (label, state) = (step.label(), state_text(&step.state));
                format!("{label}: {state}")
            });
            fill(self.steps.list, names, choose);
        }
    }

    /// The chosen step, when it failed and nothing is running.
    fn failed_step(&self) -> Option<usize> {
        let View::Steps(run) = &self.view else {
            return None;
        };
        let index = chosen(self.steps.list)?;
        let failed = matches!(run.steps.get(index)?.state, StepState::Failed(_));
        (failed && !run.busy).then_some(index)
    }

    // Chats.

    fn chosen_chat(&self) -> Option<&Listed> {
        let place = self.shown.get(chosen(self.chats.list)?)?;
        self.listed.get(*place)
    }

    /// Reads the chats again. The list stays as it is when nothing changed.
    fn look_at_chats(&mut self) {
        let listed = self.chat_store.load(now(), programs::runs);
        let count = |section| listed.iter().filter(|one| one.section == section).count();
        let waiting = listed.iter().filter(|one| one.needs_you()).count();
        for (tab, (name, kind)) in self.tabs.iter().zip(TABS) {
            let text = match (kind, waiting) {
                (Tab::Parked, _) if !self.away.is_empty() => {
                    format!("{name} {}", self.away.len())
                }
                (Tab::Chats(Section::Chats), 1..) => format!("{name}, {waiting} waiting"),
                (Tab::Chats(Section::Working), _) if count(Section::Working) > 0 => {
                    format!("{name} {}", count(Section::Working))
                }
                _ => name.to_owned(),
            };
            if win32::window_text(*tab) != text {
                win32::set_text(*tab, &text);
                unsafe { gdi::InvalidateRect(*tab, null(), 0) };
                self.arrange_tabs();
            }
        }
        let same = listed == self.listed;
        let key = self.chosen_chat().map(|one| one.chat.key());
        self.listed = listed;
        let View::Chats(section) = self.view else {
            return;
        };
        let shown: Vec<usize> = (0..self.listed.len())
            .filter(|index| self.listed[*index].section == section)
            .collect();
        let was_empty = self.shown.is_empty();
        let changed = !same || shown != self.shown;
        self.shown = shown;
        let label = |index: &usize| {
            let one = &self.listed[*index];
            format!("{}, {}", one.chat.label(), one.status(now()))
        };
        let names: Vec<String> = self.shown.iter().map(label).collect();
        // The words change with time too, such as "3 min ago".
        let known = send(self.chats.list, ui::LB_GETCOUNT, 0, 0) == names.len() as isize
            && names
                .iter()
                .enumerate()
                .all(|(index, name)| *name == item_text(self.chats.list, index));
        if changed || !known {
            let place = |index: &usize| Some(self.listed[*index].chat.key()) == key;
            let choose = self.shown.iter().position(place);
            fill(self.chats.list, names.into_iter(), choose);
            self.enable();
        }
        if was_empty != self.shown.is_empty() {
            let how = if was_empty {
                ui::SW_SHOWNA
            } else {
                ui::SW_HIDE
            };
            unsafe { ui::ShowWindow(self.chats.list, how) };
            win32::invalidate_tree(self.hwnd);
        }
    }

    fn open_tab(&mut self, index: usize) {
        self.notice.clear();
        self.forget_move();
        match TABS[index].1 {
            Tab::Setups => {
                self.reload(None);
                self.show(View::Wall);
            }
            Tab::Parked => self.show_parked(),
            Tab::Chats(section) => self.show_chats(section),
        }
        // The arrow keys and Enter go on from the tab that was pressed.
        win32::focus(self.tabs[index]);
    }

    fn show_chats(&mut self, section: Section) {
        self.view = View::Chats(section);
        send(self.chats.list, ui::LB_SETCURSEL, usize::MAX, 0);
        let settled = section == Section::Settled;
        let text = if settled { "Bring back" } else { "Settle" };
        win32::set_text(self.chats.settle, text);
        self.look_at_chats();
        self.show(View::Chats(section));
    }

    fn go_to_chat(&mut self) {
        let Some(one) = self.chosen_chat().cloned() else {
            return;
        };
        match programs::go_to(&one.chat, one.open) {
            Ok(()) if one.open => self.say(""),
            Ok(()) => self.say(format!("Opening it again in {}.", one.chat.project())),
            Err(error) => self.say(error),
        }
    }

    /// What changed in the chat's folder, in the Review app.
    fn review(&mut self) {
        let Some(one) = self.chosen_chat() else {
            return;
        };
        match review_folder(std::path::Path::new(&one.chat.folder)) {
            Ok(()) => self.say(""),
            Err(error) => self.say(format!("Review did not open: {error}.")),
        }
    }

    fn settle(&mut self) {
        let Some(one) = self.chosen_chat().cloned() else {
            return;
        };
        let settled = one.section != Section::Settled;
        if settled && !one.can_settle() {
            return self.say("This one is still busy or waits for you.");
        }
        self.move_chat(one, settled);
    }

    fn move_chat(&mut self, one: Listed, settled: bool) {
        match self.chat_store.settle(&one.chat, settled, now()) {
            Ok(()) => {
                let label = one.chat.label();
                self.notice = if settled {
                    format!("Settled \"{label}\". It comes back when something happens in it.")
                } else {
                    format!("\"{label}\" is back in Chats.")
                };
                self.moved = Some((one, settled));
                self.look_at_chats();
                unsafe {
                    ui::ShowWindow(self.chats.undo, ui::SW_SHOWNA);
                    ui::SetTimer(self.hwnd, TIMER_UNDO, 5000, None);
                }
                self.enable();
                win32::invalidate_tree(self.hwnd);
            }
            Err(error) => self.say(error),
        }
    }

    fn undo_move(&mut self) {
        if let Some((one, settled)) = self.moved.take() {
            let done = self.chat_store.settle(&one.chat, !settled, now());
            self.forget_move();
            self.look_at_chats();
            self.say(done.map_or_else(|error| error, |()| "It is back where it was.".into()));
        }
    }

    fn forget_move(&mut self) {
        self.moved = None;
        unsafe {
            ui::KillTimer(self.hwnd, TIMER_UNDO);
            if keys::GetFocus() == self.chats.undo {
                win32::focus(self.chats.list);
            }
            ui::ShowWindow(self.chats.undo, ui::SW_HIDE);
        }
    }

    // Parked windows.

    fn show_parked(&mut self) {
        // What is being edited or opened now comes first.
        if matches!(self.view, View::Edit(_)) || matches!(&self.view, View::Steps(run) if run.busy)
        {
            return;
        }
        self.forget_move();
        self.notice.clear();
        self.view = View::Parked;
        send(self.parked.list, ui::LB_SETCURSEL, 0, 0);
        self.look_at_parked();
        self.show(View::Parked);
    }

    /// Reads which windows are parked. The list stays when nothing changed.
    fn look_at_parked(&mut self) {
        let chats = &self.listed;
        let needs = |parked: &Parked| {
            let its = |one: &Listed| one.needs_you() && one.chat.window as u64 == parked.window;
            chats.iter().any(its)
        };
        let all = self.parked_store.load(programs::still_parked);
        let mut away: Vec<(Parked, bool)> = all
            .into_iter()
            .map(|one| (needs(&one), one))
            .map(|(needs, one)| (one, needs))
            .collect();
        // The ones that need you first.
        away.sort_by_key(|(_, needs)| !needs);
        let names: Vec<String> = away.iter().map(parked_text).collect();
        let was_empty = self.away.is_empty();
        let list = self.parked.list;
        let same = away == self.away
            && send(list, ui::LB_GETCOUNT, 0, 0) == names.len() as isize
            && (names.iter().enumerate()).all(|(index, name)| *name == item_text(list, index));
        if same {
            return;
        }
        let key = chosen(list).and_then(|index| Some(self.away.get(index)?.0.window));
        let choose = away.iter().position(|(one, _)| Some(one.window) == key);
        self.away = away;
        let first = (!self.away.is_empty()).then_some(0);
        fill(list, names.into_iter(), choose.or(first));
        self.enable();
        if matches!(self.view, View::Parked) {
            if was_empty != self.away.is_empty() {
                let how = if was_empty {
                    ui::SW_SHOWNA
                } else {
                    ui::SW_HIDE
                };
                unsafe { ui::ShowWindow(list, how) };
                win32::invalidate_tree(self.hwnd);
            }
            self.place_pictures();
        }
    }

    fn unpark(&mut self) {
        let Some((one, _)) = chosen(self.parked.list).and_then(|index| self.away.get(index)) else {
            return;
        };
        let window = one.window;
        let done = programs::bring_forward(window as i64);
        if done.is_ok() {
            self.parked_store.forget(window);
        }
        self.look_at_parked();
        self.say(done.err().unwrap_or_default());
    }

    /// Asks for a window with a menu above this button.
    fn ask_window(&mut self, button: HWND) -> Option<WindowId> {
        let windows = match choices(&self.desktop, &self.deny) {
            Ok(windows) if windows.is_empty() => {
                self.say("There is no other window open now.");
                return None;
            }
            Ok(windows) => windows,
            Err(error) => {
                self.say(error);
                return None;
            }
        };
        let picked = unsafe {
            let menu = ui::CreatePopupMenu();
            for (index, window) in windows.iter().enumerate() {
                let title: String = window.title.chars().take(70).collect();
                // One & would underline the next letter.
                let title = win32::wide(&title.replace('&', "&&"));
                ui::AppendMenuW(menu, ui::MF_STRING, index + 1, title.as_ptr());
            }
            let mut at = RECT::default();
            ui::GetWindowRect(button, &mut at);
            let how = ui::TPM_RETURNCMD | ui::TPM_NONOTIFY | ui::TPM_BOTTOMALIGN;
            let top = at.top - self.px(4);
            let picked = ui::TrackPopupMenu(menu, how, at.left, top, 0, self.hwnd, null());
            ui::DestroyMenu(menu);
            picked as usize
        };
        Some(windows.get(picked.checked_sub(1)?)?.id)
    }

    fn park_one(&mut self) {
        if let Some(id) = self.ask_window(self.parked.park) {
            let done = park(&self.desktop, &self.deny, &self.parked_store, id);
            self.say(done.err().unwrap_or_default());
        }
    }

    fn view_one(&mut self) {
        if let Some(id) = self.ask_window(self.parked.view) {
            let own = std::env::current_exe().map_err(|error| error.to_string());
            let done = own.and_then(|own| {
                let mut view = std::process::Command::new(own);
                let started = view.args(["--view", &id.0.to_string()]).spawn();
                started.map_err(|error| error.to_string())
            });
            self.say(match done {
                Ok(_) => {
                    "It stays on top in a small window. Click that to go to the real one.".into()
                }
                Err(error) => format!("It did not open: {error}"),
            });
        }
    }

    /// Live pictures on the cards that show, and none anywhere else.
    fn place_pictures(&self) {
        let mut places = Vec::new();
        if matches!(self.view, View::Parked) {
            let list = self.parked.list;
            let mut room = RECT::default();
            unsafe { ui::GetClientRect(list, &mut room) };
            for (index, (one, _)) in self.away.iter().enumerate() {
                let mut item = RECT::default();
                send(list, ui::LB_GETITEMRECT, index, &raw mut item as isize);
                let whole = item.left >= room.left
                    && item.right <= room.right
                    && item.bottom <= room.bottom;
                if whole {
                    let mut picture = self.picture_room(item);
                    unsafe {
                        let points = (&raw mut picture).cast();
                        gdi::MapWindowPoints(list, self.hwnd, points, 2);
                    }
                    places.push((one.window, picture));
                }
            }
        }
        self.pictures.borrow_mut().show(&places, self.px(80));
    }

    /// The part of a parked card that holds the picture.
    fn picture_room(&self, item: RECT) -> RECT {
        let inner = inset(item, self.px(6 + 12));
        RECT {
            bottom: inner.bottom - self.px(52),
            ..inner
        }
    }

    // Agents.

    fn show_agents(&mut self) {
        self.read_links();
        let hook = programs::hook_path(&self.chat_store);
        let mut text = String::new();
        for agent in Agent::ALL {
            let file = settings_file(agent).unwrap_or_default();
            let line = shown_line(agent, &hook);
            text += &format!("{}: {}\r\n{line}\r\n\r\n", agent.name(), file.display());
        }
        win32::set_text(self.agents.lines, text.trim_end());
        self.notice.clear();
        self.show(View::Agents);
    }

    fn read_links(&mut self) {
        self.links = Agent::ALL.map(|agent| {
            let file = settings_file(agent);
            file.map_or(Link::Off, |file| linked(&file))
        });
    }

    fn flip_agent(&mut self, index: usize) {
        let agent = Agent::ALL[index];
        let on = self.links[index] == Link::Off;
        let done = settings_file(agent).and_then(|file| {
            let hook = on.then(|| programs::place_hook(&self.chat_store));
            set(&file, agent, hook.transpose()?.as_deref())
        });
        self.read_links();
        let name = agent.name();
        let text = match (done, agent, self.links[index]) {
            (Err(error), ..) => format!("Nothing changed for {name}: {error}."),
            (_, _, Link::Off) => format!("{name} is off, and its line is gone from the file."),
            (_, _, Link::Blocked) => {
                format!("The line is there, but {name} has disableAllHooks in its settings.")
            }
            (_, Agent::Codex, _) => {
                "One more step: type /hooks in Codex and trust the new line.".into()
            }
            (_, Agent::Claude, _) => {
                "On. A chat shows up here after your next message in it.".into()
            }
        };
        self.say(text);
        win32::invalidate_tree(self.hwnd);
    }

    fn flip_cards(&mut self) {
        let on = !self.chat_store.cards();
        match self.chat_store.set_cards(on) {
            Ok(()) => self.say(""),
            Err(error) => self.say(error),
        }
        win32::invalidate_tree(self.hwnd);
    }

    // Editing.

    fn edit(&mut self, saved: SavedSetup) {
        self.filling = true;
        let editor = &self.editor;
        win32::set_text(editor.name, &saved.workspace.name);
        let hotkey = saved.workspace.hotkey.as_deref().unwrap_or_default();
        win32::set_text(editor.hotkey, hotkey);
        let line = saved.left_off.as_ref().map_or("", |note| &note.line);
        win32::set_text(editor.left_off, line);
        let extras = saved.project.pages.iter().chain(&saved.project.folders);
        let extras: Vec<&str> = extras.map(String::as_str).collect();
        win32::set_text(editor.extras, &extras.join("\r\n"));
        win32::set_text(editor.with, "");
        self.notice.clear();
        self.show(View::Edit(Box::new(saved)));
        self.fill_apps(None);
        send(self.editor.name, controls::EM_SETSEL, 0, -1);
        self.filling = false;
    }

    fn edit_chosen(&mut self) {
        let saved = chosen(self.wall.list).and_then(|index| self.setups.get(index));
        if let Some(saved) = saved.cloned() {
            self.edit(saved);
        }
    }

    fn fill_apps(&self, choose: Option<usize>) {
        if let View::Edit(saved) = &self.view {
            let rules = saved.workspace.rules.iter();
            let names = rules.map(|rule| stored(rule).label());
            fill(self.editor.apps, names, choose);
        }
        self.enable();
        win32::invalidate_tree(self.hwnd);
    }

    fn editing_app(&self) -> Option<StoredApp> {
        let View::Edit(saved) = &self.view else {
            return None;
        };
        let rule = saved.workspace.rules.get(chosen(self.editor.apps)?)?;
        Some(stored(rule))
    }

    fn choose_app(&mut self) {
        let app = self.editing_app();
        let View::Edit(saved) = &self.view else {
            return;
        };
        let with = app.and_then(|app| saved.project.open_with.get(app.file_name()));
        self.filling = true;
        win32::set_text(self.editor.with, with.map_or("", String::as_str));
        self.filling = false;
        self.enable();
        unsafe { gdi::InvalidateRect(self.hwnd, null(), 0) };
    }

    fn change_with(&mut self) {
        let Some(app) = self.editing_app() else {
            return;
        };
        let text = win32::window_text(self.editor.with);
        let text = text.trim().trim_matches('"').trim().to_owned();
        if let View::Edit(saved) = &mut self.view {
            let name = app.file_name().to_owned();
            if text.is_empty() {
                saved.project.open_with.remove(&name);
            } else {
                saved.project.open_with.insert(name, text);
            }
        }
        win32::invalidate_tree(self.editor.apps);
    }

    fn take_out(&mut self) {
        let Some(index) = chosen(self.editor.apps) else {
            return;
        };
        if let View::Edit(saved) = &mut self.view {
            if index < saved.workspace.rules.len() {
                saved.workspace.rules.remove(index);
            }
            let left = saved.workspace.rules.len();
            let next = (left > 0).then(|| index.min(left - 1));
            self.fill_apps(next);
            self.choose_app();
            win32::focus(self.editor.apps);
        }
    }

    fn use_open_windows(&mut self) {
        let View::Edit(saved) = &mut self.view else {
            return;
        };
        match capture_current(&self.desktop, &saved.workspace.name, &self.deny) {
            Ok(now) => {
                saved.workspace.monitors = now.monitors;
                saved.workspace.rules = now.rules;
                self.fill_apps(None);
                self.choose_app();
                self.say("These are your open windows. Press Done to keep them.");
            }
            Err(error) => self.say(error),
        }
    }

    /// Saves what is on the page. Whether it worked.
    fn save_edits(&mut self) -> bool {
        let result = self.try_save();
        match result {
            Ok(()) => true,
            Err(error) => {
                self.say(error);
                false
            }
        }
    }

    fn try_save(&mut self) -> Result<(), String> {
        let View::Edit(saved) = &mut self.view else {
            return Ok(());
        };
        let (pages, folders) = sort_extras(&win32::window_text(self.editor.extras))?;
        saved.workspace.name = win32::window_text(self.editor.name);
        let hotkey = win32::window_text(self.editor.hotkey).trim().to_owned();
        saved.workspace.hotkey = (!hotkey.is_empty()).then_some(hotkey);
        saved.project.pages = pages;
        saved.project.folders = folders;
        self.store.save(saved)?;
        let line = win32::window_text(self.editor.left_off);
        let old = saved.left_off.as_ref().map_or("", |note| &note.line);
        if line.trim() != old {
            self.store.leave_off(saved, &line)?;
            self.store.save(saved)?;
        }
        tell_helper();
        Ok(())
    }

    fn done(&mut self) {
        if !self.save_edits() {
            return;
        }
        if let View::Edit(saved) = &self.view {
            let (path, name) = (saved.path.clone(), saved.workspace.name.clone());
            self.notice = format!("Saved {name}.");
            self.reload(Some(path));
            self.show(View::Wall);
        }
    }

    fn open_note(&mut self) {
        let View::Edit(saved) = &mut self.view else {
            return;
        };
        let line = win32::window_text(self.editor.left_off);
        let opened = self.store.leave_off(saved, &line).and_then(|path| {
            // So the setup knows its new note, whatever is pressed next.
            self.store.save(saved)?;
            open_path(&path)
        });
        match opened {
            Ok(()) => self.say("Your note is open. Its first line shows on the card."),
            Err(error) => self.say(format!("The note did not open: {error}.")),
        }
    }

    fn delete(&mut self) {
        let View::Edit(saved) = &self.view else {
            return;
        };
        let name = saved.workspace.name.clone();
        let saved = saved.clone();
        if !self.confirm(&format!("Delete {name}? Its note and your windows stay.")) {
            return;
        }
        match self.store.delete(&saved) {
            Ok(()) => {
                tell_helper();
                self.notice = format!("Deleted {name}.");
                self.reload(None);
                self.show(View::Wall);
            }
            Err(error) => self.say(error),
        }
    }

    fn flip(&mut self, id: i32) {
        if let View::Edit(saved) = &mut self.view {
            let project = &mut saved.project;
            if id == IDC_START {
                project.start_apps = !project.start_apps;
            } else {
                project.tidy = !project.tidy;
            }
            win32::invalidate_tree(self.hwnd);
        }
    }

    fn command(&mut self, mut id: i32, notice: u32) {
        if self.filling {
            return;
        }
        if id == ui::IDOK {
            // Enter: presses the button it is on, or does what the page is for.
            let focus = unsafe { ui::GetDlgCtrlID(keys::GetFocus()) };
            id = match (&self.view, focus) {
                (_, IDC_WALL) => match chosen(self.wall.list) {
                    Some(index) => return self.open(index),
                    None => return,
                },
                (_, IDC_STEPS) => IDC_RETRY,
                (_, IDC_CHATS) => IDC_GO,
                (_, IDC_PARKED) => IDC_UNPARK,
                (_, IDC_NAME | IDC_HOTKEY | IDC_WITH | IDC_LEFT_OFF | IDC_APPS) => IDC_DONE,
                (_, other) => other,
            };
        }
        match id {
            ui::IDCANCEL if matches!(self.view, View::Edit(_)) => self.command(IDC_CANCEL, 0),
            ui::IDCANCEL if matches!(self.view, View::Steps(_)) => self.command(IDC_BACK, 0),
            ui::IDCANCEL if matches!(self.view, View::Agents) => self.show_chats(Section::Chats),
            IDC_WALL if notice == ui::LBN_SELCHANGE => self.enable(),
            IDC_TAB..=IDC_LAST_TAB => self.open_tab((id - IDC_TAB) as usize),
            IDC_CHATS if notice == ui::LBN_SELCHANGE => self.enable(),
            IDC_PARKED if notice == ui::LBN_SELCHANGE => self.enable(),
            IDC_UNPARK => self.unpark(),
            IDC_PARK => self.park_one(),
            IDC_VIEW => self.view_one(),
            IDC_GO => self.go_to_chat(),
            IDC_SETTLE => self.settle(),
            IDC_REVIEW => self.review(),
            IDC_UNSETTLE => self.undo_move(),
            IDC_AGENTS => self.show_agents(),
            IDC_AGENT..IDC_CARDS => self.flip_agent((id - IDC_AGENT) as usize),
            IDC_CARDS => self.flip_cards(),
            IDC_AGENTS_DONE => {
                self.notice.clear();
                self.show_chats(Section::Chats);
            }
            IDC_CAPTURE => self.capture(),
            IDC_EDIT => self.edit_chosen(),
            IDC_UNDO => self.undo(),
            IDC_APPS if notice == ui::LBN_SELCHANGE => self.choose_app(),
            IDC_WITH if notice == ui::EN_CHANGE => self.change_with(),
            IDC_EXTRAS if notice == ui::EN_CHANGE => self.fit_scroll_bar(),
            IDC_TAKE_OUT => self.take_out(),
            IDC_NOTE => self.open_note(),
            IDC_START | IDC_TIDY => self.flip(id),
            IDC_DONE => self.done(),
            IDC_AGAIN => self.use_open_windows(),
            IDC_DELETE => self.delete(),
            IDC_CANCEL => {
                self.notice.clear();
                self.reload(None);
                self.show(View::Wall);
            }
            IDC_STEPS if notice == ui::LBN_SELCHANGE => self.enable(),
            IDC_STEPS if notice == ui::LBN_DBLCLK => self.retry(),
            IDC_RETRY => self.retry(),
            IDC_BACK if !matches!(&self.view, View::Steps(run) if run.busy) => {
                self.notice.clear();
                self.reload(None);
                self.show(View::Wall);
            }
            _ => {}
        }
    }

    // Where everything goes.

    fn client(&self) -> RECT {
        let mut client = RECT::default();
        unsafe { ui::GetClientRect(self.hwnd, &mut client) };
        client
    }

    /// The part between the title and the buttons.
    fn page(&self) -> RECT {
        let client = self.client();
        RECT {
            left: self.px(EDGE),
            top: self.px(EDGE + 72),
            right: client.right - self.px(EDGE),
            bottom: client.bottom - self.px(EDGE + 40 + 20),
        }
    }

    /// The two halves of the edit page: the windows, and all else.
    fn halves(&self) -> (RECT, RECT) {
        let page = self.page();
        let middle = (page.left + page.right) / 2;
        let gap = self.px(14);
        (
            RECT {
                right: middle - gap,
                ..page
            },
            RECT {
                left: middle + gap,
                ..page
            },
        )
    }

    fn map_height(&self) -> i32 {
        let (left, _) = self.halves();
        ((left.bottom - left.top) * 2 / 5).min(self.px(220))
    }

    /// Pills as wide as their words.
    fn arrange_tabs(&self) {
        let mut left = self.px(EDGE);
        for tab in self.tabs {
            let text = win32::window_text(tab);
            let width = self.words_width(&text) + self.px(32);
            unsafe { ui::MoveWindow(tab, left, self.px(EDGE + 2), width, self.px(36), 1) };
            left += width + self.px(6);
        }
    }

    fn words_width(&self, text: &str) -> i32 {
        let text = win32::wide(text);
        let mut size = Default::default();
        unsafe {
            let hdc = gdi::GetDC(self.hwnd);
            gdi::SelectObject(hdc, self.fonts.body);
            gdi::GetTextExtentPoint32W(hdc, text.as_ptr(), text.len() as i32 - 1, &mut size);
            gdi::ReleaseDC(self.hwnd, hdc);
        }
        size.cx
    }

    /// Whole cards only, sharing what is left over.
    fn arrange_wall(&self, list: HWND) {
        let page = self.page();
        let around = self.px(6);
        let width = page.right - page.left + 2 * around;
        let height = page.bottom - page.top;
        unsafe { ui::MoveWindow(list, page.left - around, page.top, width, height, 0) };
        let columns = (width / self.px(CARD.0)).max(1);
        send(list, ui::LB_SETCOLUMNWIDTH, (width / columns) as usize, 0);
    }

    fn arrange(&self) {
        let px = |value| self.px(value);
        let place = |child, left: i32, top: i32, width: i32, height: i32| unsafe {
            ui::MoveWindow(child, left, top, width.max(1), height.max(1), 0);
        };
        let client = self.client();
        let (edge, right) = (px(EDGE), client.right - px(EDGE));
        let bottom = client.bottom - px(EDGE) - px(40);
        // From one side of the bottom row, in order.
        let row = |buttons: &[(HWND, i32)], from_right: bool| {
            let mut x = if from_right { right } else { edge };
            for (button, width) in buttons {
                let width = px(*width);
                let left = if from_right { x - width } else { x };
                place(*button, left, bottom, width, px(40));
                x += if from_right { -1 } else { 1 } * (width + px(8));
            }
        };
        row(&[(self.wall.undo, 84)], true);
        match self.view {
            View::Wall => {
                self.arrange_tabs();
                self.arrange_wall(self.wall.list);
                row(&[(self.wall.capture, 168), (self.wall.edit, 84)], false);
            }
            View::Edit(_) => {
                let editor = &self.editor;
                let hotkey = right - px(150);
                place(editor.name, edge, edge, hotkey - px(8) - edge, px(40));
                place(editor.hotkey, hotkey, edge, px(150), px(40));
                let (half, other) = self.halves();
                let width = half.right - half.left;
                let field = half.bottom - px(40);
                let top = half.top + self.map_height() + px(12);
                place(editor.apps, half.left, top, width, field - px(28) - top);
                place(editor.with, half.left, field, width - px(104), px(40));
                place(editor.take_out, half.right - px(96), field, px(96), px(40));
                let width = other.right - other.left;
                let mut top = other.top + px(24);
                place(editor.left_off, other.left, top, width - px(116), px(40));
                place(editor.note, other.right - px(108), top, px(108), px(40));
                top += px(40 + 16 + 24);
                let switches = other.bottom - px(88);
                let (inner, height) = (px(12), switches - px(12) - top);
                place(
                    editor.extras,
                    other.left + inner,
                    top + px(8),
                    width - inner - px(4),
                    height - px(16),
                );
                self.fit_scroll_bar();
                place(editor.start, other.left, switches, width, px(44));
                place(editor.tidy, other.left, switches + px(44), width, px(44));
                row(&[(editor.done, 96), (editor.cancel, 84)], false);
                row(&[(editor.delete, 84), (editor.again, 176)], true);
            }
            View::Steps(_) => {
                let page = self.page();
                let (width, height) = (page.right - page.left, page.bottom - page.top);
                place(self.steps.list, page.left, page.top, width, height);
                row(&[(self.steps.back, 96), (self.steps.retry, 104)], false);
            }
            View::Parked => {
                let parked = &self.parked;
                self.arrange_tabs();
                self.arrange_wall(parked.list);
                row(&[(parked.back, 112), (parked.park, 136)], false);
                row(&[(parked.view, 124)], true);
            }
            View::Chats(_) => {
                let chats = &self.chats;
                self.arrange_tabs();
                self.arrange_wall(chats.list);
                row(
                    &[(chats.go, 112), (chats.settle, 104), (chats.review, 144)],
                    false,
                );
                row(&[(chats.agents, 84), (chats.undo, 84)], true);
            }
            View::Agents => {
                let (half, other) = self.halves();
                let width = half.right - half.left;
                let switches = [self.agents.agents[0], self.agents.agents[1]];
                for (index, switch) in switches.into_iter().chain([self.agents.cards]).enumerate() {
                    // The cards are about both, so they stand apart.
                    let apart = if index == 2 { px(16) } else { 0 };
                    let top = half.top + index as i32 * px(56) + apart;
                    place(switch, half.left, top, width, px(48));
                }
                let paper = inset(self.lines_paper(other), px(12));
                let (width, height) = (paper.right - paper.left, paper.bottom - paper.top);
                place(
                    self.agents.lines,
                    paper.left,
                    paper.top,
                    width + px(8),
                    height,
                );
                self.fit_scroll_bar();
                row(&[(self.agents.done, 96)], false);
            }
        }
        win32::invalidate_tree(self.hwnd);
    }

    fn lines_paper(&self, half: RECT) -> RECT {
        RECT {
            top: half.top + self.px(24),
            ..half
        }
    }

    /// A scroll bar only when there are more lines than fit.
    fn fit_scroll_bar(&self) {
        let extras = match self.view {
            View::Agents => self.agents.lines,
            _ => self.editor.extras,
        };
        let lines = send(extras, controls::EM_GETLINECOUNT, 0, 0) as i32;
        let mut room = RECT::default();
        unsafe {
            ui::GetClientRect(extras, &mut room);
            let long = lines * self.px(20) > room.bottom;
            controls::ShowScrollBar(extras, ui::SB_VERT, i32::from(long));
        }
    }

    // Painting.

    fn paint(&self, canvas: &mut Canvas) {
        let theme = canvas.theme;
        let px = |value| self.px(value);
        canvas.fill(canvas.all, theme.background);
        let line = |top: i32, height: i32| RECT {
            left: px(EDGE),
            top: px(top),
            right: canvas.all.right - px(EDGE),
            bottom: px(top + height),
        };
        let (title, below) = (line(EDGE, 40), line(EDGE + 42, 22));
        match &self.view {
            // The tabs are the title.
            View::Wall | View::Chats(_) | View::Parked => {}
            View::Agents => {
                canvas.text("Agents", title, self.fonts.title, theme.text, LEFT);
                self.paint_agents(canvas);
            }
            View::Steps(run) => {
                let name = &run.saved.workspace.name;
                canvas.text(name, title, self.fonts.title, theme.text, LEFT);
            }
            View::Edit(saved) => self.paint_edit(canvas, saved),
        }
        let notice = match (&self.view, self.notice.as_str()) {
            (View::Wall, "") if !self.setups.is_empty() => {
                "Click a setup to open it. The dots on a card are for changing it."
            }
            (View::Chats(section), "") if !self.shown.is_empty() => match section {
                Section::Chats => "Your turn. Click a chat to go to it, or its tick to settle it.",
                Section::Working => "These are running now. They move to Chats when they are done.",
                Section::Settled => "Out of the way. Click one to go back to it.",
            },
            (View::Parked, "") if !self.away.is_empty() => {
                "Click a window to bring it back to its place. They are on the taskbar too."
            }
            (View::Agents, "") => "Turn on the agents whose chats you want to see here.",
            (_, notice) => notice,
        };
        let mut below = below;
        if matches!(self.view, View::Edit(_)) {
            let hint = "Hotkey, such as Ctrl+Alt+1";
            canvas.text(hint, below, self.fonts.small, theme.text_muted, RIGHT);
            below.right -= canvas.text_width(hint, self.fonts.small) + px(12);
        }
        canvas.text(notice, below, self.fonts.body, theme.text_muted, LEFT);
        if matches!(self.view, View::Wall) && self.setups.is_empty() {
            let words = (
                "No setups yet",
                "Put your windows where you like them, then press Save open windows.",
            );
            canvas.empty_state(self.page(), words, self.fonts.title, self.fonts.body);
        }
        if matches!(self.view, View::Parked) && self.away.is_empty() {
            let words = (
                "Nothing is parked",
                "Press Ctrl+Alt+Down in any window to set it aside, while Helper runs.",
            );
            canvas.empty_state(self.page(), words, self.fonts.title, self.fonts.body);
        }
        if let (View::Chats(section), true) = (&self.view, self.shown.is_empty()) {
            let words = match section {
                Section::Chats if self.listed.is_empty() => (
                    "No chats yet",
                    "Press Agents and turn on Claude Code or Codex. Then their chats show up here.",
                ),
                Section::Chats => ("Nothing waits for you", "Finished chats show up here."),
                Section::Working => (
                    "Nothing is running",
                    "A chat is here while its agent works.",
                ),
                Section::Settled => (
                    "Nothing is settled",
                    "Settle a finished chat to put it here. After 7 quiet days it goes by itself.",
                ),
            };
            canvas.empty_state(self.page(), words, self.fonts.title, self.fonts.body);
        }
    }

    fn paint_agents(&self, canvas: &mut Canvas) {
        let theme = canvas.theme;
        let (half, other) = self.halves();
        let label = RECT {
            bottom: other.top + self.px(20),
            ..other
        };
        let what = "What a switch adds, and to which file";
        canvas.text(what, label, self.fonts.small, theme.text_muted, LEFT);
        let paper = self.lines_paper(other);
        let radius = self.px(Metrics::standard().radius);
        canvas.boxed(
            paper,
            radius,
            self.px(1),
            theme.surface_raised,
            theme.border,
        );
        let words = RECT {
            top: half.top + self.px(3 * 56 + 28),
            left: half.left + self.px(8),
            ..half
        };
        let promise = "This window only watches. It never answers or approves for you.\r\n\r\n\
            Kept on this PC, for 30 days: the first line you typed, what it asks and its folder. \
            Commands and answers are not kept.\r\n\r\n\
            Turn an agent off here before you uninstall Workspaces.";
        canvas.lines(promise, words, self.fonts.small, theme.text_muted);
    }

    fn paint_edit(&self, canvas: &mut Canvas, saved: &SavedSetup) {
        let theme = canvas.theme;
        let px = |value| self.px(value);
        let (half, other) = self.halves();
        let map = RECT {
            bottom: half.top + self.map_height(),
            ..half
        };
        let color = self.color_of(saved);
        canvas.pastel(map, 20, color);
        self.paint_map(
            canvas,
            inset(map, px(14)),
            &saved.workspace,
            color,
            chosen(self.editor.apps),
        );
        let label = |canvas: &mut Canvas, text: &str, half: RECT, top: i32| {
            let rect = RECT {
                top,
                bottom: top + px(20),
                ..half
            };
            canvas.text(text, rect, self.fonts.small, theme.text_muted, LEFT);
        };
        let with = match self.editing_app() {
            None => "Choose an app to change it".into(),
            Some(app) if app.app_id.is_some() => format!("{} opens on its own", app.label()),
            Some(app) => format!("{} opens with this file, folder or web page", app.label()),
        };
        label(canvas, &with, half, half.bottom - px(62));
        label(canvas, "Where I left off", other, other.top);
        let extras = other.top + px(24 + 40 + 16);
        let also = "Also open: web pages, folders and files, one on each line";
        label(canvas, also, other, extras);
        let paper = RECT {
            top: extras + px(24),
            bottom: other.bottom - px(88 + 12),
            ..other
        };
        let (radius, line) = (px(Metrics::standard().radius), px(1));
        canvas.boxed(paper, radius, line, theme.surface_raised, theme.border);
    }

    fn color_of(&self, saved: &SavedSetup) -> &'static str {
        let index = self
            .setups
            .iter()
            .position(|other| other.path == saved.path);
        PASTELS[index.unwrap_or(0) % PASTELS.len()]
    }

    /// The screens with their windows, and each app's icon in its place.
    fn paint_map(
        &self,
        canvas: &mut Canvas,
        room: RECT,
        workspace: &Workspace,
        color: &str,
        strong: Option<usize>,
    ) {
        let map = layout_map(workspace);
        let (width, height) = (map.bounds.width().max(1), map.bounds.height().max(1));
        let (wide, tall) = (room.right - room.left, room.bottom - room.top);
        let ratio = f64::min(
            f64::from(wide) / f64::from(width),
            f64::from(tall) / f64::from(height),
        );
        let size = |value: i32| (f64::from(value) * ratio).round() as i32;
        let left = room.left + (wide - size(width)) / 2;
        let top = room.top + (tall - size(height)) / 2;
        let place = |rect: &workspaces_core::Rect| RECT {
            left: left + size(rect.left - map.bounds.left),
            top: top + size(rect.top - map.bounds.top),
            right: left + size(rect.right - map.bounds.left),
            bottom: top + size(rect.bottom - map.bounds.top),
        };
        let theme = canvas.theme;
        let plain = theme.name == "high-contrast";
        let (paper, ink) = (palette(color), palette("ink"));
        let white = palette("paper");
        let (screen, edge, words) = if plain {
            (theme.background, theme.border, theme.text)
        } else {
            (mix(paper, ink, 0.12), mix(paper, ink, 0.34), ink)
        };
        let one = canvas.px(1);
        for area in &map.screens {
            // A thin gap, so that two screens stay apart.
            canvas.round(inset(place(area), one), 7 * one, screen);
        }
        for (window, rule) in map.windows.iter().zip(&map.rules) {
            let rect = inset(place(window), 3 * one);
            if rect.right - rect.left < 4 * one || rect.bottom - rect.top < 4 * one {
                continue;
            }
            let (fill, line, edge) = match (plain, strong == Some(*rule)) {
                (true, false) => (theme.background, one, edge),
                (true, true) => (theme.background, 3 * one, theme.focus_ring),
                (false, false) => (white, one, edge),
                (false, true) => (white, 2 * one, ink),
            };
            canvas.boxed(rect, 5 * one, line, fill, edge);
            let room = (rect.right - rect.left).min(rect.bottom - rect.top) - 8 * one;
            let icon = room.min(28 * one);
            if icon >= 12 * one {
                let app = stored(&workspace.rules[*rule]);
                self.paint_app(canvas, centered(rect, icon), &app, words);
            }
        }
    }

    /// An app's own icon, or its first letter.
    fn paint_app(
        &self,
        canvas: &mut Canvas,
        rect: RECT,
        app: &StoredApp,
        words: design_tokens::Rgb,
    ) {
        let icon = self.icon(app);
        if icon.is_null() {
            let letter: String = app.label().chars().take(1).collect();
            canvas.text(&letter, rect, self.fonts.strong, words, CENTER);
        } else {
            canvas.icon(icon, rect);
        }
    }

    fn icon(&self, app: &StoredApp) -> ui::HICON {
        if app.app_id.is_some() {
            return null_mut();
        }
        let load = || {
            // Large enough for the biggest place it is drawn in.
            let size = self.px(32);
            let mut path = [0_u16; 260];
            let exe = win32::wide(&app.exe);
            if exe.len() > path.len() {
                return null_mut();
            }
            path[..exe.len()].copy_from_slice(&exe);
            let (mut icon, mut id) = (null_mut(), 0);
            let path = path.as_ptr();
            let found =
                unsafe { ui::PrivateExtractIconsW(path, 0, size, size, &mut icon, &mut id, 1, 0) };
            if found == 1 {
                icon
            } else {
                null_mut()
            }
        };
        *self
            .icons
            .borrow_mut()
            .entry(app.exe.to_lowercase())
            .or_insert_with(load)
    }

    fn forget_icons(&self) {
        for (_, icon) in self.icons.borrow_mut().drain() {
            unsafe { ui::DestroyIcon(icon) };
        }
    }

    /// The room for a card, with a ring around the chosen one.
    fn card_face(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) -> RECT {
        let theme = canvas.theme;
        let px = |value| self.px(value);
        let face = inset(canvas.all, px(6));
        let is = |state| item.itemState & state != 0;
        if is(controls::ODS_SELECTED) {
            let ring = if is(controls::ODS_FOCUS) {
                theme.focus_ring
            } else {
                theme.text_muted
            };
            canvas.boxed(inset(face, -px(4)), px(24), px(2), theme.background, ring);
        }
        face
    }

    fn paint_card(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) {
        let Some(saved) = self.setups.get(item.itemID as usize) else {
            return;
        };
        let px = |value| self.px(value);
        let face = self.card_face(item, canvas);
        let color = self.color_of(saved);
        let ink = canvas.pastel(face, 20, color);
        let inner = inset(face, px(16));
        let map = RECT {
            bottom: inner.bottom - px(54),
            ..inner
        };
        self.paint_map(canvas, map, &saved.workspace, color, None);
        let name = RECT {
            top: map.bottom + px(10),
            bottom: map.bottom + px(34),
            right: inner.right - px(32),
            ..inner
        };
        canvas.text(&saved.workspace.name, name, self.fonts.strong, ink, LEFT);
        for dot in 0..3 {
            let x = inner.right - px(4 + 7 * dot);
            let y = (name.top + name.bottom) / 2;
            canvas.dot((x as f32, y as f32), px(2) as f32, ink);
        }
        let below = RECT {
            top: name.bottom,
            bottom: inner.bottom + px(4),
            ..inner
        };
        let Some(note) = &saved.left_off else {
            let apps = app_names(&saved.workspace);
            return canvas.text(&apps, below, self.fonts.small, ink, LEFT);
        };
        let ago = note
            .written
            .map(|then| how_long_ago(then.elapsed().unwrap_or_default()))
            .unwrap_or_default();
        canvas.text(&ago, below, self.fonts.small, ink, RIGHT);
        let line = RECT {
            right: below.right - canvas.text_width(&ago, self.fonts.small) - px(10),
            ..below
        };
        canvas.text(&note.line, line, self.fonts.small, ink, LEFT);
    }

    fn paint_parked(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) {
        let Some((one, needs)) = self.away.get(item.itemID as usize) else {
            return;
        };
        let px = |value| self.px(value);
        let face = self.card_face(item, canvas);
        let ink = canvas.pastel(face, 20, if *needs { "sakura" } else { "periwinkle" });
        let room = self.picture_room(canvas.all);
        canvas.round(room, px(8), palette("paper"));
        // Windows draws the live picture over this, when it has one.
        let app = StoredApp {
            exe: one.exe.clone(),
            app_id: None,
        };
        self.paint_app(canvas, centered(room, px(32)), &app, palette("ink"));
        let title = RECT {
            left: room.left + px(4),
            right: room.right - px(4),
            top: room.bottom + px(8),
            bottom: room.bottom + px(30),
        };
        canvas.text(&one.title, title, self.fonts.strong, ink, LEFT);
        let below = RECT {
            top: title.bottom,
            bottom: title.bottom + px(18),
            ..title
        };
        let ago = since(now().saturating_sub(one.at));
        let state = if *needs {
            "Needs you, parked"
        } else {
            "Parked"
        };
        canvas.text(
            &format!("{state} {ago}"),
            below,
            self.fonts.small,
            ink,
            LEFT,
        );
    }

    fn paint_chat(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) {
        let place = self.shown.get(item.itemID as usize);
        let Some(one) = place.and_then(|place| self.listed.get(*place)) else {
            return;
        };
        let px = |value| self.px(value);
        let face = self.card_face(item, canvas);
        let color = match (one.section, one.chat.state) {
            (Section::Settled, _) => "lavender",
            (_, ChatState::NeedsYou) if one.open => "sakura",
            (_, ChatState::Working) if one.open => "sky",
            (_, ChatState::Finished) => "mint",
            _ => "peach",
        };
        let ink = canvas.pastel(face, 20, color);
        let inner = inset(face, px(16));
        let line = |top: i32, height: i32| RECT {
            top: inner.top + px(top),
            bottom: inner.top + px(top + height),
            ..inner
        };
        let (small, chat) = (self.fonts.small, &one.chat);
        canvas.text(&one.status(now()), line(-4, 20), small, ink, LEFT);
        canvas.text(chat.agent.name(), line(-4, 20), small, ink, RIGHT);
        let strong = self.fonts.strong;
        if chat.about.is_empty() || one.section == Section::Settled {
            canvas.lines(chat.label(), line(26, 46), strong, ink);
        } else {
            canvas.text(chat.label(), line(24, 22), strong, ink, LEFT);
            canvas.text(&chat.about, line(47, 22), self.fonts.body, ink, LEFT);
        }
        let mut below = RECT {
            top: inner.bottom - px(18),
            bottom: inner.bottom + px(4),
            ..inner
        };
        if one.can_settle() {
            let (x, y) = (inner.right - px(10), inner.bottom - px(8));
            let one = px(1) as f32;
            let at = |dx: f32, dy: f32| (x as f32 + dx * one, y as f32 + dy * one);
            let around = RECT {
                left: x - px(12),
                top: y - px(12),
                right: x + px(12),
                bottom: y + px(12),
            };
            canvas.boxed(around, px(12), px(1), palette("paper"), ink);
            canvas.stroke(at(-5.0, 0.0), at(-1.5, 3.5), 1.75 * one, ink);
            canvas.stroke(at(-1.5, 3.5), at(5.0, -3.5), 1.75 * one, ink);
            below.right -= px(32);
        }
        if can_review(one) {
            let (width, height) = (px(REVIEW.0), px(REVIEW.1));
            let button = RECT {
                left: below.right - width,
                top: inner.bottom - px(8) - height / 2,
                right: below.right,
                bottom: inner.bottom - px(8) - height / 2 + height,
            };
            canvas.boxed(button, height / 2, px(1), palette("paper"), ink);
            canvas.text("Review", button, small, palette("ink"), CENTER);
            below.right = button.left - px(8);
        }
        canvas.text(chat.project(), below, small, ink, LEFT);
    }

    /// The background of a row in a plain list, and the room for its words.
    fn row(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) -> RECT {
        let theme = canvas.theme;
        let is = |state| item.itemState & state != 0;
        let face = inset(canvas.all, self.px(2));
        if is(controls::ODS_SELECTED) {
            let edge = if is(controls::ODS_FOCUS) && !is(controls::ODS_NOFOCUSRECT) {
                theme.focus_ring
            } else {
                theme.border
            };
            let radius = self.px(12);
            canvas.boxed(face, radius, self.px(1), theme.surface_raised, edge);
        }
        RECT {
            left: face.left + self.px(10),
            right: face.right - self.px(12),
            ..face
        }
    }

    /// Two lines: what it is, and more about it.
    fn words(&self, canvas: &mut Canvas, rect: RECT, title: &str, more: &str) {
        let theme = canvas.theme;
        let middle = (rect.top + rect.bottom) / 2;
        if more.is_empty() {
            return canvas.text(title, rect, self.fonts.body, theme.text, LEFT);
        }
        let above = RECT {
            top: middle - self.px(20),
            bottom: middle + self.px(1),
            ..rect
        };
        let below = RECT {
            top: middle,
            bottom: middle + self.px(19),
            ..rect
        };
        canvas.text(title, above, self.fonts.body, theme.text, LEFT);
        canvas.text(more, below, self.fonts.small, theme.text_muted, LEFT);
    }

    fn paint_app_row(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) {
        let View::Edit(saved) = &self.view else {
            return;
        };
        let Some(rule) = saved.workspace.rules.get(item.itemID as usize) else {
            return;
        };
        let app = stored(rule);
        let mut rect = self.row(item, canvas);
        let mut icon = centered(rect, self.px(26));
        icon.right = rect.left + (icon.right - icon.left);
        icon.left = rect.left;
        self.paint_app(canvas, icon, &app, canvas.theme.text);
        rect.left += self.px(38);
        let with = saved.project.open_with.get(app.file_name());
        let more = match with {
            Some(with) => format!("Opens {with}"),
            None => rule.last_title.clone().unwrap_or_default(),
        };
        self.words(canvas, rect, &app.label(), &more);
    }

    fn paint_step(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) {
        let View::Steps(run) = &self.view else {
            return;
        };
        let Some(step) = run.steps.get(item.itemID as usize) else {
            return;
        };
        let mut rect = self.row(item, canvas);
        let center = (rect.left + self.px(18), (rect.top + rect.bottom) / 2);
        let (color, mark) = match &step.state {
            StepState::Opened => ("mint", Mark::Check),
            StepState::AlreadyOpen => ("sky", Mark::Check),
            StepState::Waiting => ("butter", Mark::Text("...".into())),
            StepState::Failed(_) => ("sakura", Mark::Text("!".into())),
        };
        canvas.badge(center, color, &mark, self.fonts.strong);
        rect.left += self.px(48);
        self.words(canvas, rect, &step.label(), &state_text(&step.state));
    }

    fn paint_button(&self, item: &controls::DRAWITEMSTRUCT) {
        let theme = self.brushes.theme();
        let id = item.CtlID as i32;
        let look = match id {
            IDC_CAPTURE | IDC_DONE | IDC_BACK | IDC_GO | IDC_AGENTS_DONE | IDC_UNPARK => {
                Look::Primary
            }
            IDC_UNDO | IDC_CANCEL | IDC_DELETE | IDC_START | IDC_TIDY => Look::Quiet,
            IDC_AGENTS | IDC_VIEW | IDC_UNSETTLE | IDC_AGENT..=IDC_CARDS => Look::Quiet,
            IDC_TAB..=IDC_LAST_TAB if self.on_tab((id - IDC_TAB) as usize) => Look::Primary,
            IDC_TAB..=IDC_LAST_TAB => Look::Quiet,
            _ => Look::Soft,
        };
        let radius = match id {
            IDC_START | IDC_TIDY | IDC_AGENT..=IDC_CARDS => 12,
            IDC_TAB..=IDC_LAST_TAB => 18,
            _ => 20,
        };
        let face = button_face(item, look, radius, theme.background, theme, self.dpi);
        let Some((mut canvas, color)) = face else {
            return;
        };
        let text = win32::window_text(item.hwndItem);
        let all = canvas.all;
        let switch = match (&self.view, id) {
            (View::Edit(saved), IDC_START) => Some(saved.project.start_apps),
            (View::Edit(saved), IDC_TIDY) => Some(saved.project.tidy),
            (_, IDC_AGENT..IDC_CARDS) => Some(self.links[(id - IDC_AGENT) as usize] != Link::Off),
            (_, IDC_CARDS) => Some(self.chat_store.cards()),
            _ => None,
        };
        if let Some(on) = switch {
            let words = RECT {
                left: self.px(8),
                ..all
            };
            canvas.text(&text, words, self.fonts.body, color, LEFT);
            canvas.switch((all.right - self.px(28), all.bottom / 2), on);
        } else {
            canvas.text(&text, all, self.fonts.body, color, CENTER);
        }
        canvas.present(item.hDC, item.rcItem.left, item.rcItem.top);
    }

    fn on_tab(&self, index: usize) -> bool {
        match (&self.view, TABS[index].1) {
            (View::Wall, Tab::Setups) | (View::Parked, Tab::Parked) => true,
            (View::Chats(section), Tab::Chats(tab)) => *section == tab,
            _ => false,
        }
    }

    fn draw_item(&self, item: &controls::DRAWITEMSTRUCT) {
        if item.CtlType == controls::ODT_BUTTON {
            return self.paint_button(item);
        }
        // An empty list asks to paint its focus, as row -1.
        if item.itemID == u32::MAX {
            return;
        }
        let rect = item.rcItem;
        let theme = self.brushes.theme();
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let Some(mut canvas) = Canvas::new(width, height, theme, self.dpi) else {
            return;
        };
        canvas.fill(canvas.all, theme.background);
        match item.CtlID as i32 {
            IDC_WALL => self.paint_card(item, &mut canvas),
            IDC_CHATS => self.paint_chat(item, &mut canvas),
            IDC_PARKED => self.paint_parked(item, &mut canvas),
            IDC_APPS => self.paint_app_row(item, &mut canvas),
            _ => self.paint_step(item, &mut canvas),
        }
        canvas.present(item.hDC, rect.left, rect.top);
    }

    /// Text sent from a second start of this app. Whether it was taken.
    unsafe fn asked_to_open(&mut self, lparam: isize) -> bool {
        let data = &*(lparam as *const COPYDATASTRUCT);
        let length = data.cbData as usize;
        if data.dwData != OPEN_NAME || length > 1024 || data.lpData.is_null() {
            return false;
        }
        let bytes = std::slice::from_raw_parts(data.lpData as *const u8, length);
        let text: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|two| u16::from_le_bytes([two[0], two[1]]))
            .collect();
        self.asked = Some(String::from_utf16_lossy(&text));
        ui::PostMessageW(self.hwnd, WM_OPEN_NAMED, 0, 0) != 0
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.forget_icons();
    }
}

fn state_text(state: &StepState) -> String {
    match state {
        StepState::Waiting => "Waiting for it".into(),
        StepState::AlreadyOpen => "Already open".into(),
        StepState::Opened => "Opened".into(),
        StepState::Failed(why) => {
            let mut letters = why.chars();
            let first = letters.next().into_iter().flat_map(char::to_uppercase);
            first.chain(letters).collect()
        }
    }
}

/// The wall opens a card on a click, and changes it on a click on its dots.
unsafe extern "system" fn wall_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    // The live pictures belong to the window, so they don't scroll along.
    if matches!(message, ui::WM_HSCROLL | ui::WM_MOUSEWHEEL | ui::WM_KEYDOWN) {
        if let Some(state) = state_of(ui::GetParent(hwnd)) {
            if state.parked.list == hwnd {
                state.place_pictures();
            }
        }
    }
    if message == ui::WM_LBUTTONUP {
        let at = send(hwnd, ui::LB_ITEMFROMPOINT, 0, lparam);
        let index = (at & 0xffff) as usize;
        let mut card = RECT::default();
        let known = send(hwnd, ui::LB_GETITEMRECT, index, &raw mut card as isize) >= 0;
        let x = i32::from((lparam & 0xffff) as i16);
        let y = i32::from(((lparam >> 16) & 0xffff) as i16);
        let within = (card.left..card.right).contains(&x) && (card.top..card.bottom).contains(&y);
        // Only the card the button went down on, not one it was dragged to.
        if at >> 16 == 0 && known && within && chosen(hwnd) == Some(index) {
            let px = |value| Metrics::scale(value, GetDpiForWindow(hwnd).max(96));
            let low = y > card.bottom - px(72);
            let zone = match card.right - x {
                right if low && right < px(CORNER) => 1,
                right if low && right < px(CORNER + REVIEW.0) => 2,
                _ => 0,
            };
            ui::PostMessageW(ui::GetParent(hwnd), WM_CARD, index, zone);
        }
    }
    result
}

unsafe fn state_of<'a>(hwnd: HWND) -> Option<&'a mut State> {
    (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *mut State).as_mut()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == ui::WM_NCCREATE {
        return match State::create(hwnd) {
            Ok(state) => {
                ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, Box::into_raw(state) as isize);
                1
            }
            Err(error) => {
                win32::show_error(hwnd, &error);
                0
            }
        };
    }
    // Asked while the lists are made, before there is a state.
    if message == ui::WM_MEASUREITEM {
        let item = &mut *(lparam as *mut controls::MEASUREITEMSTRUCT);
        let height = match item.CtlID as i32 {
            IDC_WALL | IDC_PARKED => CARD.1,
            IDC_CHATS => CHAT,
            _ => ROW,
        };
        item.itemHeight = Metrics::scale(height, GetDpiForWindow(hwnd).max(96)) as u32;
        return 1;
    }
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_CREATE => {
            state.refresh_theme();
            state.reload(None);
            state.show(View::Wall);
            state.look_at_parked();
            state.look_at_chats();
            ui::SetTimer(hwnd, TIMER_CHATS, 1000, None);
            // After an update, agents get the new hook too.
            state.read_links();
            if state.links.iter().any(|link| *link != Link::Off) {
                if let Err(error) = programs::place_hook(&state.chat_store) {
                    state.say(format!("Chats may miss news: {error}."));
                }
            }
        }
        ui::WM_TIMER if wparam == TIMER_UNDO => state.forget_move(),
        ui::WM_TIMER => {
            let tabs = matches!(state.view, View::Wall | View::Chats(_) | View::Parked);
            if ui::IsIconic(hwnd) == 0 && tabs {
                state.look_at_parked();
                state.look_at_chats();
            }
        }
        ui::WM_SIZE => {
            state.arrange();
            state.place_pictures();
        }
        WM_SHOW_PARKED => state.show_parked(),
        ui::WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut ui::MINMAXINFO);
            info.ptMinTrackSize.x = state.px(SMALLEST.0);
            info.ptMinTrackSize.y = state.px(SMALLEST.1);
        }
        ui::WM_COMMAND => state.command((wparam & 0xffff) as i32, (wparam >> 16) as u32),
        WM_CARD if matches!(state.view, View::Chats(_)) => {
            let settles = state.chosen_chat().is_some_and(Listed::can_settle);
            let reviews = state.chosen_chat().is_some_and(can_review);
            match lparam {
                1 if settles => state.settle(),
                1 | 2 if reviews => state.review(),
                _ => state.go_to_chat(),
            }
        }
        WM_CARD if matches!(state.view, View::Parked) => state.unpark(),
        WM_CARD if lparam == 1 => state.edit_chosen(),
        WM_CARD => state.open(wparam),
        WM_NEWS => state.hear(),
        WM_OPEN_NAMED => state.open_named(),
        ui::WM_COPYDATA => return isize::from(state.asked_to_open(lparam)),
        // Control Centre or Notepad may have changed them.
        ui::WM_ACTIVATE => {
            if wparam & 0xffff != 0 && matches!(state.view, View::Wall) {
                let before = state.setups.is_empty();
                state.reload(None);
                if before != state.setups.is_empty() {
                    state.show(View::Wall);
                }
            }
            return ui::DefWindowProcW(hwnd, message, wparam, lparam);
        }
        ui::WM_DRAWITEM => {
            state.draw_item(&*(lparam as *const controls::DRAWITEMSTRUCT));
            return 1;
        }
        ui::WM_CTLCOLOREDIT => {
            return win32::static_colors(&state.brushes, wparam as gdi::HDC, true, false) as isize;
        }
        // A box that is switched off.
        ui::WM_CTLCOLORSTATIC => {
            return win32::static_colors(&state.brushes, wparam as gdi::HDC, true, true) as isize;
        }
        ui::WM_CTLCOLORLISTBOX => return state.brushes.background() as isize,
        ui::WM_PAINT => {
            let mut paint = std::mem::zeroed();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            let (client, theme) = (state.client(), state.brushes.theme());
            if let Some(mut canvas) = Canvas::new(client.right, client.bottom, theme, state.dpi) {
                state.paint(&mut canvas);
                canvas.present(hdc, 0, 0);
            }
            gdi::EndPaint(hwnd, &paint);
        }
        ui::WM_ERASEBKGND => return 1,
        ui::WM_DPICHANGED => {
            state.dpi = (wparam & 0xffff) as u32;
            state.fonts = Fonts::new(state.dpi);
            state.forget_icons();
            // Only a new list asks how high its cards are.
            for (id, old) in [
                (IDC_WALL, &raw mut state.wall.list),
                (IDC_CHATS, &raw mut state.chats.list),
                (IDC_PARKED, &raw mut state.parked.list),
            ] {
                let new = list_box(hwnd, id, true);
                if !new.is_null() {
                    ui::DestroyWindow(std::mem::replace(&mut *old, new));
                    let how = ui::SWP_NOMOVE | ui::SWP_NOSIZE | ui::SWP_NOACTIVATE;
                    // After the tabs, as before.
                    ui::SetWindowPos(new, state.tabs[4], 0, 0, 0, 0, how);
                }
            }
            state.set_fonts();
            state.refresh_theme();
            let names = state
                .setups
                .iter()
                .map(|saved| saved.workspace.name.clone());
            fill(state.wall.list, names, None);
            let visible = |list, seen: bool| {
                ui::ShowWindow(list, if seen { ui::SW_SHOWNA } else { ui::SW_HIDE });
            };
            let wall = matches!(state.view, View::Wall) && !state.setups.is_empty();
            visible(state.wall.list, wall);
            let chats = matches!(state.view, View::Chats(_)) && !state.shown.is_empty();
            visible(state.chats.list, chats);
            let parked = matches!(state.view, View::Parked) && !state.away.is_empty();
            visible(state.parked.list, parked);
            state.look_at_parked();
            state.look_at_chats();
            let to = &*(lparam as *const RECT);
            let (width, height) = (to.right - to.left, to.bottom - to.top);
            let how = ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            ui::SetWindowPos(hwnd, null_mut(), to.left, to.top, width, height, how);
        }
        ui::WM_SETTINGCHANGE | ui::WM_THEMECHANGED => state.refresh_theme(),
        ui::WM_CLOSE => {
            // Nothing that was typed is lost without a question.
            let keep = matches!(state.view, View::Edit(_))
                && !state.save_edits()
                && !state.confirm(&format!("{}\n\nClose and lose the changes?", state.notice));
            if !keep {
                ui::DestroyWindow(hwnd);
            }
        }
        ui::WM_NCDESTROY => {
            let pointer = ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, 0) as *mut State;
            drop(Box::from_raw(pointer));
            ui::PostQuitMessage(0);
        }
        _ => return ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
    0
}
