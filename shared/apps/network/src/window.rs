#![allow(unsafe_code)]

use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver};

use crate::{is_check_command, IDC_CHECK};
use design_tokens::ui::win32::canvas::{self, button_face, Canvas, Look, CENTER, LEFT};
use design_tokens::ui::win32::{self, AppClass, Brushes, IconKind};
use design_tokens::ui::Metrics;
use network_diagnostics::{
    run_slow_check, website_name, website_probe_target, CheckError, CheckResult, CheckVerdict,
    WindowsDiagnostics, WindowsPingProbe,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi as hidpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as input;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

const IDC_WEBSITE: i32 = 102;
const IDC_DETAILS: i32 = 105;
const GWLP_USERDATA: i32 = -21;
/// The check has an answer.
const WM_ANSWER: u32 = ui::WM_APP + 1;
const EDGE: i32 = 24;
const CHECK_LABEL: &str = "Find out";
/// What is sent, and to whom, is said before anything is.
const INTRODUCTION: &str = "Nothing is sent until you press the button. Then it looks up the website and sends up to three small pings: to your router, to Cloudflare (1.1.1.1) and to the website.\n\nIt changes nothing on your PC, keeps no history and uploads nothing.";
/// The stops between this PC and a website.
const STOPS: [&str; 4] = ["This PC", "Router", "Internet", "Website"];

/// What the path shows.
enum Shown {
    Nothing,
    Checking,
    Failed,
    Result(CheckResult),
}

struct Fonts {
    title: gdi::HFONT,
    strong: gdi::HFONT,
    body: gdi::HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        let body = Metrics::standard().font_body;
        Self {
            title: win32::create_font(dpi, 28, true),
            strong: win32::create_font(dpi, body, true),
            body: win32::create_font(dpi, body, false),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for font in [self.title, self.strong, self.body] {
            unsafe {
                gdi::DeleteObject(font);
            }
        }
    }
}

struct State {
    website: HWND,
    check: HWND,
    details: HWND,
    shown: Shown,
    answer: Option<Receiver<Result<CheckResult, CheckError>>>,
    brushes: Brushes,
    dpi: u32,
    fonts: Fonts,
}

impl State {
    fn create(hwnd: HWND) -> Option<Box<Self>> {
        let dpi = unsafe { hidpi::GetDpiForWindow(hwnd) }.max(96);
        let state = Box::new(Self {
            website: win32::edit(hwnd, IDC_WEBSITE, "example.com", 0, 0, 1, 1, false, false),
            check: win32::button(hwnd, IDC_CHECK, CHECK_LABEL, 0, 0, 1, 1),
            details: win32::page_text(hwnd, IDC_DETAILS, INTRODUCTION, true),
            shown: Shown::Nothing,
            answer: None,
            brushes: Brushes::new(),
            dpi,
            fonts: Fonts::new(dpi),
        });
        let controls = [state.website, state.check, state.details];
        if controls.iter().any(|control| control.is_null()) {
            return None;
        }
        canvas::watch_mouse(state.check);
        win32::field_on_card(state.website);
        state.set_fonts();
        Some(state)
    }

    fn set_fonts(&self) {
        for control in [self.website, self.check, self.details] {
            win32::set_font(control, self.fonts.body);
        }
    }

    fn px(&self, value: i32) -> i32 {
        Metrics::scale(value, self.dpi)
    }

    fn run_check(&mut self, hwnd: HWND) {
        let website = win32::window_text(self.website);
        let website = website_name(&website).to_owned();
        if let Err(error) = website_probe_target(&website) {
            win32::focus(self.website);
            self.show(
                hwnd,
                Shown::Failed,
                &format!("That is not a website name: {error}.\n\nWrite only the name, such as example.com. Nothing was sent."),
            );
            return;
        }

        self.enable(false);
        self.show(hwnd, Shown::Checking, "This takes a few seconds.");
        let (sender, answer) = channel();
        self.answer = Some(answer);
        let window = hwnd as isize;
        // A website name that nobody knows can take Windows many seconds.
        std::thread::spawn(move || {
            let result = WindowsDiagnostics::with_dns_query(website.as_str())
                .map_err(CheckError::Collection)
                .and_then(|mut diagnostics| {
                    let mut ping = WindowsPingProbe;
                    run_slow_check(&mut diagnostics, &mut ping, &website)
                });
            if sender.send(result).is_ok() {
                unsafe {
                    ui::PostMessageW(window as HWND, WM_ANSWER, 0, 0);
                }
            }
        });
    }

    fn finish_check(&mut self, hwnd: HWND) {
        let Some(result) = self.answer.take().and_then(|answer| answer.recv().ok()) else {
            return;
        };
        self.enable(true);
        win32::focus(self.check);
        match result {
            Ok(result) => {
                let evidence = result.evidence_text();
                self.show(hwnd, Shown::Result(result), &evidence);
            }
            Err(error) => self.show(
                hwnd,
                Shown::Failed,
                &format!("{error}\n\nNothing was changed or uploaded."),
            ),
        }
    }

    fn enable(&self, on: bool) {
        win32::set_text(self.check, if on { CHECK_LABEL } else { "Checking" });
        unsafe {
            input::EnableWindow(self.check, i32::from(on));
        }
    }

    fn show(&mut self, hwnd: HWND, shown: Shown, details: &str) {
        self.shown = shown;
        win32::set_text(self.details, details);
        self.fit_scroll_bar();
        win32::invalidate_tree(hwnd);
        unsafe {
            let now = gdi::RDW_UPDATENOW | gdi::RDW_ALLCHILDREN;
            gdi::RedrawWindow(hwnd, null(), null_mut(), now);
        }
    }

    /// A scroll bar only when the words are longer than the page.
    fn fit_scroll_bar(&self) {
        unsafe {
            let mut client = RECT::default();
            ui::GetClientRect(self.details, &mut client);
            let lines = ui::SendMessageW(self.details, controls::EM_GETLINECOUNT, 0, 0) as i32;
            let long = lines * self.px(18) > client.bottom;
            controls::ShowScrollBar(self.details, ui::SB_VERT, i32::from(long));
        }
    }

    fn headline(&self) -> &'static str {
        match &self.shown {
            Shown::Nothing => "Why is it slow?",
            Shown::Checking => "Looking",
            Shown::Failed => "The check could not run",
            Shown::Result(result) => match result.verdict {
                CheckVerdict::Wifi => "Probably your Wi-Fi",
                CheckVerdict::Router => "Probably your router",
                CheckVerdict::Provider => "Probably your provider",
                CheckVerdict::Website => "Probably that website",
                CheckVerdict::Inconclusive => "No single cause found",
            },
        }
    }

    fn client(&self, hwnd: HWND) -> RECT {
        let mut client = RECT::default();
        unsafe {
            ui::GetClientRect(hwnd, &mut client);
        }
        client
    }

    /// The card at the bottom with the website to check.
    fn form(&self, hwnd: HWND) -> RECT {
        let client = self.client(hwnd);
        let edge = self.px(EDGE);
        RECT {
            left: edge,
            top: client.bottom - edge - self.px(64),
            right: client.right - edge,
            bottom: client.bottom - edge,
        }
    }

    fn arrange(&self, hwnd: HWND) {
        let form = self.form(hwnd);
        let px = |value| self.px(value);
        let place = |child, left: i32, top: i32, width: i32, height: i32| unsafe {
            ui::MoveWindow(child, left, top, width.max(1), height.max(1), 1);
        };
        let (top, right) = (form.top + px(12), form.right - px(12));
        let left = form.left + px(80);
        let check = right - px(108);
        place(self.website, left, top, check - px(8) - left, px(40));
        place(self.check, check, top, px(108), px(40));
        let top = px(248);
        let width = form.right - form.left;
        place(self.details, form.left, top, width, form.top - px(16) - top);
        self.fit_scroll_bar();
    }

    fn paint(&self, hwnd: HWND, canvas: &mut Canvas) {
        let (theme, px) = (canvas.theme, |value| self.px(value));
        canvas.fill(canvas.all, theme.background);
        let form = self.form(hwnd);
        let title = RECT {
            top: px(EDGE - 4),
            bottom: px(EDGE + 40),
            ..form
        };
        canvas.text(self.headline(), title, self.fonts.title, theme.text, LEFT);
        self.paint_path(form, canvas);
        canvas.boxed(form, px(20), px(1), theme.surface, theme.border);
        let label = RECT {
            left: form.left + px(16),
            ..form
        };
        canvas.text("Website", label, self.fonts.body, theme.text, LEFT);
    }

    /// The way from this PC to the website. The slow part turns pink, with a
    /// mark on it so that the colour is not the only sign.
    fn paint_path(&self, page: RECT, canvas: &mut Canvas) {
        let (theme, px) = (canvas.theme, |value| self.px(value));
        // The stop that is slow, or the way to it.
        let (stop, way) = match &self.shown {
            Shown::Result(result) => match result.verdict {
                CheckVerdict::Wifi => (None, Some(1)),
                CheckVerdict::Router => (Some(1), None),
                CheckVerdict::Provider => (Some(2), None),
                CheckVerdict::Website => (Some(3), None),
                CheckVerdict::Inconclusive => (None, None),
            },
            _ => (None, None),
        };
        let y = px(136);
        let half = px(34);
        let (first, last) = (page.left + px(48), page.right - px(48));
        let at = |index: i32| first + (last - first) * index / 3;
        let mark = |canvas: &mut Canvas, x: i32, y: i32| {
            let rose = canvas::palette("rose");
            canvas.dot((x as f32, y as f32), px(11) as f32, theme.background);
            canvas.dot((x as f32, y as f32), px(9) as f32, rose);
            let (x, y, thick) = (x as f32, y as f32, px(2) as f32);
            let one = px(1) as f32;
            canvas.stroke((x, y - 4.0 * one), (x, y + one), thick, theme.background);
            canvas.dot((x, y + 4.0 * one), one * 1.2, theme.background);
        };
        for index in 1..4 {
            let slow = way == Some(index);
            let (from, to) = (at(index - 1) + half + px(8), at(index) - half - px(8));
            let color = if slow {
                canvas::palette("rose")
            } else {
                theme.border
            };
            // Dots along the way, like stepping stones.
            let step = px(14);
            let count = (to - from) / step;
            let rest = (to - from - count * step) / 2;
            for stone in 0..=count {
                let x = (from + rest + stone * step) as f32;
                canvas.dot((x, y as f32), px(3) as f32, color);
            }
            if slow {
                mark(canvas, (from + to) / 2, y);
            }
        }
        let colors = ["butter", "mint", "sky", "lilac"];
        for (index, name) in (0..).zip(STOPS) {
            let x = at(index);
            let place = RECT {
                left: x - half,
                top: y - half,
                right: x + half,
                bottom: y + half,
            };
            let slow = stop == Some(index);
            let color = if slow {
                "sakura"
            } else {
                colors[index as usize]
            };
            let ink = canvas.pastel(place, 34, color);
            paint_stop(canvas, index, (x as f32, y as f32), ink);
            if slow {
                mark(canvas, x + px(25), y - px(25));
            }
            let words = |top: i32| RECT {
                left: x - px(64),
                top: y + px(top),
                right: x + px(64),
                bottom: y + px(top + 22),
            };
            canvas.text(name, words(40), self.fonts.strong, theme.text, CENTER);
            if let Some(time) = self.time_to(index) {
                canvas.text(&time, words(60), self.fonts.body, theme.text_muted, CENTER);
            }
        }
    }

    /// How long this stop took to answer.
    fn time_to(&self, stop: i32) -> Option<String> {
        let label = match stop {
            1 => "Router RTT",
            2 => "Provider path RTT",
            3 => "Website RTT",
            _ => return None,
        };
        let Shown::Result(result) = &self.shown else {
            return None;
        };
        let metric = result.metrics.iter().find(|metric| metric.label == label)?;
        // "8.2 ms to 192.168.1.1; ...": the rest is with the details below.
        let time = metric.value.split_once(" ms to ");
        Some(match time.and_then(|(time, _)| time.parse::<f64>().ok()) {
            Some(time) => format!("{time} ms"),
            None => "No answer".into(),
        })
    }

    fn paint_button(&self, item: &controls::DRAWITEMSTRUCT) {
        let theme = self.brushes.theme();
        let behind = theme.surface;
        let face = button_face(item, Look::Primary, 20, behind, theme, self.dpi);
        let Some((mut canvas, color)) = face else {
            return;
        };
        let text = win32::window_text(item.hwndItem);
        canvas.text(&text, canvas.all, self.fonts.body, color, CENTER);
        canvas.present(item.hDC, item.rcItem.left, item.rcItem.top);
    }

    fn refresh_theme(&mut self, hwnd: HWND) {
        self.brushes.refresh();
        let theme = self.brushes.theme();
        canvas::blend_title_bar(hwnd, &theme);
        canvas::theme_scroll_bars(self.details, &theme);
        win32::invalidate_tree(hwnd);
    }
}

