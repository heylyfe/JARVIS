#![allow(unsafe_code)]

use crate::draw::{buffered, Fonts, Painter, Picture, CENTER, LEFT};
use design_tokens::ui::win32::smooth::inset;
use design_tokens::ui::win32::{self, fill_rect, wide, AppClass, Brushes, IconKind};
use design_tokens::ui::{colorref, Metrics};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use weather_core::{
    clock, forecast_path, http, read_places, search_path, sky, Forecast, Place, Sky, CHOICES,
    FORECAST_HOST, GEOCODING_HOST,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm as dwm;
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const CLASS: &str = "LyfeOS.Weather.Window";
/// An answer from a worker thread: `wparam` is its question's number,
/// `lparam` a boxed `Answer`.
const WM_ANSWER: u32 = ui::WM_APP;
/// How old a forecast may be when the window comes to the front again.
const FRESH: Duration = Duration::from_secs(15 * 60);

/// The inside of the window, in 96-DPI pixels.
const WIDTH: i32 = 880;
const HEIGHT: i32 = 580;
const MARGIN: i32 = 24;
const TOP: i32 = 80;
const CARD: i32 = 400;
const CARDS_HIGH: i32 = 448;
/// Where the right-hand cards start.
const SIDE: i32 = 440;
const SIDE_WIDE: i32 = 416;
const HOURS_HIGH: i32 = 184;
const DAY_HIGH: i32 = 32;
const DAYS: usize = 7;
const PICTURE_HIGH: i32 = weather_core::print::HEIGHT as i32;

const SS_NOPREFIX: u32 = 0x80;
const SS_OWNERDRAW: u32 = 0xD;
const SS_RIGHT: u32 = 0x2;
const SS_CENTERIMAGE: u32 = 0x200;
const SS_ENDELLIPSIS: u32 = 0x4000;

const IDC_ENTER: i32 = 1;
const IDC_ESCAPE: i32 = 2;
const IDC_LABEL: i32 = 100;
const IDC_CITY: i32 = 101;
const IDC_SEARCH: i32 = 102;
const IDC_REFRESH: i32 = 103;
const IDC_CHOICE: i32 = 200;
const IDC_CREDIT: i32 = 300;

/// What Open-Meteo and GeoNames ask for in return: a link beside the data,
/// and one to the licence.
const CREDITS: [(&str, &str, i32); 3] = [
    (
        "Weather data by Open-Meteo.com",
        "https://open-meteo.com/",
        212,
    ),
    ("Cities by GeoNames", "https://www.geonames.org/", 132),
    (
        "Licence CC BY 4.0",
        "https://creativecommons.org/licenses/by/4.0/",
        124,
    ),
];

enum Answer {
    Places(Result<Vec<Place>, String>),
    Forecast(Place, Result<Forecast, String>),
}

struct State {
    hwnd: HWND,
    file: PathBuf,
    brushes: Brushes,
    dpi: u32,
    fonts: Fonts,
    label: HWND,
    city: HWND,
    search: HWND,
    status: HWND,
    refresh: HWND,
    now: HWND,
    hours: HWND,
    days: Vec<HWND>,
    choices: Vec<HWND>,
    credits: Vec<HWND>,
    /// Where the keyboard was when another window came to the front.
    focus: HWND,
    place: Option<Place>,
    forecast: Option<Forecast>,
    /// Cities to pick from; empty when there is nothing to pick.
    offered: Vec<Place>,
    /// Only the answer to the newest question counts.
    question: usize,
    asking: bool,
    asked: Option<Instant>,
    picture: RefCell<Option<Picture>>,
    field: Cell<RECT>,
}

pub fn run() -> Result<(), String> {
    let class_name = wide(CLASS);
    let existing = unsafe { ui::FindWindowW(class_name.as_ptr(), null()) };
    if !existing.is_null() {
        unsafe {
            ui::ShowWindow(existing, ui::SW_RESTORE);
            ui::SetForegroundWindow(existing);
        }
        return Ok(());
    }
    // Before the window: a missing folder is told, not half shown.
    file()?;
    let class = AppClass::register(CLASS, IconKind::Weather, Some(window_proc))?;
    class.create("Weather", WIDTH, HEIGHT, null())?;
    win32::message_loop()
}

fn file() -> Result<PathBuf, String> {
    let folder = std::env::var_os("APPDATA").ok_or("APPDATA is not set")?;
    Ok(PathBuf::from(folder).join(r"LyfeOS\Weather\place.json"))
}

fn open_web(address: &str) {
    let (verb, address) = (wide("open"), wide(address));
    unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            address.as_ptr(),
            null(),
            null(),
            ui::SW_SHOWNORMAL,
        );
    }
}

