//! The board window: the cards of one note in Todo, Doing and Done.
//!
//! Three Windows list boxes hold the cards, so the keyboard and Narrator work
//! as in any list; only their faces are drawn here. Every change goes through
//! the core (`board_move`, `board_add`, `board_undo`), never past it.

use super::{typing, UiState};
use crate::board::{Card, Column};
use crate::editor::{App, EditorError, TabId};
use design_tokens::ui::win32::canvas::{self, button_face, Canvas, Look, CENTER, LEFT, RIGHT};
use design_tokens::ui::win32::{self, smooth::inset, wide, Brushes, IconKind};
use design_tokens::ui::{Metrics, UiTheme};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as input;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const CLASS: &str = "LyfeOS.Notepad.Board";
const SIZE: (i32, i32) = (980, 640);
const SMALLEST: (i32, i32) = (620, 420);
const EDGE: i32 = 24;
const GAP: i32 = 14;
/// Where the columns start, below the name of the note.
const TOP: i32 = 88;
/// Room for a column's name.
const HEAD: i32 = 44;
const CARD: i32 = 74;
const KEY: i32 = 40;
const COLORS: [&str; 3] = ["butter", "sky", "mint"];

const IDC_LIST: i32 = 10;
const IDC_LAST_LIST: i32 = IDC_LIST + 2;
const IDC_WORDS: i32 = 20;
const IDC_ADD: i32 = 21;
const IDC_NOTE: i32 = 22;
const IDC_UNDO: i32 = 23;

const TIMER: usize = 1;
/// A card was let go on another column (`wparam`).
const WM_DROP: u32 = ui::WM_APP + 1;
const HINT: &str = "Drag a card, or press Ctrl+Left and Ctrl+Right.";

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
            unsafe { gdi::DeleteObject(font) };
        }
    }
}

struct Drag {
    from: usize,
    start: POINT,
    /// The mouse moved far enough to mean it.
    moving: bool,
    over: Option<usize>,
}

struct State {
    hwnd: HWND,
    /// Notepad's own window, which owns the text.
    owner: HWND,
    tab: TabId,
    title: String,
    cards: [Vec<Card>; 3],
    lists: [HWND; 3],
    words: HWND,
    add: HWND,
    note: HWND,
    undo: HWND,
    notice: String,
    drag: Option<Drag>,
    theme_name: &'static str,
    brushes: Brushes,
    fonts: Fonts,
    dpi: u32,
}

fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { ui::SendMessageW(hwnd, message, wparam, lparam) }
}

/// Opens the board of the active tab, or turns the open one to it.
pub(super) unsafe fn show(owner: super::HWND, main: &mut UiState) -> Result<super::HWND, String> {
    let app = &mut *main.app;
    let tab = app.active_tab().ok_or("no note is open")?;
    if !tab.buffer.is_fully_scanned() {
        return Err("this file is still loading, or too large for a board".into());
    }
    let id = tab.id;
    let hwnd = if main.board.is_null() || super::IsWindow(main.board) == 0 {
        create(owner as HWND, id, main.theme_name)?
    } else {
        main.board as HWND
    };
    if let Some(state) = state_of(hwnd) {
        state.tab = id;
        state.notice.clear();
        state.look();
        let first = (0..3).find(|at| !state.cards[*at].is_empty());
        match first {
            Some(column) => state.choose(column, 0),
            None => win32::focus(state.words),
        }
    }
    ui::ShowWindow(hwnd, ui::SW_SHOWNORMAL);
    ui::SetForegroundWindow(hwnd);
    Ok(hwnd as super::HWND)
}

