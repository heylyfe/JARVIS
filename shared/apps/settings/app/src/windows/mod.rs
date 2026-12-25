//! The Settings window: a list on the left with a tab that folds it to its
//! logos, a page beside it, and a line below that undoes the last change.
#![allow(unsafe_code)]

mod frame;
mod keys;
mod paint;
mod parts;
mod picker;
mod pictures;

use crate::system::{self, ThisPc};
use ai_cli::{Cli, Model};
use audio_core::{MainDevice, Volume, WindowsAudioBackend};
use backgrounds_core::{ready, wallpaper};
use design_tokens::ui::motion;
use design_tokens::ui::win32::ask::{ask, Ask};
use design_tokens::ui::win32::canvas::{self, button_face, Canvas, Look, CENTER, LEFT};
use design_tokens::ui::win32::panel::ask_open;
use design_tokens::ui::win32::{self, wide, AppClass, Brushes, IconKind};
use design_tokens::ui::{Metrics, UiTheme};
use hotkeys::{Keys, Saved, Shortcut, WINDOWS_KEY, WINDOWS_KEY_OPENS};
use paint::{chevron, rect, Font, Painter};
use parts::{slider_words, words_for, Act, Builder, Face, Page, PRESS_KEYS};
use pictures::{post, Pictures};
use settings::night::{DARK_FROM, DARK_UNTIL, DARK_WHEN};
use settings::{
    ApplyReport, PerUserConfigBackend, PersistenceStatus, SettingRule, SettingSchema, SettingValue,
    SettingsError, ECHO_FAVORITES, THEME_SETTING,
};
use settings_app::capture::Heard;
use settings_app::clock;
use settings_app::extras::{Extra, EXTRAS};
use settings_app::measure::{from_code, Runs};
use settings_app::menu::{Answer, Listed, Menu};
use settings_app::models::{Kind, Lists, Slot, Source};
use settings_app::{
    adopt, choice_name, describe, local, models, open_store, parse, schemas, tracking, Store,
    PLACES,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetCapture, GetFocus};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const CLASS: &str = "LyfeOS.Settings.Window";
const VIEW_CLASS: &str = "LyfeOS.Settings.View";
const PAGE_CLASS: &str = "LyfeOS.Settings.Page";
const AMD: &str = "https://www.amd.com/en/support/download/drivers.html";
/// A picture is ready: `wparam` is its number, `lparam` its boxed pixels.
const WM_PICTURE: u32 = ui::WM_APP;
/// A picture was set: `lparam` is a boxed `Result` with words for the person.
const WM_DONE: u32 = ui::WM_APP + 1;
/// Make the page again, after the message that asked for it is over.
const WM_REMAKE: u32 = ui::WM_APP + 2;
/// The menu of models: `lparam` is a boxed `picker::Did`.
const WM_PICKER: u32 = ui::WM_APP + 4;
/// A program told its models: `lparam` is a boxed `Told`.
const WM_MODELS: u32 = ui::WM_APP + 5;
/// A key came while a shortcut waits for its new ones.
const WM_KEYS: u32 = ui::WM_APP + 6;
/// To the scrolling part: `lparam` is a control that has the keyboard now.
const WM_SHOW_ME: u32 = ui::WM_APP + 3;

const SEARCH: i32 = 100;
const FOLD: i32 = 101;
const FIND: i32 = 102;
const UNDO: i32 = 103;
const PLACE: i32 = 200;

/// The timer while the list closes or opens.
const SLIDE: usize = 1;
/// The timer that makes the page again once no button is held.
const LATER: usize = 2;

/// This file beside the settings says that the list is folded.
const FOLDED_FILE: &str = "list-folded";

/// In 96-DPI pixels.
const OPEN_LIST: i32 = 256;
const FOLDED_LIST: i32 = 72;
const TAB: (i32, i32) = (20, 76);
const MOST_PAGE: i32 = 780;
const STRIP: i32 = 56;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Place(usize),
    Found(String),
    Changes,
}

pub struct Fonts([gdi::HFONT; 5]);

impl Fonts {
    fn new(dpi: u32) -> Self {
        let sizes = [(14, false), (14, true), (12, false), (16, true), (26, true)];
        Self(sizes.map(|(size, bold)| win32::create_font(dpi, size, bold)))
    }

    pub fn get(&self, font: Font) -> gdi::HFONT {
        self.0[font as usize]
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in self.0 {
            unsafe { gdi::DeleteObject(font) };
        }
    }
}

/// What a program answered when it was asked for its models.
struct Told {
    source: Source,
    models: Result<Vec<Model>, Answer>,
    /// It is new, and joins the list only if it answers.
    adding: bool,
}

/// A program may have to update or sign in before it answers.
const ASK_FOR: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
struct Slide {
    start: Instant,
    /// Widths of the list, in pixels.
    from: i32,
    now: i32,
}

struct State {
    hwnd: HWND,
    view_window: HWND,
    page_window: HWND,
    search: HWND,
    fold: HWND,
    find: HWND,
    undo: HWND,
    tips: HWND,
    places: Vec<HWND>,
    /// Kept, since drawing one from its shapes takes longer than all else.
    logos: Vec<ui::HICON>,
    theme: UiTheme,
    brushes: Brushes,
    /// The colour of a card, for the numbers beside sliders.
    card: gdi::HBRUSH,
    dpi: u32,
    fonts: Fonts,
    config: PathBuf,
    schemas: Vec<SettingSchema>,
    view: View,
    /// Where a search started, to return to.
    before: usize,
    folded: bool,
    /// While the list closes or opens.
    sliding: Option<Slide>,
    page: Page,
    drawn: Option<Canvas>,
    making: bool,
    scroll: i32,
    wheel: i32,
    pictures: Pictures,
    busy: bool,
    audio: Option<WindowsAudioBackend>,
    /// The line at the bottom, and the changes its Undo takes back.
    said: Option<(String, Vec<u64>)>,
    focus: HWND,
    lists: Lists,
    /// How each program answered since this window opened.
    answers: HashMap<String, Answer>,
    /// The open menu of models, and when the last one closed.
    picker: HWND,
    picker_slot: Slot,
    picker_closed: Option<Instant>,
}

impl Drop for State {
    fn drop(&mut self) {
        unsafe { gdi::DeleteObject(self.card) };
        self.drop_logos();
    }
}

/// Opens the window, or brings the open one to the front. `flower` is after
/// the first sign-in, when a picture is the first thing to choose.
pub fn run(after_flower: bool) -> Result<(), String> {
    let existing = unsafe { ui::FindWindowW(wide(CLASS).as_ptr(), null()) };
    if !existing.is_null() {
        unsafe {
            if ui::IsIconic(existing) != 0 {
                ui::ShowWindow(existing, ui::SW_RESTORE);
            }
            ui::SetForegroundWindow(existing);
        }
        return Ok(());
    }
    let config = PerUserConfigBackend::default_path().map_err(|error| error.to_string())?;
    let class = AppClass::register(CLASS, IconKind::Settings, Some(window_proc))?;
    register(VIEW_CLASS, view_proc);
    register(PAGE_CLASS, page_proc);
    picker::register();
    let start = Box::new((config, after_flower));
    let hwnd = class.create("Settings", 1016, 800, Box::into_raw(start).cast())?;
    if let Some(state) = unsafe { state_of(hwnd) } {
        win32::focus(state.places[state.place()]);
    }
    win32::message_loop()
}

fn register(name: &str, proc: unsafe extern "system" fn(HWND, u32, usize, isize) -> isize) {
    let name = wide(name);
    let class = ui::WNDCLASSEXW {
        cbSize: size_of::<ui::WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(proc),
        hCursor: unsafe { ui::LoadCursorW(null_mut(), ui::IDC_ARROW) },
        lpszClassName: name.as_ptr(),
        ..Default::default()
    };
    unsafe { ui::RegisterClassExW(&class) };
}

/// A plain window inside another, which Tab goes through.
fn inside(parent: HWND, class: &str, style: u32) -> HWND {
    let class = wide(class);
    let style = style | ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_CLIPCHILDREN;
    unsafe {
        ui::CreateWindowExW(
            ui::WS_EX_CONTROLPARENT,
            class.as_ptr(),
            null(),
            style,
            0,
            0,
            1,
            1,
            parent,
            null_mut(),
            null_mut(),
            null(),
        )
    }
}