impl State {
    fn create(hwnd: HWND) -> Box<Self> {
        let label = |text: &str, style: u32| {
            let style = ui::WS_CHILD | ui::WS_VISIBLE | SS_NOPREFIX | style;
            win32::control(hwnd, IDC_LABEL, "Static", text, style, 0, 0, 1, 1)
        };
        let button = |id: i32, text: &str| win32::button(hwnd, id, text, 0, 0, 1, 1);
        // In the order that Tab and a screen reader follow. The label comes
        // just before the box, so Narrator reads it as the box's name.
        let name = label("City", 0);
        // No border of its own: the window draws the box around it.
        let style = ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_TABSTOP | ui::ES_AUTOHSCROLL as u32;
        let city = win32::control(hwnd, IDC_CITY, "Edit", "", style, 0, 0, 1, 1);
        let search = button(IDC_SEARCH, "Search");
        let status = label("", SS_RIGHT | SS_CENTERIMAGE | SS_ENDELLIPSIS);
        let refresh = button(IDC_REFRESH, "Refresh");
        let now = label("", SS_OWNERDRAW);
        let hours = label("", SS_OWNERDRAW);
        let days = (0..DAYS).map(|_| label("", SS_OWNERDRAW)).collect();
        let choices = (0..CHOICES as i32)
            .map(|index| button(IDC_CHOICE + index, ""))
            .collect();
        let credits = (0..)
            .zip(CREDITS)
            .map(|(index, (text, ..))| button(IDC_CREDIT + index, text))
            .collect();
        let file = file().unwrap_or_default();
        let saved = std::fs::read_to_string(&file);
        let none = null_mut();
        let mut state = Box::new(Self {
            hwnd,
            file,
            brushes: Brushes::new(),
            dpi: 96,
            fonts: Fonts {
                body: none,
                bold: none,
                small: none,
                title: none,
                huge: none,
            },
            label: name,
            city,
            search,
            status,
            refresh,
            now,
            hours,
            days,
            choices,
            credits,
            focus: none,
            place: saved.ok().and_then(|text| Place::from_file(&text)),
            forecast: None,
            offered: Vec::new(),
            question: 0,
            asking: false,
            asked: None,
            picture: RefCell::default(),
            field: Cell::default(),
        });
        state.fit();
        state.refresh_theme();
        state.show();
        if let Some(place) = state.place.clone() {
            state.name_city(&place);
            state.ask_forecast(place);
        }
        state
    }

    fn painter(&self) -> Painter {
        Painter {
            theme: self.brushes.theme(),
            dpi: self.dpi,
            fonts: self.fonts,
        }
    }