unsafe fn create(owner: HWND, tab: TabId, theme: &'static str) -> Result<HWND, String> {
    let class_name = wide(CLASS);
    // The class stays until Notepad ends, so it is made once.
    static CLASS_MADE: std::sync::Once = std::sync::Once::new();
    CLASS_MADE.call_once(|| {
        let (icon, small) = win32::window_icons(IconKind::Notepad);
        let class = ui::WNDCLASSEXW {
            cbSize: std::mem::size_of::<ui::WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hIcon: icon,
            hIconSm: small,
            hCursor: ui::LoadCursorW(null_mut(), ui::IDC_ARROW),
            lpszClassName: class_name.as_ptr(),
            ..std::mem::zeroed()
        };
        ui::RegisterClassExW(&class);
    });
    let dpi = GetDpiForWindow(owner).max(96);
    let hwnd = ui::CreateWindowExW(
        ui::WS_EX_CONTROLPARENT,
        class_name.as_ptr(),
        wide("Board").as_ptr(),
        ui::WS_OVERLAPPEDWINDOW | ui::WS_CLIPCHILDREN,
        ui::CW_USEDEFAULT,
        0,
        Metrics::scale(SIZE.0, dpi),
        Metrics::scale(SIZE.1, dpi),
        null_mut(),
        null_mut(),
        null_mut(),
        null(),
    );
    if hwnd.is_null() {
        return Err("Windows could not make the window".into());
    }
    let dpi = GetDpiForWindow(hwnd).max(96);
    let words = win32::edit(hwnd, IDC_WORDS, "", 0, 0, 1, 1, false, false);
    let key = |id, text| win32::button(hwnd, id, text, 0, 0, 1, 1);
    let state = Box::new(State {
        hwnd,
        owner,
        tab,
        title: String::new(),
        cards: Default::default(),
        lists: [0, 1, 2].map(|column| new_list(hwnd, column)),
        words,
        add: key(IDC_ADD, "Add to Todo"),
        note: key(IDC_NOTE, "Open in note"),
        undo: key(IDC_UNDO, "Undo"),
        notice: String::new(),
        drag: None,
        theme_name: theme,
        brushes: Brushes::for_theme(UiTheme::named(theme)),
        fonts: Fonts::new(dpi),
        dpi,
    });
    let state = Box::into_raw(state);
    ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, state as isize);
    // In the order of the Tab key: the columns, then the row below.
    for control in [words, (*state).add, (*state).note, (*state).undo] {
        let how = ui::SWP_NOMOVE | ui::SWP_NOSIZE | ui::SWP_NOACTIVATE;
        ui::SetWindowPos(control, ui::HWND_BOTTOM, 0, 0, 0, 0, how);
    }
    for control in [(*state).add, (*state).note, (*state).undo] {
        canvas::watch_mouse(control);
    }
    (*state).set_look();
    (*state).arrange();
    ui::SetTimer(hwnd, TIMER, 1000, None);
    Ok(hwnd)
}

fn new_list(hwnd: HWND, column: usize) -> HWND {
    let how = ui::LBS_OWNERDRAWFIXED | ui::LBS_HASSTRINGS | ui::LBS_NOTIFY;
    let style = (how | ui::LBS_NOINTEGRALHEIGHT) as u32
        | ui::WS_CHILD
        | ui::WS_VISIBLE
        | ui::WS_TABSTOP
        | ui::WS_VSCROLL;
    let name = Column::ALL[column].title();
    let id = IDC_LIST + column as i32;
    let list = win32::control(hwnd, id, "ListBox", name, style, 0, 0, 1, 1);
    unsafe { SetWindowSubclass(list, Some(list_proc), 0, column) };
    list
}

/// Handles a key or click meant for the board. `false` when it is not.
pub(super) unsafe fn takes(board: super::HWND, message: &super::MSG) -> bool {
    let hwnd = board as HWND;
    if hwnd.is_null() || ui::IsWindow(hwnd) == 0 {
        return false;
    }
    let target = message.hwnd as HWND;
    if target != hwnd && ui::IsChild(hwnd, target) == 0 {
        return false;
    }
    let message = ui::MSG {
        hwnd: target,
        message: message.message,
        wParam: message.wParam,
        lParam: message.lParam,
        time: message.time,
        pt: POINT {
            x: message.pt.x,
            y: message.pt.y,
        },
    };
    let ctrl_z = message.message == ui::WM_KEYDOWN
        && message.wParam == usize::from(b'Z')
        && input::GetKeyState(i32::from(input::VK_CONTROL)) < 0;
    // In the box, Ctrl+Z is about the words there.
    let typing = target == state_of(hwnd).map_or(null_mut(), |state| state.words);
    if ctrl_z && !typing {
        ui::PostMessageW(hwnd, ui::WM_COMMAND, IDC_UNDO as usize, 0);
        return true;
    }
    if ui::IsDialogMessageW(hwnd, &message) == 0 {
        ui::TranslateMessage(&message);
        ui::DispatchMessageW(&message);
    }
    true
}

