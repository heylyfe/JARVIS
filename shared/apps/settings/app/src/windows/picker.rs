//! The menu that picks an engine and a model: engines on the left, the models
//! of the one that is chosen on the right, and a page that adds an engine.

use super::paint::{rect, Font};
use super::pictures::post;
use super::Fonts;
use design_tokens::ui::win32::canvas::{self, button_face, Canvas, Look, CENTER, LEFT};
use design_tokens::ui::win32::smooth::{centered, inset, mix};
use design_tokens::ui::win32::{self, wide, Brushes};
use design_tokens::ui::{Metrics, UiTheme};
use design_tokens::Rgb;
use settings_app::menu::{Line, Menu, Row, Side};
use settings_app::models::{Kind, Pick, Slot, Source};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as keys;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

pub const CLASS: &str = "LyfeOS.Settings.Models";
const SEARCH: i32 = 10;
const LIST: i32 = 11;
const NAME: i32 = 12;
const COMMAND: i32 = 13;
const CHECK: i32 = 14;
const BACK: i32 = 15;
const SIDE: i32 = 16;

/// In 96-DPI pixels.
const WIDTH: i32 = 640;
const HEIGHT: i32 = 600;
const SIDE_WIDTH: i32 = 220;
const TOP: i32 = 60;
const STAR: i32 = 44;

/// What the person did here, for the window that owns the menu.
pub enum Did {
    Picked(Slot, Option<Pick>),
    Starred(Pick),
    Remove(Source),
    /// A new program or engine, and its command or address.
    Try(Source),
    Closed,
}

struct State {
    hwnd: HWND,
    owner: HWND,
    search: HWND,
    side_list: HWND,
    list: HWND,
    name: HWND,
    command: HWND,
    check: HWND,
    back: HWND,
    theme: UiTheme,
    brushes: Brushes,
    raised: gdi::HBRUSH,
    dpi: u32,
    fonts: Fonts,
    menu: Menu,
    side: Vec<Side>,
    rows: Vec<Row>,
    /// The page on the right.
    place: String,
    /// The person chose a page or a row, so the page stays.
    chosen: bool,
    /// Engines whose long list is shown whole.
    all_of: Vec<String>,
    /// The page that adds one of this kind is shown.
    adding: Option<Kind>,
    /// Words under the two boxes.
    said: String,
    busy: bool,
    closing: bool,
}

impl Drop for State {
    fn drop(&mut self) {
        unsafe { gdi::DeleteObject(self.raised) };
    }
}

pub fn register() {
    super::register(CLASS, window_proc);
}

/// Opens the menu under `below`, which is on the screen.
pub fn open(
    owner: HWND,
    dpi: u32,
    theme: UiTheme,
    below: RECT,
    menu: Menu,
    adding: Option<Kind>,
) -> HWND {
    let px = |value| Metrics::scale(value, dpi);
    let mut screen = gdi::MONITORINFO {
        cbSize: size_of::<gdi::MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = gdi::MonitorFromWindow(owner, gdi::MONITOR_DEFAULTTONEAREST);
        gdi::GetMonitorInfoW(monitor, &mut screen);
        let work = screen.rcWork;
        let (width, gap) = (px(WIDTH), px(6));
        let height = px(HEIGHT).min(work.bottom - work.top - 2 * gap);
        let left = (below.right - width).clamp(work.left, (work.right - width).max(work.left));
        let under = below.bottom + gap;
        let top = if under + height <= work.bottom {
            under
        } else if below.top - gap - height >= work.top {
            below.top - gap - height
        } else {
            (work.bottom - gap - height).max(work.top)
        };
        let start = Box::into_raw(Box::new((dpi, theme, menu, adding)));
        let hwnd = ui::CreateWindowExW(
            ui::WS_EX_TOOLWINDOW | ui::WS_EX_CONTROLPARENT,
            wide(CLASS).as_ptr(),
            wide("Pick a model").as_ptr(),
            ui::WS_POPUP | ui::WS_CLIPCHILDREN,
            left,
            top,
            width,
            height,
            owner,
            null_mut(),
            null_mut(),
            start.cast(),
        );
        if let Some(state) = state_of(hwnd) {
            ui::ShowWindow(hwnd, ui::SW_SHOW);
            win32::focus(if adding.is_some() {
                state.name
            } else {
                state.search
            });
        }
        hwnd
    }
}

/// Shows what is known now. The place in the list stays.
pub fn show(hwnd: HWND, menu: Menu) {
    if let Some(state) = unsafe { state_of(hwnd) } {
        state.menu = menu;
        state.fill_side();
        state.fill(true);
    }
}

/// The answer to `Did::Try`: the page of the new one, or why it was not added.
pub fn tried(hwnd: HWND, result: Result<String, String>) {
    if let Some(state) = unsafe { state_of(hwnd) } {
        state.busy = false;
        match result {
            Ok(place) => {
                state.turn(None);
                state.go(place);
            }
            Err(why) => state.said = why,
        }
        unsafe {
            keys::EnableWindow(state.check, 1);
            gdi::InvalidateRect(hwnd, null(), 1);
        }
    }
}