    /// Sizes the window for its screen. Where it would not fit, everything
    /// gets smaller together.
    fn fit(&mut self) {
        let (mut frame, mut client) = (RECT::default(), RECT::default());
        let mut screen = gdi::MONITORINFO {
            cbSize: size_of::<gdi::MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            // Nothing in here grows, so the window does not either.
            let style = ui::GetWindowLongPtrW(self.hwnd, ui::GWL_STYLE);
            let fixed = !((ui::WS_THICKFRAME | ui::WS_MAXIMIZEBOX) as isize);
            ui::SetWindowLongPtrW(self.hwnd, ui::GWL_STYLE, style & fixed);
            // Activating it now would lose the first focus: there is no state yet.
            let flags = ui::SWP_NOMOVE
                | ui::SWP_NOSIZE
                | ui::SWP_NOZORDER
                | ui::SWP_NOACTIVATE
                | ui::SWP_FRAMECHANGED;
            ui::SetWindowPos(self.hwnd, null_mut(), 0, 0, 0, 0, flags);
            ui::GetWindowRect(self.hwnd, &mut frame);
            ui::GetClientRect(self.hwnd, &mut client);
            let monitor = gdi::MonitorFromWindow(self.hwnd, gdi::MONITOR_DEFAULTTONEAREST);
            gdi::GetMonitorInfoW(monitor, &mut screen);
        }
        let work = screen.rcWork;
        let across = (frame.right - frame.left) - client.right;
        let down = (frame.bottom - frame.top) - client.bottom;
        let room = |space: i32, needed: i32| (space.max(1) * 96 / needed) as u32;
        self.dpi = unsafe { GetDpiForWindow(self.hwnd) }
            .max(96)
            .min(room(work.right - work.left - across, WIDTH))
            .min(room(work.bottom - work.top - down, HEIGHT))
            .max(48);
        let width = self.px(WIDTH) + across;
        let height = self.px(HEIGHT) + down;
        let left = frame.left.min(work.right - width).max(work.left);
        let top = frame.top.min(work.bottom - height).max(work.top);
        self.set_fonts();
        self.layout();
        unsafe {
            let flags = ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            ui::SetWindowPos(self.hwnd, null_mut(), left, top, width, height, flags);
        }
    }

    fn px(&self, value: i32) -> i32 {
        self.painter().px(value)
    }

    fn set_fonts(&mut self) {
        let metrics = Metrics::standard();
        // The size is in pixels already, so the font is not scaled again.
        let font = |size: i32, bold| win32::create_font(96, self.px(size), bold);
        let fonts = Fonts {
            body: font(metrics.font_body, false),
            bold: font(metrics.font_body, true),
            small: font(metrics.font_small, false),
            title: font(metrics.font_title, true),
            huge: font(56, false),
        };
        let old = std::mem::replace(&mut self.fonts, fonts);
        win32::set_font(self.city, fonts.bold);
        win32::set_font(self.status, fonts.body);
        delete_fonts(old);
    }

    fn line_height(&self) -> i32 {
        let mut metrics = gdi::TEXTMETRICW::default();
        unsafe {
            let hdc = gdi::GetDC(self.hwnd);
            let old = gdi::SelectObject(hdc, self.fonts.bold);
            gdi::GetTextMetricsW(hdc, &mut metrics);
            gdi::SelectObject(hdc, old);
            gdi::ReleaseDC(self.hwnd, hdc);
        }
        metrics.tmHeight
    }

    fn area(&self, left: i32, top: i32, width: i32, height: i32) -> RECT {
        let from = RECT::default();
        self.painter().part(from, left, top, width, height)
    }

    fn layout(&self) {
        let place = |hwnd: HWND, left: i32, top: i32, width: i32, height: i32| {
            let at = self.area(left, top, width, height);
            let (width, height) = (at.right - at.left, at.bottom - at.top);
            unsafe {
                ui::MoveWindow(hwnd, at.left, at.top, width, height, 1);
            }
        };
        place(self.label, 0, 0, 0, 0);
        self.field.set(self.area(MARGIN, MARGIN, 300, 40));
        // An edit box draws its text at the top, so it is as high as one line.
        let line = self.line_height() * 96 / self.dpi as i32 + 1;
        place(self.city, MARGIN + 14, MARGIN + (40 - line) / 2, 272, line);
        // Buttons have 4 pixels around them for the focus ring.
        place(self.search, MARGIN + 304, MARGIN - 4, 100, 48);
        place(self.status, SIDE, MARGIN + 8, 332, 24);
        place(self.refresh, SIDE + 344, MARGIN + 2, 72, 36);
        let right = SIDE + 20;
        let inside = SIDE_WIDE - 40;
        place(self.now, MARGIN + 12, TOP + 288, CARD - 24, 140);
        place(self.hours, right, TOP + 14, inside, HOURS_HIGH - 28);
        let second = TOP + HOURS_HIGH + 16;
        for (index, day) in (0..).zip(&self.days) {
            let top = second + 12 + index * DAY_HIGH;
            place(*day, right, top, inside, DAY_HIGH);
        }
        for (index, choice) in (0..).zip(&self.choices) {
            let top = TOP + 48 + index * 52;
            place(*choice, right - 4, top, inside + 8, 48);
        }
        let mut left = MARGIN - 8;
        for (credit, (_, _, width)) in self.credits.iter().zip(CREDITS) {
            place(*credit, left, HEIGHT - 42, width, 28);
            left += width;
        }
    }