impl State {
    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    unsafe fn main(&self) -> Option<&'static mut UiState> {
        super::state_of(self.owner as super::HWND)
    }

    fn set_look(&mut self) {
        self.brushes = Brushes::for_theme(UiTheme::named(self.theme_name));
        let theme = self.brushes.theme();
        canvas::blend_title_bar(self.hwnd, &theme);
        for list in self.lists {
            canvas::theme_scroll_bars(list, &theme);
            send(list, ui::LB_SETITEMHEIGHT, 0, self.px(CARD) as isize);
            win32::set_font(list, self.fonts.body);
        }
        for control in [self.words, self.add, self.note, self.undo] {
            win32::set_font(control, self.fonts.body);
        }
        win32::field_in_theme(self.words, &theme);
        win32::invalidate_tree(self.hwnd);
    }

    fn say(&mut self, notice: impl Into<String>) {
        self.notice = notice.into();
        unsafe { gdi::InvalidateRect(self.hwnd, null(), 0) };
    }

    /// Reads the note again, also when an agent just wrote to its file.
    /// `false` when the text can't be used now.
    unsafe fn look(&mut self) -> bool {
        let Some(main) = self.main() else {
            return false;
        };
        if main.theme_name != self.theme_name {
            self.theme_name = main.theme_name;
            self.set_look();
        }
        let app: &mut App = &mut *main.app;
        if app.tab(self.tab).is_err() {
            ui::PostMessageW(self.hwnd, ui::WM_CLOSE, 0, 0);
            return false;
        }
        if !typing::sync(main) {
            self.say("The last change in the note could not be applied.");
            return false;
        }
        let followed = app.follow_file(self.tab);
        if let Ok(true) = followed {
            main.shown.reset();
            super::refresh(self.owner as super::HWND);
        }
        if let Ok(cards) = app.board_cards(self.tab) {
            self.fill(cards);
        }
        let title = app.tab(self.tab).map(|tab| tab.title.clone());
        if let Some(title) = title.ok().filter(|title| *title != self.title) {
            ui::SetWindowTextW(self.hwnd, wide(&format!("{title}, board")).as_ptr());
            self.title = title;
            gdi::InvalidateRect(self.hwnd, null(), 0);
        }
        let undo = app.can_undo_board(self.tab);
        if (input::IsWindowEnabled(self.undo) != 0) != undo {
            if input::GetFocus() == self.undo {
                win32::focus(self.words);
            }
            input::EnableWindow(self.undo, i32::from(undo));
        }
        if let Err(error) = &followed {
            let notice = format!("Not up to date: {error}.");
            if notice != self.notice {
                self.say(notice);
            }
        }
        followed.is_ok()
    }

    fn fill(&mut self, cards: Vec<Card>) {
        let mut sorted: [Vec<Card>; 3] = Default::default();
        for card in cards {
            sorted[card.column as usize].push(card);
        }
        for (column, sorted) in sorted.into_iter().enumerate() {
            if sorted == self.cards[column] {
                continue;
            }
            let list = self.lists[column];
            let chosen = self.chosen(column).map(|at| &self.cards[column][at]);
            let choose = chosen.and_then(|old| {
                sorted
                    .iter()
                    .position(|card| card.line == old.line && card.text == old.text)
                    .or_else(|| sorted.iter().position(|card| card.text == old.text))
            });
            let top = send(list, ui::LB_GETTOPINDEX, 0, 0).max(0) as usize;
            send(list, ui::WM_SETREDRAW, 0, 0);
            send(list, ui::LB_RESETCONTENT, 0, 0);
            for card in &sorted {
                let name = match card.steps {
                    (_, 0) => card.text.clone(),
                    (done, all) => format!("{}, {done} of {all} steps", card.text),
                };
                send(list, ui::LB_ADDSTRING, 0, wide(&name).as_ptr() as isize);
            }
            if let Some(index) = choose {
                send(list, ui::LB_SETCURSEL, index, 0);
            }
            send(list, ui::LB_SETTOPINDEX, top, 0);
            send(list, ui::WM_SETREDRAW, 1, 0);
            self.cards[column] = sorted;
            win32::invalidate_tree(self.hwnd);
        }
    }

    fn chosen(&self, column: usize) -> Option<usize> {
        let index = usize::try_from(send(self.lists[column], ui::LB_GETCURSEL, 0, 0)).ok()?;
        (index < self.cards[column].len()).then_some(index)
    }

    fn chosen_card(&self) -> Option<Card> {
        (0..3).find_map(|column| Some(self.cards[column][self.chosen(column)?].clone()))
    }

    /// Chooses one card on the whole board.
    fn choose(&self, column: usize, index: usize) {
        if let Some(last) = self.cards[column].len().checked_sub(1) {
            send(self.lists[column], ui::LB_SETCURSEL, index.min(last), 0);
        }
        win32::focus(self.lists[column]);
        self.only(column);
    }

    fn only(&self, column: usize) {
        for other in (0..3).filter(|other| *other != column) {
            send(self.lists[other], ui::LB_SETCURSEL, usize::MAX, 0);
        }
    }

    /// Does something with the note, then shows how it is now.
    unsafe fn change(&mut self, what: impl FnOnce(&mut App) -> Result<(), EditorError>) -> bool {
        if !self.look() {
            return false;
        }
        let Some(main) = self.main() else {
            return false;
        };
        let result = what(&mut *main.app);
        super::refresh(self.owner as super::HWND);
        self.look();
        let unsaved = (*main.app).tab(self.tab).is_ok_and(|tab| tab.dirty);
        match &result {
            Err(error) => self.say(format!("Not done: {error}.")),
            Ok(()) if unsaved => self.say("Not saved yet: press Ctrl+S in the note."),
            Ok(()) => self.say(""),
        }
        result.is_ok()
    }

    unsafe fn move_card(&mut self, to: usize) {
        let Some(card) = self.chosen_card() else {
            return;
        };
        let (tab, text) = (self.tab, card.text.clone());
        if self.change(|app| app.board_move(tab, &card, Column::ALL[to])) {
            let index = self.cards[to].iter().rposition(|card| card.text == text);
            self.choose(to, index.unwrap_or(0));
        }
    }

    unsafe fn add_card(&mut self) {
        let words = win32::window_text(self.words);
        if words.trim().is_empty() {
            win32::focus(self.words);
            return self.say("Type a task first.");
        }
        let tab = self.tab;
        if self.change(|app| app.board_add(tab, &words)) {
            win32::set_text(self.words, "");
            let last = self.cards[0].len().saturating_sub(1);
            send(self.lists[0], ui::LB_SETTOPINDEX, last, 0);
        }
    }

    unsafe fn undo(&mut self) {
        let tab = self.tab;
        self.change(|app| app.board_undo(tab).map(|_| ()));
    }

    /// Shows the chosen card in the text, to change its words there.
    unsafe fn open_note(&mut self) {
        let line = self.chosen_card().map(|card| card.line);
        let Some(main) = self.main().filter(|_| self.look()) else {
            return;
        };
        let app = &mut *main.app;
        let went = app.activate_tab(self.tab).and_then(|()| match line {
            Some(line) => app.goto_line(self.tab, line).map(|_| ()),
            None => Ok(()),
        });
        if let Err(error) = went {
            return self.say(format!("Not done: {error}."));
        }
        // Shows the caret too, which a mere refresh leaves where it was.
        main.shown.reset();
        super::refresh(self.owner as super::HWND);
        if ui::IsIconic(self.owner) != 0 {
            ui::ShowWindow(self.owner, ui::SW_RESTORE);
        }
        ui::SetForegroundWindow(self.owner);
        super::SetFocus(main.edit);
    }

    unsafe fn command(&mut self, id: i32, notice: u32) {
        match id {
            IDC_ADD => self.add_card(),
            IDC_NOTE => self.open_note(),
            IDC_UNDO => self.undo(),
            // Enter: adds what was typed, or opens the chosen card.
            ui::IDOK if input::GetFocus() == self.words => self.add_card(),
            ui::IDOK => self.open_note(),
            ui::IDCANCEL if self.drag.is_some() => {
                input::ReleaseCapture();
            }
            ui::IDCANCEL => {
                ui::DestroyWindow(self.hwnd);
            }
            IDC_LIST..=IDC_LAST_LIST if notice == ui::LBN_SELCHANGE => {
                self.only((id - IDC_LIST) as usize);
            }
            _ => {}
        }
    }

    unsafe fn key(&mut self, column: usize, key: u16) -> bool {
        let to = match key {
            input::VK_LEFT => column.checked_sub(1),
            input::VK_RIGHT => Some(column + 1).filter(|to| *to < 3),
            _ => return false,
        };
        let Some(to) = to else {
            return true;
        };
        if input::GetKeyState(i32::from(input::VK_CONTROL)) < 0 {
            self.move_card(to);
        } else {
            self.choose(to, self.chosen(column).unwrap_or(0));
        }
        true
    }

    /// The column at a place in the window.
    fn column_at(&self, at: POINT) -> Option<usize> {
        (0..3).find(|column| {
            let room = self.column(*column);
            (room.left..room.right).contains(&at.x) && (room.top..room.bottom).contains(&at.y)
        })
    }

    /// The mouse went to `at` with its button down.
    unsafe fn dragged(&mut self, at: POINT) {
        let far = self.px(6);
        let over = self.column_at(at);
        let Some(drag) = &mut self.drag else {
            return;
        };
        let moved = (at.x - drag.start.x).abs().max((at.y - drag.start.y).abs());
        drag.moving |= moved > far;
        if !drag.moving {
            return;
        }
        ui::SetCursor(ui::LoadCursorW(null_mut(), ui::IDC_HAND));
        let over = over.filter(|over| *over != drag.from);
        if drag.over != over {
            drag.over = over;
            win32::invalidate_tree(self.hwnd);
        }
    }

    fn client(&self) -> RECT {
        let mut rect = RECT::default();
        unsafe { ui::GetClientRect(self.hwnd, &mut rect) };
        rect
    }

    fn column(&self, index: usize) -> RECT {
        let client = self.client();
        let (edge, gap, index) = (self.px(EDGE), self.px(GAP), index as i32);
        let width = (client.right - 2 * edge - 2 * gap) / 3;
        let left = edge + index * (width + gap);
        RECT {
            left,
            top: self.px(TOP),
            right: left + width,
            bottom: client.bottom - self.px(2 * EDGE + KEY - 6),
        }
    }

    fn arrange(&self) {
        let place = |control, rect: RECT| unsafe {
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            ui::MoveWindow(control, rect.left, rect.top, width.max(1), height.max(1), 1);
        };
        for column in 0..3 {
            let room = self.column(column);
            let inner = inset(room, self.px(8));
            let top = room.top + self.px(HEAD);
            place(self.lists[column], RECT { top, ..inner });
        }
        let client = self.client();
        let top = client.bottom - self.px(EDGE - 4 + KEY);
        let bottom = top + self.px(KEY);
        let mut right = client.right - self.px(EDGE);
        let mut from_right = |width: i32| {
            let left = right - self.px(width);
            let rect = RECT {
                left,
                top,
                right,
                bottom,
            };
            right = left - self.px(8);
            rect
        };
        place(self.undo, from_right(84));
        place(self.note, from_right(136));
        place(self.add, from_right(132));
        let left = self.px(EDGE);
        let words = RECT {
            left,
            top,
            right,
            bottom,
        };
        place(self.words, words);
        unsafe { gdi::InvalidateRect(self.hwnd, null(), 0) };
    }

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
        let (title, below) = (line(18, 34), line(52, 22));
        canvas.text(&self.title, title, self.fonts.title, theme.text, LEFT);
        let empty = self.cards.iter().all(Vec::is_empty);
        let notice = match self.notice.as_str() {
            "" if empty => "No tasks in this note yet. Type the first one below.",
            "" => HINT,
            notice => notice,
        };
        canvas.text(notice, below, self.fonts.small, theme.text_muted, LEFT);
        for (index, column) in Column::ALL.into_iter().enumerate() {
            let room = self.column(index);
            let over = self.drag.as_ref().and_then(|drag| drag.over) == Some(index);
            let (width, edge) = if over {
                (2, theme.focus_ring)
            } else {
                (1, theme.border)
            };
            canvas.boxed(room, px(20), px(width), theme.surface, edge);
            let head = RECT {
                left: room.left + px(18),
                right: room.right - px(18),
                bottom: room.top + px(HEAD),
                ..room
            };
            canvas.text(column.title(), head, self.fonts.strong, theme.text, LEFT);
            let count = self.cards[index].len().to_string();
            canvas.text(&count, head, self.fonts.body, theme.text_muted, RIGHT);
        }
    }

    fn paint_card(&self, item: &controls::DRAWITEMSTRUCT, canvas: &mut Canvas) {
        let theme = canvas.theme;
        let column = (item.CtlID as i32 - IDC_LIST) as usize;
        let Some(card) = self.cards[column].get(item.itemID as usize) else {
            return;
        };
        let px = |value| self.px(value);
        let is = |state| item.itemState & state != 0;
        let face = inset(canvas.all, px(5));
        if is(controls::ODS_SELECTED) {
            let ring = if is(controls::ODS_FOCUS) {
                theme.focus_ring
            } else {
                theme.text_muted
            };
            canvas.boxed(inset(face, -px(4)), px(18), px(2), theme.surface, ring);
        }
        let ink = canvas.pastel(face, 14, COLORS[column]);
        let mut words = inset(face, px(12));
        if card.steps.1 > 0 {
            let steps = format!("{} of {}", card.steps.0, card.steps.1);
            let line = RECT {
                bottom: words.top + px(20),
                ..words
            };
            canvas.text(&steps, line, self.fonts.small, ink, RIGHT);
            words.right -= canvas.text_width(&steps, self.fonts.small) + px(10);
        }
        canvas.lines(&card.text, words, self.fonts.body, ink);
    }

    fn draw_item(&self, item: &controls::DRAWITEMSTRUCT) {
        let theme = self.brushes.theme();
        let rect = item.rcItem;
        if item.CtlType == controls::ODT_BUTTON {
            let look = match item.CtlID as i32 {
                IDC_ADD => Look::Primary,
                IDC_NOTE => Look::Soft,
                _ => Look::Quiet,
            };
            let face = button_face(item, look, 20, theme.background, theme, self.dpi);
            if let Some((mut canvas, color)) = face {
                let text = win32::window_text(item.hwndItem);
                canvas.text(&text, canvas.all, self.fonts.body, color, CENTER);
                canvas.present(item.hDC, rect.left, rect.top);
            }
            return;
        }
        // An empty list asks to paint its focus, as row -1.
        if item.itemID == u32::MAX {
            return;
        }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if let Some(mut canvas) = Canvas::new(width, height, theme, self.dpi) {
            canvas.fill(canvas.all, theme.surface);
            self.paint_card(item, &mut canvas);
            canvas.present(item.hDC, rect.left, rect.top);
        }
    }
}