/// A screen, a router, a globe and a window, in plain lines.
fn paint_stop(canvas: &mut Canvas, stop: i32, center: (f32, f32), ink: design_tokens::Rgb) {
    let one = canvas.px(1) as f32;
    let mut path = |points: &[(f32, f32)]| {
        for pair in points.windows(2) {
            let at = |point: (f32, f32)| (center.0 + point.0 * one, center.1 + point.1 * one);
            canvas.stroke(at(pair[0]), at(pair[1]), 2.0 * one, ink);
        }
    };
    let ring = |x: f32, y: f32, wide: f32, tall: f32| -> Vec<(f32, f32)> {
        (0..=32)
            .map(|step| (step as f32 / 32.0 * std::f32::consts::TAU).sin_cos())
            .map(|(sin, cos)| (x + cos * wide, y + sin * tall))
            .collect()
    };
    let frame = |left: f32, top: f32, right: f32, bottom: f32| {
        [
            (left, top),
            (right, top),
            (right, bottom),
            (left, bottom),
            (left, top),
        ]
    };
    match stop {
        0 => {
            path(&frame(-14.0, -12.0, 14.0, 6.0));
            path(&[(0.0, 6.0), (0.0, 12.0)]);
            path(&[(-7.0, 12.0), (7.0, 12.0)]);
        }
        1 => {
            path(&frame(-14.0, 1.0, 14.0, 12.0));
            path(&[(-8.0, 1.0), (-8.0, -12.0)]);
            path(&[(8.0, 1.0), (8.0, -12.0)]);
            path(&[(-8.0, 6.5), (-7.9, 6.5)]);
            path(&[(-3.0, 6.5), (-2.9, 6.5)]);
        }
        2 => {
            path(&ring(0.0, 0.0, 14.0, 14.0));
            path(&ring(0.0, 0.0, 6.0, 14.0));
            path(&[(-14.0, 0.0), (14.0, 0.0)]);
        }
        _ => {
            path(&frame(-14.0, -11.0, 14.0, 11.0));
            path(&[(-14.0, -4.0), (14.0, -4.0)]);
            path(&[(-9.0, -7.5), (-8.9, -7.5)]);
            path(&[(-8.0, 3.0), (4.0, 3.0)]);
        }
    }
}