    /// Selected, so that typing replaces it.
    fn name_city(&self, place: &Place) {
        win32::set_text(self.city, &place.short());
        unsafe {
            ui::SendMessageW(self.city, controls::EM_SETSEL, 0, -1);
        }
    }

    fn say(&self, text: &str) {
        change_text(self.status, text);
    }

    /// Shows what there is: a forecast, cities to pick from, or neither.
    fn show(&self) {
        let picking = !self.offered.is_empty();
        let forecast = self.forecast.as_ref();
        if let Some(forecast) = forecast {
            change_text(self.now, &forecast.now_in_words());
            change_text(self.hours, &forecast.hours_in_words());
        }
        show(self.now, forecast.is_some());
        show(self.hours, forecast.is_some() && !picking);
        for (index, day) in self.days.iter().enumerate() {
            let there = forecast.filter(|forecast| index < forecast.days.len());
            if let Some(forecast) = there {
                change_text(*day, &forecast.day_in_words(index));
            }
            show(*day, there.is_some() && !picking);
        }
        for (index, choice) in self.choices.iter().enumerate() {
            let place = self.offered.get(index);
            if let Some(place) = place {
                change_text(*choice, &place.full());
            }
            show(*choice, place.is_some());
        }
        unsafe {
            EnableWindow(self.refresh, i32::from(self.place.is_some()));
        }
        win32::invalidate_tree(self.hwnd);
    }

    fn ask(&mut self, question: impl FnOnce() -> Answer + Send + 'static) {
        self.question += 1;
        self.asking = true;
        let (window, number) = (self.hwnd as isize, self.question);
        std::thread::spawn(move || {
            let answer = Box::into_raw(Box::new(question()));
            unsafe {
                if ui::PostMessageW(window as HWND, WM_ANSWER, number, answer as isize) == 0 {
                    // The window is gone.
                    drop(Box::from_raw(answer));
                }
            }
        });
    }

    fn ask_forecast(&mut self, place: Place) {
        self.say("Getting the forecast");
        self.asked = Some(Instant::now());
        self.ask(move || {
            let answer = http::get(FORECAST_HOST, &forecast_path(&place));
            let forecast = answer.and_then(|json| {
                let unreadable = |_| "Unreadable answer".to_owned();
                Forecast::read(&json).map_err(unreadable)
            });
            Answer::Forecast(place, forecast)
        });
    }

    fn search(&mut self) {
        let query = win32::window_text(self.city);
        let query = query.trim().to_owned();
        if let Some(place) = self.place.clone().filter(|place| place.short() == query) {
            self.offered.clear();
            self.show();
            return self.ask_forecast(place);
        }
        let Some(path) = search_path(&query) else {
            return self.say("Type at least two letters of a city");
        };
        self.say("Looking for the city");
        self.ask(move || {
            let answer = http::get(GEOCODING_HOST, &path);
            let unreadable = |_| "Unreadable answer".to_owned();
            let read = |json: String| read_places(&json, &query).map_err(unreadable);
            Answer::Places(answer.and_then(read))
        });
    }

