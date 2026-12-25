//! The flashcards window: one card at a time, the question first.
//! It runs as its own process, `notepad cards`.

use crate::cards::Deck;
use crate::editor::{App, Config};
use crate::fs::RealFs;
use crate::vault::Date;
use design_tokens::ui::win32::canvas::{self, button_face, Canvas, Look, CENTER, LEFT, RIGHT};
use design_tokens::ui::win32::{self, AppClass, Brushes, IconKind};
use design_tokens::ui::Metrics;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi as hidpi;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const CLASS: &str = "LyfeOS.Notepad.Cards";
/// What the dialog keys send for Escape.
const IDC_CLOSE: usize = 2;
const IDC_SHOW: i32 = 100;
const IDC_AGAIN: i32 = 101;
const IDC_KNEW: i32 = 102;
const IDC_MORE: i32 = 103;
const GWLP_USERDATA: i32 = -21;
const EDGE: i32 = 20;
const BUTTON: i32 = 44;

struct State {
    deck: Result<Deck, String>,
    answer_shown: bool,
    problem: Option<String>,
    show: HWND,
    again: HWND,
    knew: HWND,
    more: HWND,
    dpi: u32,
    fonts: Fonts,
    brushes: Brushes,
}

struct Fonts {
    big: gdi::HFONT,
    answer: gdi::HFONT,
    body: gdi::HFONT,
    small: gdi::HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        let metrics = Metrics::standard();
        Self {
            big: win32::create_font(dpi, 28, true),
            answer: win32::create_font(dpi, 22, false),
            body: win32::create_font(dpi, metrics.font_body, false),
            small: win32::create_font(dpi, metrics.font_small, false),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.big, self.answer, self.body, self.small] {
            unsafe {
                gdi::DeleteObject(font);
            }
        }
    }
}

/// Opens the window, or brings the open one forward, and runs it.
pub fn run() -> Result<(), String> {
    let name = win32::wide(CLASS);
    let open = unsafe { ui::FindWindowW(name.as_ptr(), null()) };
    if !open.is_null() {
        unsafe {
            ui::ShowWindow(open, ui::SW_RESTORE);
            ui::SetForegroundWindow(open);
        }
        return Ok(());
    }
    let class = AppClass::register(CLASS, IconKind::Notepad, Some(window_proc))?;
    let hwnd = class.create("Flashcards", 600, 460, null())?;
    unsafe {
        if let Some(state) = state_of(hwnd) {
            state.refresh_theme(hwnd);
            state.update(hwnd);
        }
    }
    win32::message_loop()
}

fn today() -> Date {
    let mut now = Default::default();
    unsafe { GetLocalTime(&mut now) };
    let day = Date::from_ymd(now.wYear.into(), now.wMonth.into(), now.wDay.into());
    day.unwrap_or_else(|_| Date::today_utc())
}

fn load() -> Result<Deck, String> {
    let fs = Arc::new(RealFs::new());
    let config = Config::for_user();
    let data_dir = config.data_dir.clone();
    let mut app = App::new(fs.clone(), config);
    app.open_default_vault()
        .map_err(|error| error.to_string())?;
    let cards = app.vault_cards().map_err(|error| error.to_string())?;
    Deck::open(fs, &data_dir, cards, today()).map_err(|error| error.to_string())
}