/// The logo of what runs a model, or its first letter on a pastel.
pub fn mark(paint: &mut Canvas, area: RECT, pick: &Pick, name: &str, font: gdi::HFONT) {
    let command = ai_cli::command_words(&pick.address);
    let program = command.first().map_or("", |word| {
        let file = word.rsplit(['/', '\\']).next().unwrap_or(word);
        file.split('.').next().unwrap_or(file)
    });
    let svg = match (&*pick.engine, program) {
        ("claude code" | "claude api", _) => include_str!("../../art/cli/claude.svg"),
        ("codex" | "openai api", _) => include_str!("../../art/cli/openai.svg"),
        ("mistral api", _) | ("cli", "vibe-acp") => include_str!("../../art/cli/mistralai.svg"),
        ("cli", "opencode") => include_str!("../../art/cli/opencode.svg"),
        ("cli", "gemini") => include_str!("../../art/cli/googlegemini.svg"),
        ("cli", "copilot") => include_str!("../../art/cli/githubcopilot.svg"),
        ("cli", "cursor-agent") => include_str!("../../art/cli/cursor.svg"),
        ("cli", "qwen") => include_str!("../../art/cli/qwen.svg"),
        _ => "",
    };
    if svg.is_empty() {
        let color = ["sakura", "sky", "matcha", "lilac"][name.len() % 4];
        let words = paint.pastel(area, 6, color);
        let first: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
        paint.text(&first, area, font, words, CENTER);
        return;
    }
    let color = paint.theme.text;
    drawing(paint, svg, area, color, None);
}