impl State {
    fn create(hwnd: HWND, config: PathBuf, after_flower: bool) -> Box<Self> {
        let button = |id: i32, text: &str| {
            let button = win32::button(hwnd, id, text, 0, 0, 1, 1);
            canvas::watch_mouse(button);
            button
        };
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        // In the order that Tab and a screen reader follow.
        let label = win32::static_control(hwnd, 0, "Find a setting", 0, 0, 0, 0);
        unsafe { ui::ShowWindow(label, ui::SW_HIDE) };
        let search = win32::edit(hwnd, SEARCH, "", 0, 0, 1, 1, false, false);
        unsafe { SetWindowSubclass(search, Some(search_proc), 8, 0) };
        let find = button(FIND, "Find a setting");
        let places: Vec<HWND> = (PLACE..)
            .zip(PLACES)
            .map(|(id, place)| button(id, place.name))
            .collect();
        let fold = button(FOLD, "Show only the icons");
        let view_window = inside(hwnd, VIEW_CLASS, ui::WS_VSCROLL);
        let page_window = inside(view_window, PAGE_CLASS, 0);
        let undo = button(UNDO, "Undo");
        let mut state = Box::new(Self {
            hwnd,
            view_window,
            page_window,
            search,
            fold,
            find,
            undo,
            tips: null_mut(),
            places,
            logos: Vec::new(),
            theme: win32::system_theme(),
            brushes: Brushes::new(),
            card: null_mut(),
            dpi,
            fonts: Fonts::new(dpi),
            folded: config.with_file_name(FOLDED_FILE).exists(),
            sliding: None,
            lists: Lists::open(&config),
            answers: HashMap::new(),
            picker: null_mut(),
            picker_slot: Slot::Quick,
            picker_closed: None,
            config,
            schemas: schemas(),
            view: View::Place(usize::from(after_flower)),
            before: 0,
            page: Page {
                parts: Vec::new(),
                inks: Vec::new(),
                height: 0,
            },
            drawn: None,
            making: false,
            scroll: 0,
            wheel: 0,
            pictures: Pictures::default(),
            busy: false,
            audio: WindowsAudioBackend::new().ok(),
            said: after_flower.then(|| {
                let words = "Pick a wallpaper, or close this to keep yours.";
                (words.to_owned(), Vec::new())
            }),
            focus: null_mut(),
        });
        win32::field_on_card(search);
        state.pictures.load(hwnd);
        state.tips = state.make_tips();
        state.refresh_fonts();
        state.refresh_theme();
        // Changes that Control Centre saved are in "Changed lately" too.
        if let Ok(mut store) = state.open() {
            let _ = store.record_outside_changes();
        }
        state.layout();
        // The ring shows from the first Tab on, not after a click.
        const HIDE_RINGS: usize = (ui::UISF_HIDEFOCUS << 16 | ui::UIS_SET) as usize;
        unsafe { ui::SendMessageW(hwnd, ui::WM_CHANGEUISTATE, HIDE_RINGS, 0) };
        state
    }

    fn open(&self) -> Result<Store, String> {
        open_store(&self.config, Box::new(ThisPc))
    }

    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    /// The place marked in the list.
    fn place(&self) -> usize {
        match self.view {
            View::Place(index) => index,
            _ => self.before,
        }
    }

    /// How wide the list is once it is still.
    fn list_goal(&self) -> i32 {
        self.px(if self.folded { FOLDED_LIST } else { OPEN_LIST })
    }

    /// How wide the list is at this moment.
    fn list_width(&self) -> i32 {
        self.sliding.map_or(self.list_goal(), |slide| slide.now)
    }

    /// One step of the list closing or opening. The page already has its new
    /// width, so only things move and nothing is laid out again.
    fn slide_list(&mut self) {
        let goal = self.list_goal();
        let whole = motion::durations().slow.max(1) as f64;
        let Some(slide) = &mut self.sliding else {
            return;
        };
        let part = slide.start.elapsed().as_secs_f64() * 1000.0 / whole;
        // Once for the whole step, so that all its parts agree.
        let way = f64::from(goal - slide.from) * motion::ease_standard(part);
        slide.now = slide.from + way.round() as i32;
        if part < 1.0 {
            self.place_all();
            unsafe {
                gdi::InvalidateRect(self.hwnd, null(), 0);
                for hwnd in self.places.iter().chain([&self.fold, &self.undo]) {
                    gdi::InvalidateRect(*hwnd, null(), 0);
                }
                gdi::UpdateWindow(self.hwnd);
            }
        } else {
            unsafe { ui::KillTimer(self.hwnd, SLIDE) };
            self.sliding = None;
            self.layout();
        }
    }

    fn client(&self) -> RECT {
        let mut client = RECT::default();
        unsafe { ui::GetClientRect(self.hwnd, &mut client) };
        client
    }

    /// Where the page is, without the line below it.
    fn page_area(&self) -> RECT {
        let client = self.client();
        let strip = if self.said.is_some() {
            self.px(STRIP)
        } else {
            0
        };
        RECT {
            left: self.list_width() + self.px(TAB.0 + 8),
            bottom: client.bottom - strip,
            ..client
        }
    }

    fn strip_area(&self) -> RECT {
        let client = self.client();
        let left = self.page_area().left + self.px(8);
        RECT {
            left,
            top: client.bottom - self.px(STRIP),
            right: left + self.page_width(),
            bottom: client.bottom - self.px(8),
        }
    }

    fn layout(&mut self) {
        if self.client().right != 0 {
            self.place_all();
            self.fit_page();
            win32::invalidate_tree(self.hwnd);
        }
    }

    fn place_all(&self) {
        let client = self.client();
        let place = |hwnd: HWND, area: RECT, shown: bool| unsafe {
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            let show = if shown {
                ui::SWP_SHOWWINDOW
            } else {
                ui::SWP_HIDEWINDOW
            };
            let how = show | ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            ui::SetWindowPos(hwnd, null_mut(), area.left, area.top, width, height, how);
        };
        // Windows moves the page's pixels along. So it goes first when the list
        // opens, or it would take pieces of the list with it.
        let opening = !self.folded;
        if opening {
            place(self.view_window, self.page_area(), true);
        }
        let (list, edge) = (self.list_width(), self.px(12));
        let search = rect(self.px(16), self.px(20), list - self.px(32), self.px(40));
        // The box shrinks into the round button, and only then makes way.
        let small = self.folded && self.sliding.is_none();
        place(self.search, search, !small);
        place(self.find, search, small);
        let top = self.px(76);
        let count = self.places.len() as i32;
        // A low window keeps every place in reach.
        let room = (client.bottom - top - self.px(8)) / count;
        let step = room.clamp(self.px(30), self.px(44));
        for (index, hwnd) in (0..).zip(&self.places) {
            let area = rect(edge, top + index * step, list - 2 * edge, step - self.px(4));
            place(*hwnd, area, true);
        }
        let tab = (self.px(TAB.0), self.px(TAB.1));
        let fold = rect(list - self.px(1), (client.bottom - tab.1) / 2, tab.0, tab.1);
        place(self.fold, fold, true);
        let words = if self.folded {
            "Show the names again"
        } else {
            "Show only the icons"
        };
        win32::set_text(self.fold, words);

        if !opening {
            place(self.view_window, self.page_area(), true);
        }
        let strip = self.strip_area();
        let can_undo = self
            .said
            .as_ref()
            .is_some_and(|(_, changes)| !changes.is_empty());
        let width = self.px(96);
        let undo = rect(
            strip.right - width - self.px(8),
            strip.top + (strip.bottom - strip.top - self.px(32)) / 2,
            width,
            self.px(32),
        );
        place(self.undo, undo, can_undo);
    }

    /// How wide the page can be, without the scroll bar.
    fn page_width(&self) -> i32 {
        let left = self.list_goal() + self.px(TAB.0 + 8);
        let room = self.client().right - left - self.px(20) - self.px(20);
        room.min(self.px(MOST_PAGE)).max(self.px(300))
    }

    fn fit_page(&mut self) {
        let mut now = RECT::default();
        unsafe { ui::GetClientRect(self.page_window, &mut now) };
        if self.drawn.is_none() || now.right != self.page_width() {
            self.make_page();
        } else {
            self.scroll_to(self.scroll);
        }
    }

    /// Makes the page's controls again. Focus stays on the same one.
    fn make_page(&mut self) {
        keys::stop();
        let focus = unsafe { GetFocus() };
        let parts = &self.page.parts;
        let focused = parts.iter().position(|part| part.hwnd == focus);
        let focused = focused.map(|index| self.page.parts[index].act.clone());
        self.making = true;
        unsafe {
            ui::SendMessageW(self.view_window, ui::WM_SETREDRAW, 0, 0);
            loop {
                let child = ui::GetWindow(self.page_window, ui::GW_CHILD);
                if child.is_null() || ui::DestroyWindow(child) == 0 {
                    break;
                }
            }
        }
        let width = self.page_width();
        let volume = self.volume();
        let made = self.open().and_then(|mut store| {
            let measure = Canvas::new(1, 1, self.theme, self.dpi).ok_or("out of memory")?;
            let builder = Builder {
                parent: self.page_window,
                dpi: self.dpi,
                width,
                fonts: &self.fonts,
                pictures: &self.pictures,
                schemas: &self.schemas,
                store: &mut store,
                lists: &self.lists,
                shortcuts: Saved::load(),
                volume,
                measure,
                page: Page {
                    parts: Vec::new(),
                    inks: Vec::new(),
                    height: 0,
                },
                y: Metrics::scale(20, self.dpi),
            };
            Ok(builder.build(&self.view))
        });
        match made {
            Ok(page) => self.page = page,
            Err(error) => {
                self.page = Page {
                    parts: Vec::new(),
                    inks: vec![paint::Ink::Empty(
                        rect(0, 0, width, self.px(360)),
                        "The settings cannot be read".into(),
                        error,
                    )],
                    height: self.px(360),
                };
            }
        }
        self.making = false;
        self.enable_pictures();
        self.draw_page();
        unsafe {
            let flags = ui::SWP_NOMOVE | ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            let height = self.page.height;
            ui::SetWindowPos(self.page_window, null_mut(), 0, 0, width, height, flags);
        }
        self.scroll_to(self.scroll);
        unsafe { ui::SendMessageW(self.view_window, ui::WM_SETREDRAW, 1, 0) };
        win32::invalidate_tree(self.view_window);
        let same = |act: &Act| self.page.parts.iter().find(|part| part.act == *act);
        if let Some(act) = focused {
            // Its Undo is gone once it is undone.
            let next = same(&act).map_or(self.places[self.place()], |part| part.hwnd);
            win32::focus(next);
        }
    }