impl State {
    fn new(hwnd: HWND) -> Self {
        let dpi = unsafe { hidpi::GetDpiForWindow(hwnd) }.max(96);
        let button = |id, text| {
            let button = win32::button(hwnd, id, text, 0, 0, 1, 1);
            canvas::watch_mouse(button);
            button
        };
        Self {
            deck: load(),
            answer_shown: false,
            problem: None,
            show: button(IDC_SHOW, "Show answer"),
            again: button(IDC_AGAIN, "Not yet"),
            knew: button(IDC_KNEW, "I knew it"),
            more: button(IDC_MORE, "Next round"),
            dpi,
            fonts: Fonts::new(dpi),
            brushes: Brushes::new(),
        }
    }

    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    /// Shows the buttons that fit the moment, with the keyboard on the main one.
    fn update(&self, hwnd: HWND) {
        let deck = self.deck.as_ref().ok();
        let asking = deck.is_some_and(|deck| deck.current().is_some());
        let more = deck.is_some_and(|deck| !asking && deck.waiting() > 0);
        let shown = [
            (self.show, asking && !self.answer_shown),
            (self.again, asking && self.answer_shown),
            (self.knew, asking && self.answer_shown),
            (self.more, more),
        ];
        let mut main = hwnd;
        for (button, visible) in shown {
            unsafe {
                ui::ShowWindow(button, if visible { ui::SW_SHOWNA } else { ui::SW_HIDE });
            }
            if visible {
                main = button;
            }
        }
        win32::focus(main);
        win32::invalidate_tree(hwnd);
    }

    fn arrange(&self, hwnd: HWND) {
        let mut client = RECT::default();
        unsafe {
            ui::GetClientRect(hwnd, &mut client);
        }
        let (edge, height, gap) = (self.px(EDGE), self.px(BUTTON), self.px(12));
        let (top, width) = (client.bottom - edge - height, client.right - 2 * edge);
        let half = (width - gap) / 2;
        for (button, left, width) in [
            (self.show, edge, width),
            (self.more, edge, width),
            (self.again, edge, half),
            (self.knew, edge + half + gap, half),
        ] {
            unsafe {
                ui::MoveWindow(button, left, top, width.max(1), height, 1);
            }
        }
        win32::invalidate_tree(hwnd);
    }

    fn paint(&self, canvas: &mut Canvas) {
        let theme = canvas.theme;
        canvas.fill(canvas.all, theme.background);
        let (edge, inner) = (canvas.px(EDGE), canvas.px(24));
        let mut card = canvas.all;
        card.left += edge;
        card.right -= edge;
        card.top += canvas.px(44);
        card.bottom -= edge + canvas.px(BUTTON + 16);
        let deck = match &self.deck {
            Ok(deck) => deck,
            Err(error) => {
                canvas.lines(error, card, self.fonts.body, theme.danger);
                return;
            }
        };
        let above = RECT {
            top: canvas.px(12),
            bottom: canvas.px(40),
            ..card
        };
        let Some(current) = deck.current() else {
            let waiting = format!("{} more cards are due today.", deck.waiting());
            let words = if deck.total() == 0 {
                (
                    "No cards yet",
                    "Tag a note #flashcards and write lines like  cat :: neko",
                )
            } else if deck.waiting() > 0 {
                ("Round finished", waiting.as_str())
            } else {
                (
                    "Nothing left today",
                    "Cards come back when it is their day.",
                )
            };
            canvas.empty_state(card, words, self.fonts.big, self.fonts.body);
            return;
        };
        let note = current.note.trim_end_matches(".md");
        canvas.text(note, above, self.fonts.small, theme.text_muted, LEFT);
        let (words, color) = match &self.problem {
            Some(problem) => (problem.clone(), theme.danger),
            None => (format!("{} left", deck.left()), theme.text_muted),
        };
        canvas.text(&words, above, self.fonts.small, color, RIGHT);
        let (radius, line) = (canvas.px(20), canvas.px(1));
        canvas.boxed(card, radius, line, theme.surface, theme.border);
        let middle = (card.top + card.bottom) / 2;
        let mut question = RECT {
            left: card.left + inner,
            top: card.top + inner,
            right: card.right - inner,
            bottom: card.bottom - inner,
        };
        if self.answer_shown {
            let rule = RECT {
                top: middle,
                bottom: middle + line,
                ..question
            };
            canvas.fill(rule, theme.border);
            let answer = RECT {
                top: middle + canvas.px(12),
                bottom: card.bottom - canvas.px(12),
                ..question
            };
            canvas.lines_centered(&current.answer, answer, self.fonts.answer, theme.accent);
            question.top = card.top + canvas.px(12);
            question.bottom = middle - canvas.px(12);
        }
        canvas.lines_centered(&current.question, question, self.fonts.big, theme.text);
    }