fn hex(color: Rgb) -> String {
    let value = design_tokens::ui::colorref(color);
    let [r, g, b, _] = value.to_le_bytes();
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn drawing(paint: &mut Canvas, svg: &str, area: RECT, color: Rgb, fill: Option<Rgb>) {
    let svg = svg
        .replace("currentColor", &hex(color))
        .replace("FILL", &fill.map_or("none".into(), hex));
    let icon = win32::svg_icon(&svg, area.right - area.left);
    paint.icon(icon, area);
    unsafe { ui::DestroyIcon(icon) };
}

impl State {
    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    fn client(&self) -> RECT {
        let mut client = RECT::default();
        unsafe { ui::GetClientRect(self.hwnd, &mut client) };
        client
    }

    fn send(&self, message: u32, wparam: usize, lparam: isize) -> isize {
        unsafe { ui::SendMessageW(self.list, message, wparam, lparam) }
    }

    fn send_side(&self, message: u32, wparam: usize, lparam: isize) -> isize {
        unsafe { ui::SendMessageW(self.side_list, message, wparam, lparam) }
    }

    fn side_height(&self, side: &Side) -> i32 {
        self.px(match side {
            Side::Head(_) => 42,
            _ => 36,
        })
    }

    /// Shows the engines, with the one marked whose page is open.
    fn fill_side(&mut self) {
        let side = self.menu.side();
        let has = |place: &str| side.iter().any(|s| s.place().as_deref() == Some(place));
        if !self.chosen || !has(&self.place) {
            self.place = self.menu.start();
        }
        if side != self.side {
            let top = self.send_side(ui::LB_GETTOPINDEX, 0, 0);
            self.side = side;
            self.send_side(ui::WM_SETREDRAW, 0, 0);
            self.send_side(ui::LB_RESETCONTENT, 0, 0);
            for side in &self.side {
                let words = wide(&side.words());
                self.send_side(ui::LB_ADDSTRING, 0, words.as_ptr() as isize);
            }
            self.send_side(ui::LB_SETTOPINDEX, top.max(0) as usize, 0);
            self.send_side(ui::WM_SETREDRAW, 1, 0);
            unsafe { gdi::InvalidateRect(self.side_list, null(), 1) };
        }
        let open = |side: &Side| side.place().as_ref() == Some(&self.place);
        if let Some(open) = self.side.iter().position(open) {
            self.send_side(ui::LB_SETCURSEL, open, 0);
        }
    }

    /// Opens a page on the right.
    fn go(&mut self, place: String) {
        self.chosen = true;
        self.place = place;
        self.fill_side();
        if unsafe { ui::GetWindowTextLengthW(self.search) } > 0 {
            // This fills the list too.
            win32::set_text(self.search, "");
        } else {
            self.fill(false);
        }
    }

    fn press_side(&mut self, index: usize) {
        match &self.side[index] {
            Side::None { .. } => {
                self.close();
                self.tell(Did::Picked(self.menu.slot, None));
            }
            Side::Add(kind) => self.turn(Some(*kind)),
            side => {
                if let Some(place) = side.place() {
                    self.go(place);
                }
            }
        }
    }

    /// Moves on the left side, and opens the page of what is marked.
    fn step_side(&mut self, by: isize) {
        let at = self.send_side(ui::LB_GETCURSEL, 0, 0);
        let last = self.side.len() as isize - 1;
        let mut to = at.saturating_add(by).clamp(0, last);
        while !self.side[to as usize].can_press() {
            to += if to < at { -1 } else { 1 };
        }
        self.send_side(ui::LB_SETCURSEL, to as usize, 0);
        if let Some(place) = self.side[to as usize].place() {
            self.go(place);
        }
    }

    fn tell(&self, did: Did) {
        post(self.owner as isize, super::WM_PICKER, 0, did);
    }

    fn close(&mut self) {
        if !std::mem::replace(&mut self.closing, true) {
            unsafe { ui::PostMessageW(self.hwnd, ui::WM_CLOSE, 0, 0) };
        }
    }

    fn height(&self, row: &Row) -> i32 {
        self.px(match row {
            Row::Head(_) => 52,
            // About 65 letters fit on a line.
            Row::Note(words) => 12 + 20 * (1 + words.len() as i32 / 65),
            _ => 40,
        })
    }

    fn fill(&mut self, stay: bool) {
        let top = self.send(ui::LB_GETTOPINDEX, 0, 0);
        let before = self.marked().map(|index| (index, self.rows[index].clone()));
        let rows = self
            .menu
            .rows(&self.place, &win32::window_text(self.search), &self.all_of);
        if stay && rows == self.rows {
            return;
        }
        self.rows = rows;
        self.send(ui::WM_SETREDRAW, 0, 0);
        self.send(ui::LB_RESETCONTENT, 0, 0);
        for row in &self.rows {
            let words = wide(&row.words());
            self.send(ui::LB_ADDSTRING, 0, words.as_ptr() as isize);
        }
        let of = |row: &Row| match row {
            Row::Model(line) => Some(line.pick.clone()),
            _ => None,
        };
        let same = before.as_ref().filter(|_| stay).and_then(|(_, marked)| {
            let same = |row: &Row| *row == *marked || (of(row).is_some() && of(row) == of(marked));
            self.rows.iter().position(same)
        });
        let searching = unsafe { ui::GetWindowTextLengthW(self.search) } > 0;
        let now = |row: &Row| matches!(row, Row::Model(Line { now: true, .. }));
        let start = match same {
            Some(same) => Some(same),
            None if searching => self.rows.iter().position(Row::can_press),
            None => self.rows.iter().position(now),
        };
        self.send(ui::LB_SETCURSEL, start.map_or(usize::MAX, |s| s), 0);
        if stay {
            // What is under the mouse stays there when rows come or go above.
            let moved = match (before, same) {
                (Some((before, _)), Some(same)) => same as isize - before as isize,
                _ => 0,
            };
            let top = if top == 0 { 0 } else { (top + moved).max(0) };
            self.send(ui::LB_SETTOPINDEX, top as usize, 0);
        }
        self.send(ui::WM_SETREDRAW, 1, 0);
        unsafe { gdi::InvalidateRect(self.list, null(), 1) };
    }

    /// The row that has the keyboard or the mouse.
    fn marked(&self) -> Option<usize> {
        let index = self.send(ui::LB_GETCURSEL, 0, 0);
        usize::try_from(index)
            .ok()
            .filter(|index| *index < self.rows.len())
    }

    /// Moves by `by` rows that can be pressed.
    fn step(&self, by: isize) {
        let mut at = self.marked().map_or(-1, |index| index as isize);
        let mut left = by.abs();
        let mut last = at;
        while left > 0 {
            at += by.signum();
            match usize::try_from(at).ok().and_then(|at| self.rows.get(at)) {
                Some(row) if row.can_press() => {
                    last = at;
                    left -= 1;
                }
                Some(_) => {}
                None => break,
            }
        }
        if last >= 0 {
            self.send(ui::LB_SETCURSEL, last as usize, 0);
            // The heading of the first row comes into sight with it.
            if last == 1 || self.rows[..last as usize].iter().all(|r| !r.can_press()) {
                self.send(ui::LB_SETTOPINDEX, 0, 0);
            }
        }
    }

    /// From the engines to the models of the one that is open.
    fn enter_models(&mut self) {
        self.chosen = true;
        win32::focus(self.list);
        if self.marked().is_none() {
            self.step(1);
        }
    }

    fn press(&mut self, index: usize) {
        match self.rows[index].clone() {
            Row::Model(line) => {
                // Gone before the owner saves, which takes a moment.
                self.close();
                self.tell(Did::Picked(self.menu.slot, Some(line.pick)));
            }
            Row::More(key, _) => {
                self.all_of.push(key);
                self.fill(true);
            }
            Row::Remove(source) => self.tell(Did::Remove(source)),
            Row::Head(_) | Row::Note(_) => {}
        }
    }

    fn star(&self, index: usize) {
        if let Row::Model(Line {
            pick,
            star: Some(_),
            ..
        }) = &self.rows[index]
        {
            self.tell(Did::Starred(pick.clone()));
        }
    }

    /// To the page that adds one of this kind, or back.
    fn turn(&mut self, adding: Option<Kind>) {
        self.adding = adding;
        self.said.clear();
        self.layout();
        if adding.is_none() {
            // Not the row that adds, but the page that is open.
            self.fill_side();
            for edit in [self.name, self.command] {
                win32::set_text(edit, "");
            }
        }
        win32::focus(if adding.is_some() {
            self.name
        } else {
            self.search
        });
        unsafe { gdi::InvalidateRect(self.hwnd, null(), 1) };
    }

    fn layout(&self) {
        let all = self.client();
        let side = self.px(12);
        let width = all.right - 2 * side;
        let place = |hwnd: HWND, area: RECT, shown: bool| unsafe {
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            ui::MoveWindow(hwnd, area.left, area.top, width, height, 1);
            ui::ShowWindow(hwnd, if shown { ui::SW_SHOW } else { ui::SW_HIDE });
        };
        let adding = self.adding.is_some();
        place(
            self.search,
            rect(side, side, width, self.px(TOP - 22)),
            !adding,
        );
        let line = self.px(1);
        let list = RECT {
            left: self.px(SIDE_WIDTH + 6),
            top: self.px(TOP),
            right: all.right - line - self.px(2),
            bottom: all.bottom - self.px(8),
        };
        place(self.list, list, !adding);
        let engines = RECT {
            left: line + self.px(6),
            right: self.px(SIDE_WIDTH - 4),
            ..list
        };
        place(self.side_list, engines, !adding);
        let side = self.px(20);
        let width = all.right - 2 * side;
        let box_at = |top: i32| rect(side, self.px(top), width, self.px(38));
        place(self.name, box_at(112), adding);
        place(self.command, box_at(188), adding);
        let button = |left: i32, width: i32| {
            rect(
                left,
                all.bottom - self.px(20 + 38),
                self.px(width),
                self.px(38),
            )
        };
        place(self.check, button(side, 150), adding);
        place(self.back, button(side + self.px(160), 90), adding);
    }

    fn draw(&self, hdc: gdi::HDC) {
        let all = self.client();
        let theme = self.theme;
        let Some(mut paint) = Canvas::new(all.right, all.bottom, theme, self.dpi) else {
            return;
        };
        paint.fill(paint.all, theme.border);
        paint.fill(inset(paint.all, self.px(1)), theme.surface);
        if let Some(kind) = self.adding {
            let side = self.px(20);
            let width = all.right - 2 * side;
            let line = |top: i32, height: i32| rect(side, self.px(top), width, self.px(height));
            let get = |font| self.fonts.get(font);
            let (text, muted) = (theme.text, theme.text_muted);
            let [title, about, what, such] = match kind {
                Kind::Own => [
                    "Add your own engine",
                    "Any engine on this PC that talks like OpenAI's, such as one for CUDA.",
                    "Address",
                    "Such as 127.0.0.1:8000. Start the engine and load a model first.",
                ],
                _ => [
                    "Add a CLI",
                    "It has to speak ACP, the Agent Client Protocol.",
                    "Command",
                    "Such as goose acp. Sign in to it in a terminal first.",
                ],
            };
            paint.text(title, line(18, 30), get(Font::Head), text, LEFT);
            paint.text(about, line(50, 22), get(Font::Small), muted, LEFT);
            paint.text("Name", line(86, 22), get(Font::Body), text, LEFT);
            paint.text(what, line(162, 22), get(Font::Body), text, LEFT);
            paint.text(such, line(230, 22), get(Font::Small), muted, LEFT);
            paint.lines(&self.said, line(270, 120), get(Font::Body), text);
        } else {
            let thick = self.px(1).max(1);
            let (left, top) = (self.px(SIDE_WIDTH), self.px(TOP));
            let high = all.bottom - top - self.px(12);
            paint.fill(rect(left, top, thick, high), theme.border);
        }
        paint.present(hdc, 0, 0);
    }

    /// The face under a row that is marked.
    fn draw_marked(&self, paint: &mut Canvas) {
        let theme = self.theme;
        let face = inset(paint.all, self.px(1));
        let high = theme.name == "high-contrast";
        let fill = if high {
            theme.surface
        } else {
            mix(theme.surface, theme.text, 0.08)
        };
        let edge = if high { theme.focus_ring } else { fill };
        paint.boxed(face, self.px(10), self.px(1), fill, edge);
    }

    /// The tick beside the one in use, with its middle at `x`.
    fn draw_tick(&self, paint: &mut Canvas, x: i32) {
        let (x, y) = (x as f32, paint.all.bottom as f32 / 2.0);
        let one = self.px(1) as f32;
        let at = |dx: f32, dy: f32| (x + dx * one, y + dy * one);
        let color = self.theme.accent;
        paint.stroke(at(-5.0, 0.0), at(-1.5, 3.5), 2.0 * one, color);
        paint.stroke(at(-1.5, 3.5), at(5.0, -4.0), 2.0 * one, color);
    }

    fn draw_side(&self, item: &controls::DRAWITEMSTRUCT) {
        let Some(side) = self.side.get(item.itemID as usize) else {
            return;
        };
        let area = item.rcItem;
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let theme = self.theme;
        let Some(mut paint) = Canvas::new(width, height, theme, self.dpi) else {
            return;
        };
        paint.fill(paint.all, theme.surface);
        if item.itemState & controls::ODS_SELECTED != 0 {
            self.draw_marked(&mut paint);
        }
        let get = |font| self.fonts.get(font);
        let edge = self.px(10);
        let words = |left: i32, right: i32| RECT {
            left,
            top: 0,
            right,
            bottom: height,
        };
        let logo = centered(words(edge, edge + self.px(20)), self.px(20));
        let left = logo.right + edge;
        let middle = ((logo.left + logo.right) as f32 / 2.0, height as f32 / 2.0);
        let (name, now) = match side {
            Side::Head(name) => {
                // A line between groups, as in the list of models.
                let thick = self.px(1).max(1);
                let line = rect(edge, self.px(6), width - 2 * edge, thick);
                paint.fill(line, theme.border);
                let area = RECT {
                    top: self.px(12),
                    ..words(edge, width - edge)
                };
                paint.text(name, area, get(Font::Small), theme.text_muted, LEFT);
                return paint.present(item.hDC, item.rcItem.left, item.rcItem.top);
            }
            Side::None { name, now } => {
                let arm = self.px(5) as f32;
                let thick = self.px(2) as f32;
                let (x, y) = middle;
                paint.stroke((x - arm, y), (x + arm, y), thick, theme.text_muted);
                (name.as_str(), *now)
            }
            Side::Starred => {
                let svg = include_str!("../../art/cli/star.svg");
                let star = centered(logo, self.px(18));
                drawing(&mut paint, svg, star, theme.accent, Some(theme.accent));
                ("Starred", false)
            }
            Side::Engine(engine) => {
                let name = engine.source.name.as_str();
                let of = engine.source.pick("");
                mark(&mut paint, logo, &of, name, get(Font::Small));
                if engine.runs && !engine.now {
                    // A dot for an engine that runs. Its page says it in words.
                    let (x, y) = ((width - edge - self.px(7)) as f32, middle.1);
                    paint.stroke((x, y), (x + 0.1, y), self.px(7) as f32, theme.accent);
                }
                (name, engine.now)
            }
            Side::Add(_) => {
                let (arm, thick) = (self.px(5) as f32, self.px(2) as f32);
                let (x, y) = middle;
                paint.stroke((x - arm, y), (x + arm, y), thick, theme.accent);
                paint.stroke((x, y - arm), (x, y + arm), thick, theme.accent);
                ("", false)
            }
        };
        let (name, color) = match side {
            Side::Add(_) => (side.words(), theme.accent),
            Side::Engine(engine) if engine.missing => (name.to_owned(), theme.text_muted),
            _ => (name.to_owned(), theme.text),
        };
        if now {
            self.draw_tick(&mut paint, width - edge - self.px(6));
        }
        let font = get(if now { Font::Bold } else { Font::Body });
        let area = words(left, width - edge - self.px(18));
        paint.text(&name, area, font, color, LEFT);
        paint.present(item.hDC, item.rcItem.left, item.rcItem.top);
    }

    fn draw_row(&self, item: &controls::DRAWITEMSTRUCT) {
        let Some(row) = self.rows.get(item.itemID as usize) else {
            return;
        };
        let area = item.rcItem;
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let theme = self.theme;
        let Some(mut paint) = Canvas::new(width, height, theme, self.dpi) else {
            return;
        };
        paint.fill(paint.all, theme.surface);
        let marked = item.itemState & controls::ODS_SELECTED != 0;
        let (side, gap) = (self.px(14), self.px(10));
        let get = |font| self.fonts.get(font);
        if marked && row.can_press() {
            self.draw_marked(&mut paint);
        }
        let words = |left: i32, right: i32| RECT {
            left,
            top: 0,
            right,
            bottom: height,
        };
        match row {
            Row::Head(head) => {
                let mut left = side;
                // A line between groups, so not above the first row.
                if item.itemID > 0 {
                    let (y, thick) = (self.px(8), self.px(1).max(1));
                    let line = RECT {
                        left: side,
                        top: y,
                        right: width - side,
                        bottom: y + thick,
                    };
                    paint.fill(line, theme.border);
                }
                // A little lower, so that it belongs to what is below.
                let down = |area: RECT| RECT {
                    top: area.top + self.px(12),
                    ..area
                };
                if let Some(of) = &head.of {
                    let logo = centered(down(words(left, left + self.px(20))), self.px(20));
                    mark(&mut paint, logo, of, &head.name, get(Font::Small));
                    left = logo.right + gap;
                }
                let end = paint.text_width(&head.end, get(Font::Small));
                let right = width - side;
                let muted = theme.text_muted;
                let name = down(words(left, right - end - gap));
                paint.text(&head.name, name, get(Font::Bold), muted, LEFT);
                let end = down(words(right - end, right));
                paint.text(&head.end, end, get(Font::Small), muted, LEFT);
            }
            Row::Note(note) => {
                let area = inset(words(side - self.px(4), width - side), self.px(4));
                paint.lines(note, area, get(Font::Small), theme.text_muted);
            }
            Row::Model(line) => self.draw_line(&mut paint, line),
            Row::More(..) | Row::Remove(_) => {
                let color = match row {
                    Row::Remove(_) => theme.text_muted,
                    _ => theme.accent,
                };
                let area = words(side, width - side);
                paint.text(&row.words(), area, get(Font::Body), color, LEFT);
            }
        }
        paint.present(item.hDC, area.left, area.top);
    }

    fn draw_line(&self, paint: &mut Canvas, line: &Line) {
        let (width, height) = (paint.all.right, paint.all.bottom);
        let theme = self.theme;
        let side = self.px(14);
        let star = if line.star.is_some() {
            self.px(STAR)
        } else {
            side
        };
        let words = |left: i32, right: i32| RECT {
            left,
            top: 0,
            right,
            bottom: height,
        };
        let font = self
            .fonts
            .get(if line.now { Font::Bold } else { Font::Body });
        let small = self.fonts.get(Font::Small);
        let mut left = side;
        if !line.from.is_empty() {
            let logo = centered(words(left, left + self.px(18)), self.px(18));
            mark(paint, logo, &line.pick, &line.from, small);
            left = logo.right + self.px(10);
        }
        let mut right = width - star;
        if line.now {
            self.draw_tick(paint, right - self.px(12));
            right -= self.px(28);
        }
        let tag = if line.default { "Default" } else { "" };
        let tag_width = match tag {
            "" => 0,
            tag => paint.text_width(tag, small) + self.px(16),
        };
        let name_width = paint.text_width(&line.name, font);
        let end = (left + name_width).min(right - tag_width - self.px(8));
        paint.text(&line.name, words(left, end), font, theme.text, LEFT);
        if !tag.is_empty() {
            let high = self.px(22);
            let area = rect(end + self.px(8), (height - high) / 2, tag_width, high);
            let fill = mix(theme.surface, theme.text, 0.10);
            paint.boxed(area, self.px(7), self.px(1), fill, fill);
            paint.text(tag, area, small, theme.text_muted, CENTER);
        }
        if let Some(on) = line.star {
            let area = centered(words(width - star, width), self.px(18));
            let color = if on { theme.accent } else { theme.text_muted };
            let svg = include_str!("../../art/cli/star.svg");
            drawing(paint, svg, area, color, on.then_some(color));
        }
    }

    fn draw_button(&self, item: &controls::DRAWITEMSTRUCT) {
        let (words, look) = match item.CtlID as i32 {
            CHECK if self.busy => ("Checking", Look::Primary),
            CHECK => ("Check and add", Look::Primary),
            _ => ("Back", Look::Soft),
        };
        let theme = self.theme;
        let face = button_face(item, look, 18, theme.surface, theme, self.dpi);
        if let Some((mut paint, color)) = face {
            let font = self.fonts.get(Font::Bold);
            paint.text(words, paint.all, font, color, CENTER);
            paint.present(item.hDC, 0, 0);
        }
    }

    fn check(&mut self) {
        if self.busy {
            return;
        }
        let text = |edit| win32::window_text(edit).trim().to_owned();
        let Some(kind) = self.adding else {
            return;
        };
        let (name, address) = (text(self.name), text(self.command));
        let address = match kind {
            Kind::Own if !address.is_empty() => settings_app::local::address(&address),
            _ => Ok(address),
        };
        match address {
            _ if name.is_empty() => self.said = "Type a name first.".into(),
            Err(why) => self.said = why,
            Ok(address) => {
                self.busy = true;
                self.said = match kind {
                    Kind::Own => "Asking it for its models.",
                    _ => "Starting it to ask for its models.",
                }
                .into();
                unsafe { keys::EnableWindow(self.check, 0) };
                self.tell(Did::Try(Source {
                    name,
                    engine: if kind == Kind::Own { "other" } else { "cli" }.into(),
                    address,
                    kind,
                }));
            }
        }
        unsafe { gdi::InvalidateRect(self.hwnd, null(), 1) };
    }

    fn command(&mut self, id: i32, code: u32) {
        let clicked = [ui::BN_CLICKED, ui::BN_DOUBLECLICKED].contains(&code);
        match id {
            // Enter and Escape, wherever the keyboard is.
            1 if self.adding.is_some() => {
                if unsafe { keys::GetFocus() } == self.back {
                    self.turn(None);
                } else {
                    self.check();
                }
            }
            1 if unsafe { keys::GetFocus() } == self.side_list => {
                let at = self.send_side(ui::LB_GETCURSEL, 0, 0);
                if let Some(side) = usize::try_from(at).ok().and_then(|at| self.side.get(at)) {
                    if side.place().is_some() {
                        self.enter_models();
                    } else {
                        self.press_side(at as usize);
                    }
                }
            }
            1 => {
                if let Some(index) = self.marked() {
                    self.press(index);
                }
            }
            2 if self.adding.is_some() => self.turn(None),
            2 => self.close(),
            SEARCH if code == ui::EN_CHANGE => self.fill(false),
            CHECK if clicked => self.check(),
            BACK if clicked => self.turn(None),
            _ => {}
        }
    }

    /// The row under a point of one of the lists.
    fn row_at(&self, list: HWND, lparam: isize) -> Option<(usize, i32)> {
        let found = unsafe { ui::SendMessageW(list, ui::LB_ITEMFROMPOINT, 0, lparam) };
        let outside = (found >> 16) & 0xFFFF != 0;
        let index = (found & 0xFFFF) as usize;
        let count = if list == self.list {
            self.rows.len()
        } else {
            self.side.len()
        };
        let x = i32::from(lparam as i16);
        (!outside && index < count).then_some((index, x))
    }
}

/// The keys and the mouse, for the search box and the list.
unsafe extern "system" fn keys_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    _: usize,
) -> isize {
    let Some(state) = state_of(ui::GetParent(hwnd)) else {
        return DefSubclassProc(hwnd, message, wparam, lparam);
    };
    let on_side = id as i32 == SIDE;
    let on_list = id as i32 == LIST || on_side;
    match message {
        ui::WM_KEYDOWN => {
            let ctrl = keys::GetKeyState(i32::from(keys::VK_CONTROL)) < 0;
            let by = match wparam as u16 {
                keys::VK_DOWN => 1,
                keys::VK_UP => -1,
                keys::VK_NEXT => 8,
                keys::VK_PRIOR => -8,
                keys::VK_HOME if on_list => -isize::MAX,
                keys::VK_END if on_list => isize::MAX,
                keys::VK_D if ctrl => {
                    if let Some(index) = state.marked() {
                        state.star(index);
                    }
                    return 0;
                }
                _ => 0,
            };
            // Left and right go from one side to the other.
            match wparam as u16 {
                keys::VK_LEFT if on_list && !on_side => {
                    win32::focus(state.side_list);
                    return 0;
                }
                keys::VK_RIGHT if on_side => {
                    state.enter_models();
                    return 0;
                }
                _ => {}
            }
            if by != 0 && on_side {
                state.step_side(by);
                return 0;
            }
            if by != 0 {
                state.chosen = true;
                // On the list itself, so that Narrator reads each row.
                if !on_list {
                    win32::focus(state.list);
                }
                state.step(by);
                return 0;
            }
        }
        // Typing goes on in the search box.
        ui::WM_CHAR if on_list => {
            win32::focus(state.search);
            let end = usize::MAX;
            ui::SendMessageW(state.search, controls::EM_SETSEL, end, end as isize);
            return ui::SendMessageW(state.search, message, wparam, lparam);
        }
        ui::WM_MOUSEWHEEL if !on_list => {
            return ui::SendMessageW(state.list, message, wparam, lparam);
        }
        // Ctrl+D would ring otherwise.
        ui::WM_CHAR if wparam == 4 => return 0,
        ui::WM_MOUSEMOVE if on_side => return 0,
        ui::WM_MOUSEMOVE if on_list => {
            if let Some((index, _)) = state.row_at(hwnd, lparam) {
                if state.rows[index].can_press() && state.marked() != Some(index) {
                    let top = state.send(ui::LB_GETTOPINDEX, 0, 0);
                    state.send(ui::LB_SETCURSEL, index, 0);
                    // A row that shows only half must not pull the list along.
                    state.send(ui::LB_SETTOPINDEX, top as usize, 0);
                }
            }
            return 0;
        }
        ui::WM_LBUTTONDOWN | ui::WM_LBUTTONDBLCLK if on_list => return 0,
        ui::WM_LBUTTONUP if on_side => {
            if let Some((index, _)) = state.row_at(hwnd, lparam) {
                if state.side[index].can_press() {
                    state.press_side(index);
                }
            }
            return 0;
        }
        ui::WM_LBUTTONUP if on_list => {
            if let Some((index, x)) = state.row_at(hwnd, lparam) {
                let mut client = RECT::default();
                ui::GetClientRect(hwnd, &mut client);
                let has_star =
                    matches!(&state.rows[index], Row::Model(line) if line.star.is_some());
                if has_star && x >= client.right - state.px(STAR) {
                    state.star(index);
                } else {
                    state.press(index);
                }
            }
            return 0;
        }
        _ => {}
    }
    let result = DefSubclassProc(hwnd, message, wparam, lparam);
    if !on_list && super::wipes_search(message) {
        let font = state.fonts.get(Font::Body);
        super::draw_search(hwnd, "Find a model", &state.theme, state.dpi, font);
    }
    result
}