unsafe fn state_of<'a>(hwnd: HWND) -> Option<&'a mut State> {
    (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *mut State).as_mut()
}

/// A column: clicks choose a card and can drag it to another one.
unsafe extern "system" fn list_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    _: usize,
    column: usize,
) -> isize {
    let parent = ui::GetParent(hwnd);
    let Some(state) = state_of(parent) else {
        return DefSubclassProc(hwnd, message, wparam, lparam);
    };
    let mut at = POINT {
        x: i32::from((lparam & 0xffff) as i16),
        y: i32::from(((lparam >> 16) & 0xffff) as i16),
    };
    match message {
        ui::WM_LBUTTONDOWN | ui::WM_LBUTTONDBLCLK => {
            // Windows' own answer would scroll and choose along with the mouse.
            let found = send(hwnd, ui::LB_ITEMFROMPOINT, 0, lparam);
            win32::focus(hwnd);
            if found >> 16 != 0 || state.cards[column].is_empty() {
                return 0;
            }
            state.choose(column, (found & 0xffff) as usize);
            if message == ui::WM_LBUTTONDBLCLK {
                state.open_note();
                return 0;
            }
            gdi::MapWindowPoints(hwnd, parent, &mut at, 1);
            state.drag = Some(Drag {
                from: column,
                start: at,
                moving: false,
                over: None,
            });
            input::SetCapture(hwnd);
            0
        }
        ui::WM_MOUSEMOVE if state.drag.is_some() => {
            gdi::MapWindowPoints(hwnd, parent, &mut at, 1);
            state.dragged(at);
            0
        }
        ui::WM_LBUTTONUP if state.drag.is_some() => {
            let over = state.drag.as_ref().and_then(|drag| drag.over);
            input::ReleaseCapture();
            if let Some(over) = over {
                ui::PostMessageW(parent, WM_DROP, over, 0);
            }
            0
        }
        ui::WM_CAPTURECHANGED => {
            if state.drag.take().is_some() {
                win32::invalidate_tree(parent);
            }
            0
        }
        ui::WM_KEYDOWN if state.key(column, wparam as u16) => 0,
        _ => DefSubclassProc(hwnd, message, wparam, lparam),
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    // Asked while the lists are made, before there is a state.
    if message == ui::WM_MEASUREITEM {
        let item = &mut *(lparam as *mut controls::MEASUREITEMSTRUCT);
        item.itemHeight = Metrics::scale(CARD, GetDpiForWindow(hwnd).max(96)) as u32;
        return 1;
    }
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_TIMER => {
            // Not while someone is in the middle of a word or a drag.
            let busy = state.main().is_none_or(|main| main.shown.typing_now());
            if !busy && state.drag.is_none() {
                state.look();
            }
        }
        ui::WM_SIZE => state.arrange(),
        ui::WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut ui::MINMAXINFO);
            info.ptMinTrackSize.x = state.px(SMALLEST.0);
            info.ptMinTrackSize.y = state.px(SMALLEST.1);
        }
        ui::WM_COMMAND => state.command((wparam & 0xffff) as i32, (wparam >> 16) as u32),
        WM_DROP => state.move_card(wparam.min(2)),
        ui::WM_DRAWITEM => {
            state.draw_item(&*(lparam as *const controls::DRAWITEMSTRUCT));
            return 1;
        }
        ui::WM_CTLCOLOREDIT => {
            return win32::static_colors(&state.brushes, wparam as gdi::HDC, true, false) as isize;
        }
        ui::WM_CTLCOLORLISTBOX => {
            // The colour of the column, kept by Windows itself.
            let color = super::colorref(state.brushes.theme().surface);
            gdi::SetDCBrushColor(wparam as gdi::HDC, color);
            return gdi::GetStockObject(gdi::DC_BRUSH) as isize;
        }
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
            state.set_look();
            let to = &*(lparam as *const RECT);
            let (width, height) = (to.right - to.left, to.bottom - to.top);
            let how = ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            ui::SetWindowPos(hwnd, null_mut(), to.left, to.top, width, height, how);
        }
        ui::WM_NCDESTROY => {
            let pointer = ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, 0) as *mut State;
            drop(Box::from_raw(pointer));
        }
        _ => return ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
    0
}