pub fn run() -> Result<(), String> {
    let class = AppClass::register(
        "LyfeOS.Network.Window",
        IconKind::Network,
        Some(window_proc),
    )?;
    let hwnd = class.create("Network", 680, 600, null())?;
    if let Some(state) = unsafe { state_of(hwnd) } {
        state.refresh_theme(hwnd);
        win32::focus(state.check);
    }
    win32::message_loop()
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
        let Some(state) = State::create(hwnd) else {
            return 0;
        };
        ui::SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        return 1;
    }
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    match message {
        ui::WM_SIZE => {
            state.arrange(hwnd);
            win32::invalidate_tree(hwnd);
        }
        ui::WM_DPICHANGED => {
            state.dpi = (wparam & 0xffff) as u32;
            state.fonts = Fonts::new(state.dpi);
            state.set_fonts();
            let to = &*(lparam as *const RECT);
            let (width, height) = (to.right - to.left, to.bottom - to.top);
            let how = ui::SWP_NOZORDER | ui::SWP_NOACTIVATE;
            ui::SetWindowPos(hwnd, null_mut(), to.left, to.top, width, height, how);
        }
        ui::WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut ui::MINMAXINFO);
            info.ptMinTrackSize.x = state.px(600);
            info.ptMinTrackSize.y = state.px(520);
        }
        ui::WM_COMMAND => {
            // Enter in the box, or on the button, checks too.
            let enter = (wparam & 0xffff) as i32 == ui::IDOK;
            let ready = input::IsWindowEnabled(state.check) != 0;
            if ready && (enter || is_check_command(wparam)) {
                state.run_check(hwnd);
            }
        }
        WM_ANSWER => state.finish_check(hwnd),
        ui::WM_DRAWITEM => {
            state.paint_button(&*(lparam as *const controls::DRAWITEMSTRUCT));
            return 1;
        }
        ui::WM_PAINT => {
            let mut paint = std::mem::zeroed();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            let client = state.client(hwnd);
            let theme = state.brushes.theme();
            let canvas = Canvas::new(client.right, client.bottom, theme, state.dpi);
            if let Some(mut canvas) = canvas {
                state.paint(hwnd, &mut canvas);
                canvas.present(hdc, 0, 0);
            }
            gdi::EndPaint(hwnd, &paint);
        }
        ui::WM_ERASEBKGND => return 1,
        ui::WM_CTLCOLOREDIT | ui::WM_CTLCOLORSTATIC => {
            let raised = lparam as HWND == state.website;
            let hdc = wparam as gdi::HDC;
            return win32::static_colors(&state.brushes, hdc, raised, !raised) as isize;
        }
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