    fn draw_button(&self, item: &controls::DRAWITEMSTRUCT) {
        let theme = self.brushes.theme();
        let look = if item.CtlID == IDC_AGAIN as u32 {
            Look::Soft
        } else {
            Look::Primary
        };
        let face = button_face(item, look, 22, theme.background, theme, self.dpi);
        let Some((mut canvas, color)) = face else {
            return;
        };
        let text = win32::window_text(item.hwndItem);
        canvas.text(&text, canvas.all, self.fonts.body, color, CENTER);
        canvas.present(item.hDC, item.rcItem.left, item.rcItem.top);
    }

    fn command(&mut self, hwnd: HWND, id: i32) {
        let Ok(deck) = &mut self.deck else {
            return;
        };
        match id {
            IDC_SHOW => self.answer_shown = true,
            IDC_AGAIN | IDC_KNEW => match deck.answer(id == IDC_KNEW) {
                Ok(()) => {
                    self.problem = None;
                    self.answer_shown = false;
                }
                Err(error) => self.problem = Some(format!("Not saved: {error}")),
            },
            IDC_MORE => deck.next_round(),
            _ => return,
        }
        self.update(hwnd);
    }

    fn refresh_theme(&mut self, hwnd: HWND) {
        self.brushes.refresh();
        canvas::blend_title_bar(hwnd, &self.brushes.theme());
        win32::invalidate_tree(hwnd);
    }
}

unsafe fn state_of<'a>(hwnd: HWND) -> Option<&'a mut State> {
    (ui::GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == ui::WM_NCCREATE {
        let state = Box::new(State::new(hwnd));
        ui::SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        return 1;
    }
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_SIZE => state.arrange(hwnd),
        ui::WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut ui::MINMAXINFO);
            info.ptMinTrackSize.x = state.px(420);
            info.ptMinTrackSize.y = state.px(360);
        }
        ui::WM_DPICHANGED => {
            state.dpi = (wparam & 0xffff) as u32;
            state.fonts = Fonts::new(state.dpi);
            let to = &*(lparam as *const RECT);
            let (width, height) = (to.right - to.left, to.bottom - to.top);
            let how = ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            ui::SetWindowPos(hwnd, null_mut(), to.left, to.top, width, height, how);
        }
        ui::WM_COMMAND if wparam == IDC_CLOSE => {
            ui::DestroyWindow(hwnd);
        }
        ui::WM_COMMAND if wparam >> 16 == 0 => state.command(hwnd, wparam as i32),
        // Back from another window: the keyboard goes to the main button again.
        ui::WM_SETFOCUS => state.update(hwnd),
        ui::WM_KEYDOWN if wparam == 0x1B => {
            ui::DestroyWindow(hwnd);
        }
        ui::WM_DRAWITEM => {
            state.draw_button(&*(lparam as *const controls::DRAWITEMSTRUCT));
            return 1;
        }
        ui::WM_PAINT => {
            let mut paint = std::mem::zeroed();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            let mut client = RECT::default();
            ui::GetClientRect(hwnd, &mut client);
            let theme = state.brushes.theme();
            if let Some(mut canvas) = Canvas::new(client.right, client.bottom, theme, state.dpi) {
                state.paint(&mut canvas);
                canvas.present(hdc, 0, 0);
            }
            gdi::EndPaint(hwnd, &paint);
        }
        ui::WM_ERASEBKGND => return 1,
        ui::WM_SETTINGCHANGE | ui::WM_THEMECHANGED => state.refresh_theme(hwnd),
        ui::WM_DESTROY => ui::PostQuitMessage(0),
        ui::WM_NCDESTROY => {
            let pointer = ui::SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
            drop(Box::from_raw(pointer));
            return ui::DefWindowProcW(hwnd, message, wparam, lparam);
        }
        _ => return ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
    0
}