    fn painter(&self) -> Painter<'_> {
        Painter {
            theme: self.theme,
            dpi: self.dpi,
            fonts: &self.fonts,
            pictures: &self.pictures,
        }
    }

    fn draw_page(&mut self) {
        let (width, height) = (self.page_width(), self.page.height);
        self.drawn = self.painter().page(width, height, &self.page.inks);
        unsafe { gdi::InvalidateRect(self.page_window, null(), 0) };
    }

    fn scroll_to(&mut self, to: i32) {
        let mut view = RECT::default();
        unsafe { ui::GetClientRect(self.view_window, &mut view) };
        let most = (self.page.height - view.bottom).max(0);
        self.scroll = to.clamp(0, most);
        let info = ui::SCROLLINFO {
            cbSize: size_of::<ui::SCROLLINFO>() as u32,
            fMask: ui::SIF_ALL,
            nMin: 0,
            nMax: self.page.height.max(1) - 1,
            nPage: view.bottom.max(0) as u32,
            nPos: self.scroll,
            nTrackPos: 0,
        };
        unsafe {
            controls::SetScrollInfo(self.view_window, ui::SB_VERT, &info, 1);
            let flags = ui::SWP_NOSIZE | ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            let left = self.px(8);
            ui::SetWindowPos(
                self.page_window,
                null_mut(),
                left,
                -self.scroll,
                0,
                0,
                flags,
            );
        }
    }

    fn go(&mut self, view: View) {
        if let View::Place(index) = view {
            self.before = index;
        }
        self.view = view;
        self.scroll = 0;
        self.said = None;
        self.pictures.chosen = None;
        self.drawn = None;
        self.layout();
    }

    /// Says what happened. The changes can be taken back from there.
    fn say(&mut self, words: String, changes: Vec<u64>) {
        self.said = Some((words, changes));
        self.layout();
    }

    /// Changes settings, says so, and shows how everything stands now.
    fn change(&mut self, work: impl FnOnce(&mut Store) -> Result<String, String>) {
        let result = self.open().and_then(|mut store| {
            let last = store
                .open_changes()
                .map(|change| change.id)
                .max()
                .unwrap_or(0);
            let words = work(&mut store)?;
            let done = store.open_changes().filter(|change| change.id > last);
            Ok((words, done.map(|change| change.id).collect::<Vec<_>>()))
        });
        match result {
            Ok((words, changes)) => self.say(words, changes),
            Err(error) => self.say(format!("Nothing changed: {error}"), Vec::new()),
        }
        self.remake();
    }

    /// Once the message that is being answered is over: its control goes away.
    fn remake(&self) {
        unsafe { ui::PostMessageW(self.hwnd, WM_REMAKE, 0, 0) };
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        self.change(|store| {
            let words = set(store, key, value)?;
            if [DARK_WHEN, DARK_FROM, DARK_UNTIL].contains(&key) {
                follow_evening(store)?;
            }
            Ok(words)
        });
        if key == THEME_SETTING {
            win32::tell_apps_theme_changed();
        }
        if key == WINDOWS_KEY || Shortcut::of(key).is_some() {
            hotkeys::windows::tell_changed();
        }
        let helper = wide("LyfeOS.Helper.Window");
        let asleep = || unsafe { ui::FindWindowW(helper.as_ptr(), null()) }.is_null();
        if key == WINDOWS_KEY && Saved::load().windows_key().is_some() && asleep() {
            if let Some((words, _)) = &mut self.said {
                words.push_str(" It works while Helper runs, so open Helper.");
            }
        }
    }

    /// The button of a shortcut waits for its new keys, or stops waiting.
    fn wait_for_keys(&mut self, index: usize) {
        if !keys::wait(self.hwnd, WM_KEYS) {
            return self.say(
                "Windows does not let LyfeOS read the keys now.".into(),
                vec![],
            );
        }
        let part = &mut self.page.parts[index];
        part.face = Face::Button(Look::Primary);
        part.label = PRESS_KEYS.into();
        part.name();
        unsafe { gdi::InvalidateRect(part.hwnd, null(), 0) };
        self.say("Esc keeps the keys you have.".into(), Vec::new());
    }

    /// A key came. The button shows what is held, until all of it is up.
    fn hear_keys(&mut self) {
        let (Some(heard), Some((shortcut, part))) = (keys::heard(), self.waiting()) else {
            return;
        };
        if let Heard::Holding(modifiers) = heard {
            part.label = match hotkeys::held(modifiers) {
                held if held.is_empty() => PRESS_KEYS.into(),
                held => format!("{held}…"),
            };
            unsafe { gdi::InvalidateRect(part.hwnd, null(), 0) };
            return;
        }
        self.stop_waiting();
        match heard {
            Heard::Keys(keys) => self.use_keys(shortcut, keys),
            Heard::WindowsKey => self.say(
                "For the Windows key alone, choose at the top of this page.".into(),
                Vec::new(),
            ),
            _ => {}
        }
    }

    /// The one whose button waits, and its button.
    fn waiting(&mut self) -> Option<(Shortcut, &mut parts::Part)> {
        let mut parts = self.page.parts.iter_mut();
        parts.find_map(|part| match (&part.act, &part.face) {
            (Act::Keys(shortcut), Face::Button(Look::Primary)) => Some((*shortcut, part)),
            _ => None,
        })
    }

    fn stop_waiting(&mut self) {
        keys::stop();
        if let Some((shortcut, part)) = self.waiting() {
            part.face = Face::Button(Look::Soft);
            part.label = Saved::load().keys(shortcut).to_string();
            part.name();
            unsafe { gdi::InvalidateRect(part.hwnd, null(), 0) };
            self.said = None;
            self.layout();
        }
    }

    /// Gives `shortcut` these keys, unless something has them already.
    fn use_keys(&mut self, shortcut: Shortcut, keys: Keys) {
        let saved = Saved::load();
        if saved.keys(shortcut) == keys {
            return;
        }
        let free = shortcut.check(keys).and_then(|()| {
            if let Some(other) = saved.clash(shortcut, keys) {
                let other = other.about().name;
                return Err(format!("{keys} is the shortcut for “{other}” already."));
            }
            if !hotkeys::windows::is_free(keys) {
                return Err(format!("Windows or another app uses {keys} already."));
            }
            Ok(())
        });
        match free {
            Ok(()) => self.set(shortcut.about().key, keys.to_string().into()),
            Err(why) => self.say(why, Vec::new()),
        }
    }

    fn all_usual_keys(&mut self) {
        self.change(|store| {
            let saved = Saved::load();
            for shortcut in Shortcut::ALL {
                if saved.keys(shortcut) != shortcut.default_keys() {
                    set(store, shortcut.about().key, shortcut.about().keys.into())?;
                }
            }
            if saved.windows_key().is_some() {
                set(store, WINDOWS_KEY, WINDOWS_KEY_OPENS[0].into())?;
            }
            Ok("Every shortcut is the one LyfeOS came with.".into())
        });
        hotkeys::windows::tell_changed();
    }

    fn take_back(&mut self, changes: &[u64]) {
        let mut names = Vec::new();
        self.change(|store| {
            // Newest first, as they were made one after the other.
            for id in changes {
                let report = done(store.undo(*id, Default::default()))?;
                names.push(describe(&report.key).name);
            }
            Ok(match &*names {
                [name] => format!("{name} is back to what it was."),
                _ => "Everything is back to what it was.".into(),
            })
        });
        win32::tell_apps_theme_changed();
        hotkeys::windows::tell_changed();
    }

    fn act(&mut self, index: usize) {
        let act = self.page.parts[index].act.clone();
        if keys::waits() {
            let same = self.waiting().is_some_and(|(it, _)| act == Act::Keys(it));
            self.stop_waiting();
            if same {
                return;
            }
        }
        match act {
            Act::Keys(_) => self.wait_for_keys(index),
            Act::UsualKeys(shortcut) => {
                self.use_keys(shortcut, shortcut.default_keys());
            }
            Act::AllUsualKeys => self.all_usual_keys(),
            Act::Switch(key) => {
                let on = !self.page.parts[index].on;
                self.set(&key, on.into());
            }
            Act::Pick(key, value) => self.set(&key, value),
            Act::Menu(key) => self.menu(index, &key),
            Act::Models(slot) => self.pick_model(index, slot, None),
            Act::AddTo(kind) => self.pick_model(index, Slot::Bigger, Some(kind)),
            Act::Link(address) => {
                if let Err(error) = system::open_address(&format!("ms-settings:{address}")) {
                    self.say(
                        format!("Windows Settings did not open: {error}"),
                        Vec::new(),
                    );
                }
            }
            Act::Go(view) => self.go(view),
            Act::Undo(id) => self.take_back(&[id]),
            Act::Picture(number) => {
                self.pictures.chosen = (self.pictures.chosen != Some(number)).then_some(number);
                self.remake();
            }
            Act::MyPicture => {
                let kinds = [("Pictures", "*.jpg;*.jpeg;*.png;*.bmp")];
                match ask_open(self.hwnd, "Choose a picture", &kinds) {
                    Ok(Some(file)) => {
                        self.pictures.add(self.hwnd, file);
                        self.remake();
                    }
                    Ok(None) => {}
                    Err(error) => self.say(error.into(), Vec::new()),
                }
            }
            Act::Desktop | Act::Lock => self.use_picture(act == Act::Lock),
            Act::PutBack => self.in_windows(|| wallpaper::put_back(&wallpaper::folder()?)),
            Act::Tile(number) => {
                self.change(|store| look(store, number));
                win32::tell_apps_theme_changed();
            }
            Act::Startup(app) => {
                let (name, on) = (&app.name, !app.on);
                let words = match system::let_start(self.hwnd, &app, on) {
                    Ok(true) if on => format!("{name} opens when you sign in."),
                    Ok(true) => format!("{name} stays closed when you sign in."),
                    Ok(false) => "Nothing changed, since you said no.".into(),
                    Err(error) => format!("Nothing changed: {error}"),
                };
                self.say(words, Vec::new());
                self.remake();
            }
            Act::Pet(id) => self.pet(&id),
            Act::Play => {
                // Its own program: it covers the screen and ends by itself.
                let me = std::env::current_exe();
                if let Err(error) = me.and_then(|me| Command::new(me).arg("--play").spawn()) {
                    self.say(format!("It did not start: {error}"), Vec::new());
                }
            }
            Act::NoTracking => {
                let on = system::senders_on();
                let only_mine = on.is_empty();
                let rest = if only_mine {
                    Ok(true)
                } else {
                    let change: Vec<_> = on.into_iter().map(|sender| (sender, false)).collect();
                    system::change_senders(self.hwnd, &change)
                };
                self.change(|store| {
                    tracking::all_off(store)?;
                    Ok(match rest {
                        Ok(true) => "Tracking and adverts are off.".into(),
                        Ok(false) => "Adverts are off. The rest needs your permission.".into(),
                        Err(error) => format!("Adverts are off, but not the rest: {error}"),
                    })
                });
                // One Undo cannot bring all of it back.
                if let (false, Some((words, changes))) = (only_mine, &mut self.said) {
                    if !changes.is_empty() {
                        words.push_str(" Each switch turns one back on.");
                        changes.clear();
                    }
                    self.layout();
                }
            }
            Act::Sender(number) => {
                let sender = &tracking::SENDERS[number];
                let on = !self.page.parts[index].on;
                let words = match system::change_senders(self.hwnd, &[(sender, on)]) {
                    Ok(true) => format!("{}: {}.", sender.name, if on { "on" } else { "off" }),
                    Ok(false) => "Nothing changed, since you said no.".into(),
                    Err(error) => format!("Nothing changed: {error}"),
                };
                self.say(words, Vec::new());
                self.remake();
            }
            Act::Whole(whole) => {
                let on = !self.page.parts[index].on;
                let words = match system::change_whole(self.hwnd, whole, on) {
                    Ok(true) => format!("{}: {}.", whole.name(), if on { "on" } else { "off" }),
                    Ok(false) => "Nothing changed, since you said no.".into(),
                    Err(error) => format!("Nothing changed: {error}"),
                };
                self.say(words, Vec::new());
                self.remake();
            }
            Act::Measure(after) => self.measure(after),
            Act::AmdPage => {
                if let Err(error) = system::open_address(AMD) {
                    self.say(format!("The page did not open: {error}"), Vec::new());
                }
            }
            Act::Clock => {
                let on = !self.page.parts[index].on;
                let here = system::windhawk().is_some();
                let question = Ask {
                    logo: IconKind::Calendar,
                    title: if here {
                        "Open Calendar from the clock?"
                    } else {
                        "This needs Windhawk. Download it?"
                    },
                    words: "Windhawk is a free program that changes the taskbar while it runs. LyfeOS does not make it.",
                    points: clock::RISKS,
                    steps: false,
                    yes: if here { "Accept and turn on" } else { "Accept and download" },
                    no: Some("Not now"),
                };
                if on && !ask(self.hwnd, &question) {
                    return;
                }
                let words = match system::let_clock_open_calendar(on) {
                    Ok(()) if on && !here => {
                        self.remake();
                        return self.get_windhawk();
                    }
                    Ok(()) if on => "On. Now follow the steps below it.".into(),
                    Ok(()) => "Off. The clock opens Windows' own calendar again.".into(),
                    Err(error) => format!("Nothing changed: {error}"),
                };
                self.say(words, Vec::new());
                self.remake();
            }
            Act::GetWindhawk => self.get_windhawk(),
            Act::OpenWindhawk => {
                if let Err(error) = system::open_windhawk() {
                    self.say(format!("Windhawk did not open: {error}"), Vec::new());
                }
            }
            Act::OnlyExplorer => self.show_steps(
                "Keep Windhawk out of games",
                "An anti-cheat can still see that it runs. To be safer, press Exit on its icon beside the clock before you play.",
                clock::ONLY_EXPLORER,
            ),
            Act::CopyAddOn => match system::copy_text(self.hwnd, clock::ADD_ON) {
                Ok(()) => self.show_steps(
                    "The add-on is copied",
                    "Now paste it in Windhawk. You do this once.",
                    clock::PASTE,
                ),
                Err(error) => self.say(error, Vec::new()),
            },
            Act::RemoveWindhawk => {
                let words = "The taskbar goes back to how Windows made it. Everything else you added to Windhawk goes too.";
                if !self.ask_to_remove("Remove Windhawk?", words) {
                    return;
                }
                self.in_windows(|| {
                    system::let_clock_open_calendar(false)?;
                    system::winget("uninstall")?;
                    Ok("Windhawk is gone, and the taskbar is Windows' own again.".into())
                });
            }
            Act::RemoveEdge => {
                let words = match system::remove_edge() {
                    Ok(()) => {
                        "Find Microsoft Edge there, press its three dots, then Uninstall.".into()
                    }
                    Err(error) => error,
                };
                self.say(words, Vec::new());
            }
            Act::GetEdge => {
                if let Err(error) = system::open_address("https://www.microsoft.com/edge") {
                    self.say(format!("The page did not open: {error}"), Vec::new());
                }
            }
            Act::Remove(number) => self.remove_extras(vec![&EXTRAS[number]]),
            Act::RemoveAll => self.remove_extras(system::extras_here()),
            Act::GetBack(number) => {
                let store = format!("ms-windows-store://pdp/?PFN={}", EXTRAS[number].family);
                if let Err(error) = system::open_address(&store) {
                    self.say(format!("The Store did not open: {error}"), Vec::new());
                }
            }
            Act::Slide(_) | Act::Volume | Act::Edit(_) | Act::Adopt => {}
        }
    }

    fn ask_to_remove(&self, title: &str, words: &str) -> bool {
        let question = Ask {
            logo: IconKind::Packages,
            title,
            words,
            points: &[],
            steps: false,
            yes: "Remove",
            no: Some("Keep"),
        };
        ask(self.hwnd, &question)
    }

    fn show_steps(&self, title: &str, words: &str, points: &clock::Points) {
        let steps = Ask {
            logo: IconKind::Calendar,
            title,
            words,
            points,
            steps: true,
            yes: "Got it",
            no: None,
        };
        ask(self.hwnd, &steps);
    }

    /// Asks first, since what an app saved goes with it.
    fn remove_extras(&mut self, extras: Vec<&'static Extra>) {
        let names: Vec<_> = extras.iter().map(|extra| extra.name).collect();
        let names = names.join(", ");
        if self.busy || extras.is_empty() {
            return;
        }
        let words =
            "What was saved in them on this PC goes too. You can get the apps back from the Store.";
        if self.ask_to_remove(&format!("Remove {names}?"), words) {
            self.in_windows(move || {
                system::remove_apps(&extras)?;
                Ok(format!("Removed: {names}."))
            });
        }
    }

    fn pet(&mut self, typed: &str) {
        let typed = typed.to_owned();
        self.change(|store| {
            let report = success(adopt(store, &typed)?)?;
            let name = words_for(&report.key, &report.actual_value);
            Ok(if typed == design_tokens::pets::NONE {
                "JARVIS goes alone now.".into()
            } else {
                format!("{name} comes with JARVIS now.")
            })
        });
    }

    /// The choices that do not fit beside each other.
    fn menu(&mut self, index: usize, key: &str) {
        let Ok(mut store) = self.open() else {
            return;
        };
        let schema = self.schemas.iter().find(|schema| schema.key() == key);
        let Some(SettingRule::Choice { options }) = schema.map(SettingSchema::rule) else {
            return;
        };
        let named = |option: &String| (choice_name(key, option), option.clone().into());
        let choices: Vec<(String, SettingValue)> = options.iter().map(named).collect();
        let now = store.get(key).ok();
        let chosen = unsafe {
            let menu = ui::CreatePopupMenu();
            for (number, (name, value)) in (1..).zip(&choices) {
                let is_now = now.as_ref() == Some(value);
                let how = ui::MF_STRING | if is_now { ui::MF_CHECKED } else { 0 };
                let words = wide(name);
                ui::AppendMenuW(menu, how, number, words.as_ptr());
            }
            let mut below = RECT::default();
            ui::GetWindowRect(self.page.parts[index].hwnd, &mut below);
            let flags = ui::TPM_RETURNCMD | ui::TPM_RIGHTALIGN;
            let (x, y) = (below.right, below.bottom);
            let chosen = ui::TrackPopupMenu(menu, flags, x, y, 0, self.hwnd, null());
            ui::DestroyMenu(menu);
            chosen
        };
        if let Some((_, value)) = (chosen as usize)
            .checked_sub(1)
            .and_then(|n| choices.get(n))
        {
            self.set(key, value.clone());
        }
    }

    /// The menu of models under the button that was pressed.
    fn pick_model(&mut self, index: usize, slot: Slot, adding: Option<Kind>) {
        // Pressing the button again closes the menu: that click already did.
        let just = self.picker_closed.take();
        if just.is_some_and(|at| at.elapsed() < Duration::from_millis(250)) {
            return;
        }
        let Ok(mut store) = self.open() else {
            return;
        };
        for source in models::sources(&mut store, slot, Cli::installed) {
            let key = source.key();
            let Some(cli) = source.cli() else {
                // An engine here answers at once, and may have started since.
                if matches!(source.kind, Kind::Local | Kind::Own) {
                    self.answers.entry(key).or_insert(Answer::Asking);
                    self.ask(source, false);
                }
                continue;
            };
            // Once for each time this window opens is enough.
            let answered = self.answers.get(&key);
            if matches!(answered, Some(Answer::Ready | Answer::Asking)) {
                continue;
            }
            if !cli.installed() {
                self.answers.insert(key, Answer::Missing);
                continue;
            }
            self.answers.insert(key, Answer::Asking);
            self.ask(source, false);
        }
        self.picker_slot = slot;
        let below = picker::on_screen(self.page.parts[index].hwnd);
        let menu = self.model_menu(&mut store);
        self.picker = picker::open(self.hwnd, self.dpi, self.theme, below, menu, adding);
    }

    /// Beside the window, since a program takes a second or two to answer.
    fn ask(&self, source: Source, adding: bool) {
        let window = self.hwnd as isize;
        std::thread::spawn(move || {
            let told = Told {
                models: match source.cli() {
                    Some(cli) => cli.models(ASK_FOR).map_err(Answer::Failed),
                    None => local::models(&source),
                },
                source,
                adding,
            };
            post(window, WM_MODELS, 0, told);
        });
    }

    fn model_menu(&self, store: &mut Store) -> Menu {
        let listed = models::sources(store, self.picker_slot, Cli::installed)
            .into_iter()
            .map(|source| Listed {
                models: self.lists.of(&source.engine, &source.address),
                answer: self
                    .answers
                    .get(&source.key())
                    .cloned()
                    .unwrap_or(Answer::Ready),
                source,
            });
        Menu {
            slot: self.picker_slot,
            now: models::picked(store, self.picker_slot),
            starred: models::favorites(store),
            listed: listed.collect(),
        }
    }

    fn refresh_picker(&mut self) {
        if !self.picker.is_null() {
            if let Ok(mut store) = self.open() {
                picker::show(self.picker, self.model_menu(&mut store));
            }
        }
    }

    fn told(&mut self, told: Told) {
        let Told {
            source,
            models,
            adding,
        } = told;
        let failed = models.as_ref().err().cloned();
        if adding {
            let added = match &failed {
                Some(Answer::Failed(why)) => Err(format!("It was not added: {why}")),
                Some(_) => Err("Nothing answers there. Start the engine, then try again.".into()),
                None => self.add_source(&source),
            };
            if let Err(why) = added {
                return picker::tried(self.picker, Err(why));
            }
        }
        let before = self.picked_names();
        if let Ok(models) = models {
            self.lists.keep(&source, models);
        }
        let answer = failed.unwrap_or(Answer::Ready);
        let key = source.key();
        self.answers.insert(key.clone(), answer);
        self.refresh_picker();
        if adding {
            picker::tried(self.picker, Ok(key));
        }
        // The button may know a better name for its model now.
        if self.picked_names() != before {
            self.remake();
        }
    }

    fn picked_names(&self) -> Option<[Option<String>; 2]> {
        let mut store = self.open().ok()?;
        Some(
            [Slot::Quick, Slot::Bigger]
                .map(|slot| models::picked(&mut store, slot).map(|pick| self.lists.name_of(&pick))),
        )
    }

    fn add_source(&mut self, source: &Source) -> Result<(), String> {
        let mut store = self.open()?;
        let list = models::add(&mut store, source)?;
        done(store.set(models::added_key(source.kind), list, Default::default()))?;
        Ok(())
    }

    fn picker_did(&mut self, did: picker::Did) {
        match did {
            picker::Did::Closed => {
                self.picker = null_mut();
                self.picker_closed = Some(Instant::now());
            }
            picker::Did::Picked(slot, pick) => {
                let name = pick.as_ref().map(|pick| self.lists.name_of(pick));
                self.change(|store| {
                    for (key, value) in models::changes(store, slot, pick.as_ref()) {
                        done(store.set(key, value, Default::default()))?;
                    }
                    let which = match slot {
                        Slot::Quick => "Echo's quick model",
                        Slot::Bigger => "Echo's bigger model",
                    };
                    Ok(match name {
                        Some(name) => format!("{which} is {name} from its next session."),
                        None => format!("{which}: {}.", slot.none().1),
                    })
                });
            }
            picker::Did::Starred(pick) => {
                let starred = self.open().and_then(|mut store| {
                    let stars = models::star(&mut store, &pick);
                    done(store.set(ECHO_FAVORITES, stars, Default::default()))
                });
                if let Err(error) = starred {
                    self.say(format!("Nothing changed: {error}"), Vec::new());
                }
                self.refresh_picker();
            }
            picker::Did::Remove(source) => {
                self.change(|store| {
                    let left = models::remove(store, &source);
                    done(store.set(models::added_key(source.kind), left, Default::default()))?;
                    Ok(format!("{} is off the list.", source.name))
                });
                self.refresh_picker();
            }
            picker::Did::Try(source) => {
                let fits = self
                    .open()
                    .and_then(|mut store| models::add(&mut store, &source));
                match fits {
                    Err(why) => picker::tried(self.picker, Err(why)),
                    Ok(_) => self.ask(source, true),
                }
            }
        }
    }

    fn volume(&self) -> Option<(i64, bool)> {
        let level = self.audio.as_ref()?.main_level(MainDevice::Output).ok()??;
        Some(((level.volume.get() * 100.0).round() as i64, level.muted))
    }

    /// A slider moved. Volume follows at once, a setting when it is let go.
    fn slide(&mut self, slider: HWND, let_go: bool) {
        let Some(part) = self.page.parts.iter().find(|part| part.hwnd == slider) else {
            return;
        };
        const TBM_GETPOS: u32 = ui::WM_USER;
        let value = unsafe {
            gdi::InvalidateRect(slider, null(), 0);
            ui::SendMessageW(slider, TBM_GETPOS, 0, 0)
        } as i64;
        win32::set_text(part.beside, &slider_words(&part.act, value));
        match part.act.clone() {
            Act::Volume => {
                let audio = self.audio.as_ref();
                let set = audio.zip(Volume::new(value as f32 / 100.0).ok());
                let set = set.map(|(audio, v)| audio.set_main_volume(MainDevice::Output, v));
                if !matches!(set, Some(Ok(()))) && let_go {
                    self.say("Windows did not change the volume.".into(), Vec::new());
                }
            }
            Act::Slide(key) if let_go => {
                let now = self
                    .open()
                    .and_then(|mut s| s.get(&key).map_err(|e| e.to_string()));
                if now != Ok(value.into()) {
                    self.set(&key, value.into());
                }
            }
            _ => {}
        }
    }

    /// Saves what was typed, if it is new.
    fn typed(&mut self, index: usize) {
        let part = &mut self.page.parts[index];
        let text = win32::window_text(part.hwnd);
        if text == part.label {
            return;
        }
        part.label = text.clone();
        match part.act.clone() {
            Act::Adopt if !text.trim().is_empty() => self.pet(&text),
            Act::Edit(key) => {
                let schema = self.schemas.iter().find(|schema| schema.key() == key);
                match schema.map(|schema| parse(schema, &text)) {
                    Some(Ok(value)) => self.set(&key, value),
                    // The words stay, so that they can be put right.
                    Some(Err(hint)) => self.say(hint, Vec::new()),
                    None => {}
                }
            }
            _ => {}
        }
    }

    fn use_picture(&mut self, lock: bool) {
        let Some(shown) = self.pictures.chosen.and_then(|i| self.pictures.all.get(i)) else {
            return;
        };
        let picture = shown.picture.clone();
        self.in_windows(move || {
            let folder = wallpaper::folder()?;
            let file = ready(&picture, &folder.ours()).map_err(|error| error.to_string())?;
            if lock {
                wallpaper::use_on_lock_screen(&folder, &file)
            } else {
                wallpaper::use_on_desktop(&folder, &file)
            }
        });
    }

    /// Beside the window: it waits for the game, then for a minute of it.
    fn measure(&mut self, after: bool) {
        if self.busy {
            return;
        }
        let window = self.hwnd as isize;
        self.in_windows(move || {
            let Some(code) = system::ask_administrator(window as HWND, "--measure")? else {
                return Ok("Nothing was measured, since you said no.".into());
            };
            let run = match from_code(code) {
                Ok(run) => run,
                Err(why) => return Ok(format!("Not measured. {why}")),
            };
            let file = system::runs_file().ok_or("There is no folder for the answer")?;
            let mut runs = Runs::load(&file);
            if after {
                runs.after = Some(run);
            } else {
                // A new beginning: the old "after" belongs to another change.
                (runs.before, runs.after) = (Some(run), None);
            }
            runs.save(&file).map_err(|error| error.to_string())?;
            Ok(format!("Measured: {run}."))
        });
        let words = "Say yes, then open your game on the whole screen within 5 minutes. Play from one sound to the next, about a minute.";
        self.say(words.into(), Vec::new());
    }

    fn get_windhawk(&mut self) {
        self.in_windows(|| {
            system::winget("install")?;
            Ok("Windhawk is on this PC. Next is step 2.".into())
        });
    }

    /// Changes a picture beside the window, since Windows can take a while.
    fn in_windows(&mut self, what: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.busy = true;
        self.enable_pictures();
        self.say("One moment".into(), Vec::new());
        let window = self.hwnd as isize;
        std::thread::spawn(move || {
            let result = wallpaper::Com32::start().and_then(|_com| what());
            post(window, WM_DONE, 0, result);
        });
    }

    fn enable_pictures(&self) {
        for part in &self.page.parts {
            let on = match part.act {
                Act::Desktop | Act::Lock => !self.busy && self.pictures.chosen.is_some(),
                Act::PutBack => !self.busy && wallpaper::changed(),
                _ => continue,
            };
            unsafe {
                EnableWindow(part.hwnd, i32::from(on));
                gdi::InvalidateRect(part.hwnd, null(), 0);
            }
        }
    }

    fn picture(&mut self, number: usize, pixels: Option<Vec<u32>>) {
        self.pictures.put(number, pixels);
        for part in &self.page.parts {
            if part.act == Act::Picture(number) {
                unsafe { gdi::InvalidateRect(part.hwnd, null(), 0) };
            }
        }
        let on_page = self
            .page
            .inks
            .iter()
            .any(|ink| matches!(ink, paint::Ink::Desktop(_) | paint::Ink::Lock(_)));
        if on_page && (number >= pictures::NOW_DESKTOP || self.pictures.chosen == Some(number)) {
            if number == pictures::NOW_LOCK {
                // Its caption depends on whether Windows shows the picture.
                return self.remake();
            }
            self.draw_page();
        }
    }

    fn set_folded(&mut self, folded: bool) {
        if folded == self.folded {
            return;
        }
        // Turning round halfway goes on from there.
        let from = self.list_width();
        self.folded = folded;
        let mark = self.config.with_file_name(FOLDED_FILE);
        // Only a convenience: next time the list is open when this fails.
        let _ = if folded {
            std::fs::write(mark, "")
        } else {
            std::fs::remove_file(mark)
        };
        unsafe {
            let on = usize::from(folded);
            ui::SendMessageW(self.tips, controls::TTM_ACTIVATE, on, 0);
        }
        if motion::durations().slow > 0 {
            self.sliding = Some(Slide {
                start: Instant::now(),
                from,
                now: from,
            });
        }
        self.layout();
        if let Some(slide) = &mut self.sliding {
            // Not counting the time that the new page took.
            slide.start = Instant::now();
            unsafe { ui::SetTimer(self.hwnd, SLIDE, 10, None) };
        }
    }

    fn search(&mut self) {
        let query = win32::window_text(self.search);
        let view = if query.trim().is_empty() {
            View::Place(self.before)
        } else {
            View::Found(query)
        };
        if view != self.view {
            self.view = view;
            self.scroll = 0;
            self.said = None;
            self.pictures.chosen = None;
            self.drawn = None;
            self.layout();
        }
    }

    fn command(&mut self, id: i32, code: u32) {
        match id {
            SEARCH if code == ui::EN_CHANGE => self.search(),
            FOLD => self.set_folded(!self.folded),
            FIND => {
                self.set_folded(false);
                win32::focus(self.search);
            }
            UNDO => {
                let changes = self.said.take().map(|(_, changes)| changes);
                self.take_back(&changes.unwrap_or_default());
            }
            _ if id >= PLACE && ((id - PLACE) as usize) < PLACES.len() => {
                win32::set_text(self.search, "");
                self.go(View::Place((id - PLACE) as usize));
            }
            _ => {}
        }
    }

    /// Enter, wherever the keyboard is.
    fn enter(&mut self) {
        let focus = unsafe { GetFocus() };
        if let Some(index) = self.page.parts.iter().position(|part| part.hwnd == focus) {
            if matches!(self.page.parts[index].act, Act::Edit(_) | Act::Adopt) {
                self.typed(index);
            } else {
                self.act(index);
            }
        } else if focus != self.search {
            let id = unsafe { ui::GetDlgCtrlID(focus) };
            self.command(id, ui::BN_CLICKED);
        }
    }

    fn escape(&mut self) {
        let focus = unsafe { GetFocus() };
        if focus == self.search {
            win32::set_text(self.search, "");
        } else if let Some(part) = self.page.parts.iter().find(|part| part.hwnd == focus) {
            if matches!(part.act, Act::Edit(_) | Act::Adopt) {
                win32::set_text(part.hwnd, &part.label);
            }
        }
    }

    /// The names of the places, for when only their logos show.
    fn make_tips(&self) -> HWND {
        unsafe {
            let class = wide("tooltips_class32");
            let style = ui::WS_POPUP | controls::TTS_ALWAYSTIP | controls::TTS_NOPREFIX;
            let tips = ui::CreateWindowExW(
                ui::WS_EX_TOPMOST,
                class.as_ptr(),
                null(),
                style,
                0,
                0,
                0,
                0,
                self.hwnd,
                null_mut(),
                null_mut(),
                null(),
            );
            for (hwnd, place) in self.places.iter().zip(PLACES) {
                let mut words = wide(place.name);
                let tool = controls::TTTOOLINFOW {
                    // Without the last field, which older controls do not know.
                    cbSize: (size_of::<controls::TTTOOLINFOW>() - size_of::<usize>()) as u32,
                    uFlags: controls::TTF_IDISHWND | controls::TTF_SUBCLASS,
                    hwnd: self.hwnd,
                    uId: *hwnd as usize,
                    lpszText: words.as_mut_ptr(),
                    ..std::mem::zeroed()
                };
                let tool = &raw const tool as isize;
                ui::SendMessageW(tips, controls::TTM_ADDTOOLW, 0, tool);
            }
            ui::SendMessageW(tips, controls::TTM_ACTIVATE, usize::from(self.folded), 0);
            tips
        }
    }

    fn drop_logos(&mut self) {
        for logo in self.logos.drain(..) {
            unsafe { ui::DestroyIcon(logo) };
        }
    }

    fn refresh_fonts(&mut self) {
        self.dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
        self.fonts = Fonts::new(self.dpi);
        self.drop_logos();
        let side = self.px(24);
        let logos = PLACES.iter().map(|place| win32::app_icon(place.icon, side));
        self.logos = logos.collect();
        win32::set_font(self.search, self.fonts.get(Font::Body));
        // Room for the magnifier.
        let margin = self.px(24) as isize;
        unsafe { ui::SendMessageW(self.search, EM_SETMARGINS, EC_LEFTMARGIN, margin) };
        self.drawn = None;
    }

    fn refresh_theme(&mut self) {
        self.theme = win32::system_theme();
        self.brushes.refresh();
        unsafe {
            gdi::DeleteObject(self.card);
            self.card = gdi::CreateSolidBrush(design_tokens::ui::colorref(self.theme.surface));
        }
        canvas::blend_title_bar(self.hwnd, &self.theme);
        canvas::theme_scroll_bars(self.view_window, &self.theme);
        if self.drawn.is_some() {
            self.draw_page();
        }
        win32::invalidate_tree(self.hwnd);
    }

    /// The list's own sheet of paper, and the line at the bottom.
    fn draw(&self, hdc: gdi::HDC) {
        let client = self.client();
        let theme = self.theme;
        let list = self.list_width();
        unsafe {
            let fill = |area: RECT, color| {
                gdi::SetDCBrushColor(hdc, design_tokens::ui::colorref(color));
                gdi::FillRect(hdc, &area, gdi::GetStockObject(gdi::DC_BRUSH));
            };
            let line = self.px(1);
            fill(rect(0, 0, list - line, client.bottom), theme.surface);
            fill(rect(list - line, 0, line, client.bottom), theme.border);
            fill(
                RECT {
                    left: list,
                    ..client
                },
                theme.background,
            );
        }
        let Some((words, changes)) = &self.said else {
            return;
        };
        let strip = self.strip_area();
        let (width, height) = (strip.right - strip.left, strip.bottom - strip.top);
        let Some(mut paint) = Canvas::new(width, height, theme, self.dpi) else {
            return;
        };
        let radius = self.px(Metrics::standard().radius);
        paint.fill(paint.all, theme.background);
        paint.boxed(
            paint.all,
            radius,
            self.px(1),
            theme.surface_raised,
            theme.border,
        );
        let undo = if changes.is_empty() { 16 } else { 116 };
        let area = RECT {
            left: self.px(16),
            right: width - self.px(undo),
            ..paint.all
        };
        paint.text(words, area, self.fonts.get(Font::Body), theme.text, LEFT);
        paint.present(hdc, strip.left, strip.top);
    }

    fn draw_item(&self, item: &controls::DRAWITEMSTRUCT) {
        let theme = self.theme;
        match item.CtlID as i32 {
            FOLD => self.draw_tab(item),
            FIND => {
                let radius = Metrics::standard().radius;
                let face = button_face(item, Look::Soft, radius, theme.surface, theme, self.dpi);
                if let Some((mut paint, _)) = face {
                    let center = (paint.all.right / 2, paint.all.bottom / 2);
                    paint.magnifier(center, theme.text_muted);
                    paint.present(item.hDC, 0, 0);
                }
            }
            UNDO => {
                let behind = theme.surface_raised;
                let face = button_face(item, Look::Primary, 16, behind, theme, self.dpi);
                if let Some((mut paint, color)) = face {
                    paint.text("Undo", paint.all, self.fonts.get(Font::Bold), color, CENTER);
                    paint.present(item.hDC, 0, 0);
                }
            }
            id => self.draw_place(item, (id - PLACE) as usize),
        }
    }

    fn draw_place(&self, item: &controls::DRAWITEMSTRUCT, index: usize) {
        let Some(place) = PLACES.get(index) else {
            return;
        };
        let theme = self.theme;
        let radius = Metrics::standard().radius;
        let look = Look::Quiet;
        let Some((mut paint, _)) = button_face(item, look, radius, theme.surface, theme, self.dpi)
        else {
            return;
        };
        let all = paint.all;
        let small = all.right <= self.px(FOLDED_LIST - 24);
        let chosen = index == self.place();
        let focused = item.itemState & controls::ODS_FOCUS != 0
            && item.itemState & controls::ODS_NOFOCUSRECT == 0;
        if chosen && !focused {
            let round = self.px(radius);
            paint.boxed(all, round, self.px(1), theme.background, theme.border);
        }
        let side = self.px(24);
        let top = (all.bottom - side) / 2;
        // The same place in a folded list, so that the logos stay put.
        let left = self.px(12);
        paint.icon(self.logos[index], rect(left, top, side, side));
        if !small {
            let area = RECT {
                left: left + side + self.px(12),
                // As wide as in an open list: a closing one covers the words.
                right: self.px(OPEN_LIST - 24 - if chosen { 28 } else { 8 }),
                ..all
            };
            let font = if chosen { Font::Bold } else { Font::Body };
            paint.text(place.name, area, self.fonts.get(font), theme.text, LEFT);
        }
        if chosen {
            self.draw_shiori(&mut paint, small);
        }
        paint.present(item.hDC, 0, 0);
    }

    /// The bookmark at the top right, clear of the words and the logo.
    fn draw_shiori(&self, paint: &mut Canvas, small: bool) {
        let (width, height) = (self.px(8), self.px(if small { 12 } else { 16 }));
        let right = paint.all.right - self.px(if small { 4 } else { 16 });
        let color = canvas::palette("rose");
        let area = rect(right - width, 0, width, height);
        let (middle, notch) = ((area.left + area.right) as f32 / 2.0, self.px(4) as f32);
        paint.shape(area, color, |x, y| {
            // Two points at the end, as a ribbon is cut.
            let cut = notch * (1.0 - (x - middle).abs() / (width as f32 / 2.0));
            y - (height as f32 - cut)
        });
    }

    /// The tab on the side of the list. It has the list's own colour and no
    /// line between them, so it looks cut from the same sheet.
    fn draw_tab(&self, item: &controls::DRAWITEMSTRUCT) {
        let theme = self.theme;
        let look = Look::Quiet;
        let Some((mut paint, _)) = button_face(item, look, 10, theme.background, theme, self.dpi)
        else {
            return;
        };
        let all = paint.all;
        let focused = item.itemState & controls::ODS_FOCUS != 0
            && item.itemState & controls::ODS_NOFOCUSRECT == 0;
        paint.fill(all, theme.background);
        // Wider than the button: the round left corners are under the list.
        let sheet = RECT {
            left: -self.px(16),
            ..all
        };
        let edge = if focused {
            theme.focus_ring
        } else {
            theme.border
        };
        let line = self.px(if focused { 2 } else { 1 });
        paint.boxed(sheet, self.px(10), line, theme.surface, edge);
        let center = (
            all.right as f32 / 2.0 - self.px(1) as f32,
            all.bottom as f32 / 2.0,
        );
        let toward = if self.folded { (1.0, 0.0) } else { (-1.0, 0.0) };
        chevron(&mut paint, center, toward, theme.text_muted);
        paint.present(item.hDC, 0, 0);
    }
}