    fn answered(&mut self, question: usize, answer: Answer) {
        if question != self.question {
            return;
        }
        self.asking = false;
        match answer {
            Answer::Places(Ok(mut places)) if places.len() == 1 => {
                self.offered.clear();
                self.ask_forecast(places.remove(0));
                self.show();
            }
            Answer::Places(Ok(places)) if places.is_empty() => {
                self.say("No city with that name. Check the spelling");
            }
            Answer::Places(Ok(places)) => {
                self.say("");
                self.offered = places;
                self.show();
                win32::focus(self.choices[0]);
            }
            Answer::Forecast(place, Ok(forecast)) => {
                self.say(&format!("{}, local time", clock(&forecast.now.time)));
                self.forecast = Some(forecast);
                // After a refresh the box stays as it is: someone may be typing.
                if self.place.as_ref() != Some(&place) {
                    self.name_city(&place);
                    self.save(&place);
                    self.place = Some(place);
                }
                self.show();
            }
            Answer::Places(Err(error)) => self.say(&format!("{error}. Try again later")),
            Answer::Forecast(_, Err(error)) => {
                // The next look at the window tries again.
                self.asked = None;
                // What is on screen stays, under its own name and time.
                let left = match (&self.forecast, &self.place) {
                    (Some(forecast), Some(place)) => {
                        self.name_city(place);
                        format!("Showing {}", clock(&forecast.now.time))
                    }
                    _ => "Try again later".into(),
                };
                self.say(&format!("{error}. {left}"));
                self.show();
            }
        }
    }