unsafe fn state_of<'a>(hwnd: HWND) -> Option<&'a mut State> {
    if hwnd.is_null() {
        return None;
    }
    (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *mut State).as_mut()
}

fn create(hwnd: HWND, dpi: u32, theme: UiTheme, menu: Menu, adding: Option<Kind>) {
    let edit = |id: i32, says: &str| {
        // A hidden label just before the box is its name for Narrator.
        let label = win32::static_control(hwnd, 0, says, 0, 0, 0, 0);
        unsafe { ui::ShowWindow(label, ui::SW_HIDE) };
        let edit = win32::edit(hwnd, id, "", 0, 0, 1, 1, false, false);
        win32::field_on_card(edit);
        edit
    };
    let search = edit(SEARCH, "Find a model");
    let style = ui::WS_CHILD
        | ui::WS_TABSTOP
        | ui::WS_VSCROLL
        | (ui::LBS_OWNERDRAWVARIABLE | ui::LBS_HASSTRINGS | ui::LBS_NOINTEGRALHEIGHT) as u32;
    let side_list = win32::control(hwnd, SIDE, "ListBox", "Engines", style, 0, 0, 1, 1);
    let list = win32::control(hwnd, LIST, "ListBox", "Models", style, 0, 0, 1, 1);
    let (name, command) = (edit(NAME, "Name"), edit(COMMAND, "Command or address"));
    let button = |id: i32, words: &str| {
        let button = win32::button(hwnd, id, words, 0, 0, 1, 1);
        canvas::watch_mouse(button);
        button
    };
    let (check, back) = (button(CHECK, "Check and add"), button(BACK, "Back"));
    let state = Box::new(State {
        hwnd,
        owner: unsafe { ui::GetWindow(hwnd, ui::GW_OWNER) },
        search,
        side_list,
        list,
        name,
        command,
        check,
        back,
        theme,
        brushes: Brushes::new(),
        raised: unsafe { gdi::CreateSolidBrush(design_tokens::ui::colorref(theme.surface)) },
        dpi,
        fonts: Fonts::new(dpi),
        menu,
        side: Vec::new(),
        rows: Vec::new(),
        place: String::new(),
        chosen: false,
        all_of: Vec::new(),
        adding,
        said: String::new(),
        busy: false,
        closing: false,
    });
    for edit in [search, name, command] {
        win32::set_font(edit, state.fonts.get(Font::Body));
    }
    canvas::theme_scroll_bars(list, &theme);
    canvas::theme_scroll_bars(side_list, &theme);
    canvas::blend_title_bar(hwnd, &theme);
    canvas::round_corners(hwnd);
    unsafe {
        // Room for the magnifier.
        let margin = Metrics::scale(24, dpi) as isize;
        ui::SendMessageW(search, super::EM_SETMARGINS, super::EC_LEFTMARGIN, margin);
        SetWindowSubclass(search, Some(keys_proc), SEARCH as usize, 0);
        SetWindowSubclass(side_list, Some(keys_proc), SIDE as usize, 0);
        SetWindowSubclass(list, Some(keys_proc), LIST as usize, 0);
        state.layout();
        // The list asks for the height of each row while it fills.
        let state = Box::into_raw(state);
        ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, state as isize);
        (*state).fill_side();
        (*state).fill(false);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == ui::WM_CREATE {
        let start = &*(lparam as *const ui::CREATESTRUCTW);
        let start = Box::from_raw(start.lpCreateParams as *mut (u32, UiTheme, Menu, Option<Kind>));
        create(hwnd, start.0, start.1, start.2, start.3);
        return 0;
    }
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_COMMAND => {
            state.command((wparam & 0xFFFF) as i32, (wparam >> 16) as u32);
            0
        }
        ui::WM_ACTIVATE => {
            if wparam & 0xFFFF == ui::WA_INACTIVE as usize {
                state.close();
            }
            0
        }
        ui::WM_MEASUREITEM => {
            let item = &mut *(lparam as *mut controls::MEASUREITEMSTRUCT);
            let at = item.itemID as usize;
            let height = if item.CtlID as i32 == SIDE {
                state.side.get(at).map(|side| state.side_height(side))
            } else {
                state.rows.get(at).map(|row| state.height(row))
            };
            if let Some(height) = height {
                item.itemHeight = height as u32;
            }
            1
        }
        ui::WM_DRAWITEM => {
            let item = &*(lparam as *const controls::DRAWITEMSTRUCT);
            if item.CtlID as i32 == LIST {
                state.draw_row(item);
            } else if item.CtlID as i32 == SIDE {
                state.draw_side(item);
            } else {
                state.draw_button(item);
            }
            1
        }
        ui::WM_CTLCOLORLISTBOX => state.raised as isize,
        ui::WM_CTLCOLOREDIT | ui::WM_CTLCOLORSTATIC => {
            win32::static_colors(&state.brushes, wparam as gdi::HDC, true, false) as isize
        }
        ui::WM_ERASEBKGND => 1,
        ui::WM_PAINT => {
            let mut paint = gdi::PAINTSTRUCT::default();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            state.draw(hdc);
            gdi::EndPaint(hwnd, &paint);
            0
        }
        ui::WM_DESTROY => {
            state.tell(Did::Closed);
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

/// Where a control is on the screen.
pub fn on_screen(hwnd: HWND) -> RECT {
    let mut area = RECT::default();
    unsafe { ui::GetWindowRect(hwnd, &mut area) };
    area
}