fn done(report: Result<ApplyReport, SettingsError>) -> Result<ApplyReport, String> {
    success(report.map_err(|error| error.to_string())?)
}

fn success(report: ApplyReport) -> Result<ApplyReport, String> {
    if report.is_success() {
        return Ok(report);
    }
    let name = describe(&report.key).name.replace(": ", ", ");
    Err(match (report.actual_error, report.persistence) {
        (Some(error), _) | (None, PersistenceStatus::Failed(error)) => format!("{name}: {error}"),
        _ => format!("Windows kept “{name}” as it was."),
    })
}

/// Sets one, and says how it is now.
fn set(store: &mut Store, key: &str, value: SettingValue) -> Result<String, String> {
    let report = done(store.set(key, value, Default::default()))?;
    let name = match Shortcut::of(key) {
        Some(shortcut) => shortcut.about().name.to_owned(),
        None => describe(key).name.replace(": ", ", "),
    };
    Ok(match &report.actual_value {
        SettingValue::Bool(true) => format!("{name}: on."),
        SettingValue::Bool(false) => format!("{name}: off."),
        value => format!("{name}: {}.", words_for(key, value)),
    })
}

/// Windows turns dark or light now, if the evening says so.
fn follow_evening(store: &mut Store) -> Result<(), String> {
    match frame::is_dark(store) {
        Some(dark) => set_look(store, dark),
        None => Ok(()),
    }
}