    fn save(&self, place: &Place) {
        let folder = self.file.parent().expect("the file is in a folder");
        let written = std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&self.file, place.to_file()));
        if written.is_err() {
            self.say("This city could not be saved for next time");
        }
    }

    fn command(&mut self, id: i32) {
        match id {
            // Enter presses the button in focus, and searches from the box.
            IDC_ENTER => {
                let focus = unsafe { GetFocus() };
                let id = unsafe { ui::GetDlgCtrlID(focus) };
                let on_button = id > IDC_CITY && !focus.is_null();
                self.command(if on_button { id } else { IDC_SEARCH });
            }
            IDC_ESCAPE if !self.offered.is_empty() => {
                win32::focus(self.city);
                self.offered.clear();
                self.show();
            }
            IDC_SEARCH => self.search(),
            IDC_REFRESH => {
                if let Some(place) = self.place.clone() {
                    self.ask_forecast(place);
                }
            }
            _ if id >= IDC_CREDIT => {
                if let Some((_, address, _)) = CREDITS.get((id - IDC_CREDIT) as usize) {
                    open_web(address);
                }
            }
            _ if id >= IDC_CHOICE => {
                let index = (id - IDC_CHOICE) as usize;
                if index < self.offered.len() {
                    let place = self.offered.swap_remove(index);
                    win32::focus(self.city);
                    self.offered.clear();
                    self.show();
                    self.ask_forecast(place);
                }
            }
            _ => {}
        }
    }

    /// Nothing runs while the window is in the back or closed. Coming to the
    /// front is the only thing that asks again by itself.
    fn came_to_front(&mut self) {
        let fresh = self.asked.is_some_and(|asked| asked.elapsed() < FRESH);
        if let Some(place) = self.place.clone().filter(|_| !fresh && !self.asking) {
            if self.offered.is_empty() {
                self.ask_forecast(place);
            }
        }
    }

    fn draw_item(&self, item: &controls::DRAWITEMSTRUCT) {
        let paint = self.painter();
        buffered(item.hDC, item.rcItem, |hdc| {
            let item = &controls::DRAWITEMSTRUCT { hDC: hdc, ..*item };
            let (hwnd, all) = (item.hwndItem, item.rcItem);
            let index_in = |list: &[HWND]| list.iter().position(|one| *one == hwnd);
            fill_rect(hdc, &all, paint.theme.surface);
            if hwnd == self.search {
                paint.primary(item, "Search");
            } else if hwnd == self.refresh {
                paint.link(item, "Refresh", false);
            } else if let Some(index) = index_in(&self.credits) {
                paint.link(item, CREDITS[index].0, true);
            } else if let Some(index) = index_in(&self.choices) {
                if let Some(place) = self.offered.get(index) {
                    let full = place.full();
                    let rest = full[place.name.len()..].trim_start_matches(", ");
                    paint.choice(item, &place.name, rest);
                }
            } else if let Some(forecast) = &self.forecast {
                if hwnd == self.now {
                    paint.now(hdc, all, forecast);
                } else if hwnd == self.hours {
                    paint.hours(hdc, all, forecast);
                } else if let Some(index) = index_in(&self.days) {
                    let days = &forecast.days;
                    let low = days.iter().map(|day| day.low).fold(f64::MAX, f64::min);
                    let high = days.iter().map(|day| day.high).fold(f64::MIN, f64::max);
                    if let Some(day) = days.get(index) {
                        paint.day(hdc, all, index, day, (low, high));
                    }
                }
            }
        });
    }

    fn draw_background(&self, hdc: gdi::HDC) {
        let paint = self.painter();
        let (theme, fonts) = (paint.theme, self.fonts);
        let mut client = RECT::default();
        unsafe {
            ui::GetClientRect(self.hwnd, &mut client);
        }
        buffered(hdc, client, |hdc| {
            fill_rect(hdc, &client, theme.background);
            paint.field(hdc, self.field.get(), unsafe { GetFocus() } == self.city);
            let card = self.area(MARGIN, TOP, CARD, CARDS_HIGH);
            paint.card(hdc, card);
            self.draw_picture(hdc, inset(card, paint.px(12)));
            let hint = match (&self.forecast, &self.place) {
                (None, None) => Some(("Which city?", "Type its name at the top and press Enter.")),
                (None, _) if !self.asking => {
                    Some(("No forecast yet", "Press Refresh to try again."))
                }
                _ => None,
            };
            if let Some((title, words)) = hint {
                let line = paint.part(card, 16, 316, CARD - 32, 28);
                paint.text(hdc, title, line, fonts.title, theme.text, CENTER);
                let line = paint.part(card, 16, 350, CARD - 32, 28);
                paint.text(hdc, words, line, fonts.body, theme.text_muted, CENTER);
            }
            if self.offered.is_empty() && self.forecast.is_some() {
                let high = CARDS_HIGH - HOURS_HIGH - 16;
                let second = TOP + HOURS_HIGH + 16;
                paint.card(hdc, self.area(SIDE, TOP, SIDE_WIDE, HOURS_HIGH));
                paint.card(hdc, self.area(SIDE, second, SIDE_WIDE, high));
                return;
            }
            let side = self.area(SIDE, TOP, SIDE_WIDE, CARDS_HIGH);
            paint.card(hdc, side);
            if self.offered.is_empty() {
                let line = paint.part(side, 20, 0, SIDE_WIDE - 40, CARDS_HIGH);
                let words = "The next hours and days show up here.";
                paint.text(hdc, words, line, fonts.body, theme.text_muted, CENTER);
            } else {
                let line = paint.part(side, 20, 14, SIDE_WIDE - 40, 24);
                paint.text(hdc, "Which one?", line, fonts.bold, theme.text, LEFT);
            }
        });
    }

    fn draw_picture(&self, hdc: gdi::HDC, place: RECT) {
        let theme = self.brushes.theme();
        let (kind, night) = match &self.forecast {
            Some(forecast) => (sky(forecast.now.code).0, !forecast.now.is_day),
            None => (Sky::Clear, theme.name != "light"),
        };
        let size = (place.right - place.left, self.px(PICTURE_HIGH));
        let key = (size.0, size.1, kind, night, theme.surface);
        let mut picture = self.picture.borrow_mut();
        if picture.as_ref().is_none_or(|picture| picture.key != key) {
            *picture = Some(Picture::new(key, self.px(10)));
        }
        if let Some(picture) = &*picture {
            picture.show(hdc, place.left, place.top);
        }
    }

    fn refresh_theme(&mut self) {
        self.brushes.refresh();
        let dark = i32::from(self.brushes.theme().name != "light");
        unsafe {
            dwm::DwmSetWindowAttribute(
                self.hwnd,
                dwm::DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark).cast(),
                size_of::<i32>() as u32,
            );
        }
        win32::invalidate_tree(self.hwnd);
    }
}