fn set_look(store: &mut Store, dark: bool) -> Result<(), String> {
    const MODE: &str = "windows.look.mode";
    let mode = SettingValue::from(if dark { "Dark" } else { "Light" });
    let now = store.get(MODE).map_err(|error| error.to_string())?;
    if now != mode {
        set(store, MODE, mode)?;
    }
    Ok(())
}

/// One of the three tiles: light, dark, or by itself.
fn look(store: &mut Store, number: usize) -> Result<String, String> {
    let when = if number == 2 { "sunset" } else { "off" };
    let mut only_if_new = |key: &str, word: &str| {
        let now = store.get(key).map_err(|error| error.to_string())?;
        if now.as_str() != Some(word) {
            set(store, key, word.into())?;
        }
        Ok::<_, String>(())
    };
    // LyfeOS goes with Windows, or the tile would change only half.
    only_if_new(THEME_SETTING, "system")?;
    only_if_new(DARK_WHEN, when)?;
    if number < 2 {
        set_look(store, number == 1)?;
        let words = [
            "Windows and LyfeOS are light.",
            "Windows and LyfeOS are dark.",
        ];
        return Ok(words[number].into());
    }
    follow_evening(store)?;
    let clock = |minute: i64| format!("{:02}:{:02}", minute / 60, minute % 60);
    let (from, until) = frame::evening(store).unwrap_or_default();
    let hours = format!("Dark from {} to {}.", clock(from), clock(until));
    Ok(if settings::night::saved_city().is_some() {
        hours
    } else {
        format!("{hours} Choose your city in Weather for the real sunset.")
    })
}

const EM_SETMARGINS: u32 = 0xD3;
const EC_LEFTMARGIN: usize = 1;

/// Turning the wheel over a control moves the page, not the control.
pub fn wheel_to_page(control: HWND) {
    unsafe { SetWindowSubclass(control, Some(part_proc), 7, 0) };
}

unsafe extern "system" fn part_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    let view = ui::GetParent(ui::GetParent(hwnd));
    match message {
        ui::WM_MOUSEWHEEL => return ui::SendMessageW(view, message, wparam, lparam),
        ui::WM_SETFOCUS => {
            ui::SendMessageW(view, WM_SHOW_ME, 0, hwnd as isize);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

/// Draws the magnifier in a search box, and what it is for while it is empty.
fn draw_search(hwnd: HWND, words: &str, theme: &UiTheme, dpi: u32, font: gdi::HFONT) {
    let px = |value| Metrics::scale(value, dpi);
    unsafe {
        let mut client = RECT::default();
        ui::GetClientRect(hwnd, &mut client);
        let empty = ui::GetWindowTextLengthW(hwnd) == 0;
        let width = if empty { client.right } else { px(22) };
        let Some(mut paint) = Canvas::new(width, client.bottom, *theme, dpi) else {
            return;
        };
        paint.fill(paint.all, theme.surface_raised);
        paint.magnifier((px(9), client.bottom / 2), theme.text_muted);
        if empty {
            let area = RECT {
                left: px(26),
                ..client
            };
            paint.text(words, area, font, theme.text_muted, LEFT);
        }
        let hdc = gdi::GetDC(hwnd);
        ui::HideCaret(hwnd);
        paint.present(hdc, 0, 0);
        ui::ShowCaret(hwnd);
        gdi::ReleaseDC(hwnd, hdc);
    }
}

/// Which messages wipe what `draw_search` drew.
fn wipes_search(message: u32) -> bool {
    [
        ui::WM_PAINT,
        ui::WM_SETFOCUS,
        ui::WM_KILLFOCUS,
        ui::WM_CHAR,
        ui::WM_KEYDOWN,
        ui::WM_SETTEXT,
    ]
    .contains(&message)
}

/// The magnifier in the search box, and its words while it is empty.
unsafe extern "system" fn search_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    _: usize,
) -> isize {
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    if wipes_search(message) {
        if let Some(state) = state_of(ui::GetParent(hwnd)) {
            let font = state.fonts.get(Font::Body);
            draw_search(hwnd, "Find a setting", &state.theme, state.dpi, font);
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
    if message == ui::WM_CREATE {
        let create = &*(lparam as *const ui::CREATESTRUCTW);
        let start = Box::from_raw(create.lpCreateParams as *mut (PathBuf, bool));
        let state = Box::into_raw(State::create(hwnd, start.0, start.1));
        ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, state as isize);
        return 0;
    }
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        WM_PICTURE => {
            state.picture(wparam, *Box::from_raw(lparam as *mut Option<Vec<u32>>));
            0
        }
        WM_DONE => {
            state.busy = false;
            match *Box::from_raw(lparam as *mut Result<String, String>) {
                Ok(words) => state.say(words, Vec::new()),
                Err(error) => state.say(format!("Windows said no: {error}"), Vec::new()),
            }
            state.pictures.look_again(hwnd);
            state.enable_pictures();
            // An app that was removed moves down its list.
            state.remake();
            0
        }
        WM_PICKER => {
            state.picker_did(*Box::from_raw(lparam as *mut picker::Did));
            0
        }
        WM_MODELS => {
            state.told(*Box::from_raw(lparam as *mut Told));
            0
        }
        ui::WM_TIMER if wparam == SLIDE => {
            state.slide_list();
            0
        }
        WM_KEYS => {
            state.hear_keys();
            0
        }
        ui::WM_TIMER if wparam == LATER => {
            ui::KillTimer(hwnd, LATER);
            state.remake();
            0
        }
        WM_REMAKE => {
            if GetCapture().is_null() {
                state.make_page();
            } else {
                // The click that brought this window to the front is still on
                // a button, and would be lost with it.
                ui::SetTimer(hwnd, LATER, 50, None);
            }
            0
        }
        ui::WM_SIZE => {
            if wparam as u32 != ui::SIZE_MINIMIZED {
                state.layout();
            }
            0
        }
        ui::WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut ui::MINMAXINFO);
            info.ptMinTrackSize.x = state.px(700);
            info.ptMinTrackSize.y = state.px(630);
            0
        }
        ui::WM_DPICHANGED => {
            let to = &*(lparam as *const RECT);
            state.refresh_fonts();
            let flags = ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            let (width, height) = (to.right - to.left, to.bottom - to.top);
            ui::SetWindowPos(hwnd, null_mut(), to.left, to.top, width, height, flags);
            state.layout();
            0
        }
        ui::WM_ACTIVATE => {
            if wparam & 0xFFFF == ui::WA_INACTIVE as usize {
                state.focus = GetFocus();
                state.stop_waiting();
            } else if ui::IsIconic(hwnd) == 0 && state.picker.is_null() {
                // Another app may have saved a setting meanwhile. Not when
                // only our own menu closes.
                state.remake();
            }
            0
        }
        ui::WM_SETFOCUS => {
            let last = state.focus;
            let there = !last.is_null() && ui::IsChild(hwnd, last) != 0;
            win32::focus(if there {
                last
            } else {
                state.places[state.place()]
            });
            0
        }
        ui::WM_MOUSEWHEEL => ui::SendMessageW(state.view_window, message, wparam, lparam),
        ui::WM_COMMAND => {
            let (id, code) = ((wparam & 0xFFFF) as i32, (wparam >> 16) as u32);
            match id {
                1 => state.enter(),
                2 => state.escape(),
                SEARCH => state.command(id, code),
                _ if [ui::BN_CLICKED, ui::BN_DOUBLECLICKED].contains(&code) => {
                    state.command(id, code);
                }
                _ => {}
            }
            0
        }
        ui::WM_DRAWITEM => {
            state.draw_item(&*(lparam as *const controls::DRAWITEMSTRUCT));
            1
        }
        ui::WM_CTLCOLOREDIT | ui::WM_CTLCOLORSTATIC => {
            win32::static_colors(&state.brushes, wparam as gdi::HDC, true, false) as isize
        }
        // Painting covers everything, so there is nothing to erase.
        ui::WM_ERASEBKGND => 1,
        ui::WM_PAINT => {
            let mut paint = gdi::PAINTSTRUCT::default();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            state.draw(hdc);
            gdi::EndPaint(hwnd, &paint);
            0
        }
        ui::WM_SETTINGCHANGE | ui::WM_THEMECHANGED => {
            // Our own changes cause many of these, so only a new look counts.
            if win32::system_theme() != state.theme {
                state.refresh_theme();
            }
            0
        }
        ui::WM_DESTROY => {
            ui::PostQuitMessage(0);
            0
        }
        ui::WM_NCDESTROY => {
            ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, 0);
            drop(Box::from_raw(state as *mut State));
            ui::DefWindowProcW(hwnd, message, wparam, lparam)
        }
        _ => ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// The part that scrolls: the page is a taller window that moves inside it.