impl Drop for State {
    fn drop(&mut self) {
        delete_fonts(self.fonts);
    }
}

fn delete_fonts(fonts: Fonts) {
    for font in [fonts.body, fonts.bold, fonts.small, fonts.title, fonts.huge] {
        unsafe {
            gdi::DeleteObject(font);
        }
    }
}

fn show(hwnd: HWND, visible: bool) {
    let how = if visible { ui::SW_SHOWNA } else { ui::SW_HIDE };
    unsafe {
        ui::ShowWindow(hwnd, how);
    }
}

/// Only when it differs, so that nothing is announced twice.
fn change_text(hwnd: HWND, text: &str) {
    if win32::window_text(hwnd) != text {
        win32::set_text(hwnd, text);
        unsafe {
            gdi::InvalidateRect(hwnd, null(), 1);
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == ui::WM_CREATE {
        let state = Box::into_raw(State::create(hwnd));
        ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, state as isize);
        return 0;
    }
    let state = (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *mut State).as_mut();
    let Some(state) = state else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        WM_ANSWER => {
            state.answered(wparam, *Box::from_raw(lparam as *mut Answer));
            0
        }
        ui::WM_DPICHANGED => {
            let suggested = &*(lparam as *const RECT);
            let flags = ui::SWP_NOZORDER | ui::SWP_NOACTIVATE | ui::SWP_NOSIZE;
            let (left, top) = (suggested.left, suggested.top);
            ui::SetWindowPos(hwnd, null_mut(), left, top, 0, 0, flags);
            state.fit();
            win32::invalidate_tree(hwnd);
            0
        }
        ui::WM_ACTIVATE => {
            if wparam & 0xFFFF == ui::WA_INACTIVE as usize {
                state.focus = GetFocus();
            } else {
                state.came_to_front();
            }
            ui::DefWindowProcW(hwnd, message, wparam, lparam)
        }
        ui::WM_SETFOCUS => {
            let last = state.focus;
            let there = ui::GetParent(last) == hwnd && ui::IsWindowVisible(last) != 0;
            win32::focus(if there { last } else { state.city });
            0
        }
        ui::WM_COMMAND => {
            let (id, code) = ((wparam & 0xFFFF) as i32, (wparam >> 16) as u32);
            if id == IDC_CITY {
                if code == ui::EN_SETFOCUS {
                    // Typing replaces the city that is there.
                    ui::PostMessageW(state.city, controls::EM_SETSEL, 0, -1);
                }
                if [ui::EN_SETFOCUS, ui::EN_KILLFOCUS].contains(&code) {
                    gdi::InvalidateRect(hwnd, &state.field.get(), 0);
                }
            // A fast second click counts too.
            } else if [ui::BN_CLICKED, ui::BN_DOUBLECLICKED].contains(&code) {
                state.command(id);
            }
            0
        }
        ui::WM_DRAWITEM => {
            state.draw_item(&*(lparam as *const controls::DRAWITEMSTRUCT));
            1
        }
        ui::WM_CTLCOLORSTATIC | ui::WM_CTLCOLOREDIT => {
            let hdc = wparam as gdi::HDC;
            let theme = state.brushes.theme();
            let (color, behind) = if message == ui::WM_CTLCOLOREDIT {
                (theme.text, theme.surface_raised)
            } else {
                (theme.text_muted, theme.background)
            };
            gdi::SetTextColor(hdc, colorref(color));
            gdi::SetBkColor(hdc, colorref(behind));
            gdi::SetDCBrushColor(hdc, colorref(behind));
            gdi::GetStockObject(gdi::DC_BRUSH) as isize
        }
        // Painting covers everything, so there is nothing to erase.
        ui::WM_ERASEBKGND => 1,
        ui::WM_PAINT => {
            let mut paint = gdi::PAINTSTRUCT::default();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            state.draw_background(hdc);
            gdi::EndPaint(hwnd, &paint);
            0
        }
        ui::WM_SETTINGCHANGE | ui::WM_THEMECHANGED => {
            state.refresh_theme();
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