unsafe extern "system" fn view_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let Some(state) = state_of(ui::GetParent(hwnd)) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_MOUSEWHEEL => {
            state.wheel -= i32::from((wparam >> 16) as i16);
            // Three lines for each notch, and what is left counts next time.
            let step = state.px(96);
            let by = state.wheel * step / ui::WHEEL_DELTA as i32;
            state.wheel -= by * ui::WHEEL_DELTA as i32 / step;
            state.scroll_to(state.scroll + by);
            0
        }
        ui::WM_VSCROLL => {
            let mut info = ui::SCROLLINFO {
                cbSize: size_of::<ui::SCROLLINFO>() as u32,
                fMask: ui::SIF_ALL,
                ..Default::default()
            };
            ui::GetScrollInfo(hwnd, ui::SB_VERT, &mut info);
            let (line, page) = (state.px(48), info.nPage as i32 * 9 / 10);
            let to = match (wparam & 0xFFFF) as i32 {
                ui::SB_LINEUP => state.scroll - line,
                ui::SB_LINEDOWN => state.scroll + line,
                ui::SB_PAGEUP => state.scroll - page,
                ui::SB_PAGEDOWN => state.scroll + page,
                ui::SB_THUMBTRACK | ui::SB_THUMBPOSITION => info.nTrackPos,
                ui::SB_TOP => 0,
                ui::SB_BOTTOM => info.nMax,
                _ => return 0,
            };
            state.scroll_to(to);
            0
        }
        WM_SHOW_ME if !state.making => {
            let (mut part, mut view) = (RECT::default(), RECT::default());
            ui::GetWindowRect(lparam as HWND, &mut part);
            let corners = (&raw mut part).cast::<POINT>();
            gdi::MapWindowPoints(null_mut(), hwnd, corners, 2);
            ui::GetClientRect(hwnd, &mut view);
            let gap = state.px(24);
            if part.top < gap {
                state.scroll_to(state.scroll + part.top - gap);
            } else if part.bottom > view.bottom - gap {
                state.scroll_to(state.scroll + part.bottom - view.bottom + gap);
            }
            0
        }
        ui::WM_ERASEBKGND => {
            win32::erase_background(hwnd, wparam as gdi::HDC, &state.brushes);
            1
        }
        _ => ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe extern "system" fn page_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let Some(state) = state_of(ui::GetParent(ui::GetParent(hwnd))) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_COMMAND if !state.making => {
            let (id, code) = ((wparam & 0xFFFF) as i32, (wparam >> 16) as u32);
            let Ok(index) = usize::try_from(id - parts::FIRST) else {
                return 0;
            };
            let Some(part) = state.page.parts.get(index) else {
                return 0;
            };
            if matches!(part.act, Act::Edit(_) | Act::Adopt) {
                if code == ui::EN_KILLFOCUS {
                    state.typed(index);
                }
            } else if [ui::BN_CLICKED, ui::BN_DOUBLECLICKED].contains(&code) {
                state.act(index);
            }
            0
        }
        ui::WM_HSCROLL => {
            let code = (wparam & 0xFFFF) as u32;
            state.slide(lparam as HWND, code == controls::TB_ENDTRACK);
            0
        }
        ui::WM_NOTIFY => {
            let header = &*(lparam as *const controls::NMHDR);
            if header.code != controls::NM_CUSTOMDRAW {
                return 0;
            }
            let draw = &*(lparam as *const controls::NMCUSTOMDRAW);
            if draw.dwDrawStage == controls::CDDS_PREPAINT {
                let hidden = ui::SendMessageW(header.hwndFrom, ui::WM_QUERYUISTATE, 0, 0);
                let ring = hidden & ui::UISF_HIDEFOCUS as isize == 0;
                let focused = ring && GetFocus() == header.hwndFrom;
                state.painter().slider(draw, header.hwndFrom, focused);
                return controls::CDRF_SKIPDEFAULT as isize;
            }
            0
        }
        ui::WM_DRAWITEM => {
            let item = &*(lparam as *const controls::DRAWITEMSTRUCT);
            let index = (item.CtlID as i32 - parts::FIRST) as usize;
            if let Some(part) = state.page.parts.get(index) {
                state.painter().part(item, part);
            }
            1
        }
        ui::WM_CTLCOLOREDIT => {
            win32::static_colors(&state.brushes, wparam as gdi::HDC, true, false) as isize
        }
        ui::WM_CTLCOLORSTATIC => {
            let hdc = wparam as gdi::HDC;
            gdi::SetTextColor(hdc, design_tokens::ui::colorref(state.theme.text_muted));
            gdi::SetBkColor(hdc, design_tokens::ui::colorref(state.theme.surface));
            state.card as isize
        }
        ui::WM_ERASEBKGND => 1,
        ui::WM_PAINT => {
            let mut paint = gdi::PAINTSTRUCT::default();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            if let Some(drawn) = &state.drawn {
                drawn.present(hdc, 0, 0);
            }
            gdi::EndPaint(hwnd, &paint);
            0
        }
        _ => ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
}
