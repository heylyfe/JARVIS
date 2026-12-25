//! A question or a list of steps in LyfeOS's own look, over a dimmed window.

use super::canvas::{button_face, round_corners, watch_mouse, Canvas, Look, CENTER, LEFT};
use super::panel::Mark;
use super::{app_icon, create_font, instance, system_theme, wide, IconKind};
use crate::ui::{Metrics, UiTheme};
use crate::Rgb;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::{Dwm as dwm, Gdi as gdi};
use windows_sys::Win32::UI::Controls as controls;
use windows_sys::Win32::UI::HiDpi as hidpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as input;
use windows_sys::Win32::UI::WindowsAndMessaging as ui;

/// In 96-DPI pixels.
const WIDTH: i32 = 480;
const PADDING: i32 = 24;
const LOGO: i32 = 48;
const BUTTON_HEIGHT: i32 = 36;
/// How dark the window behind gets, of 255.
const DIM: u8 = 140;

const YES: i32 = 1;
const NO: i32 = 2;

pub struct Ask<'a> {
    pub logo: IconKind,
    pub title: &'a str,
    pub words: &'a str,
    /// A few bold words and a line about each.
    pub points: &'a [(&'a str, &'a str)],
    /// Numbered steps. Otherwise the points are warnings.
    pub steps: bool,
    pub yes: &'a str,
    /// Has the keyboard at the start. `None` for something to read.
    pub no: Option<&'a str>,
}

struct State<'a> {
    ask: &'a Ask<'a>,
    theme: UiTheme,
    dpi: u32,
    title: gdi::HFONT,
    bold: gdi::HFONT,
    body: gdi::HFONT,
    icon: ui::HICON,
    answer: Option<bool>,
}

impl Drop for State<'_> {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title, self.bold, self.body] {
                gdi::DeleteObject(font);
            }
            ui::DestroyIcon(self.icon);
        }
    }
}

/// Waits for an answer. Only the button for yes gives `true`.
pub fn ask(owner: HWND, ask: &Ask) -> bool {
    let dpi = unsafe { hidpi::GetDpiForWindow(owner) }.max(96);
    let metrics = Metrics::standard();
    let px = |value| Metrics::scale(value, dpi);
    let mut state = State {
        ask,
        theme: system_theme(),
        dpi,
        title: create_font(dpi, metrics.font_title, true),
        bold: create_font(dpi, metrics.font_body, true),
        body: create_font(dpi, metrics.font_body, false),
        icon: app_icon(ask.logo, px(LOGO)),
        answer: None,
    };
    let Some(mut ruler) = Canvas::new(1, 1, state.theme, dpi) else {
        return false;
    };
    let (width, height) = (
        px(WIDTH),
        state.draw(&mut ruler) + px(BUTTON_HEIGHT + PADDING),
    );
    let behind = frame_of(owner);
    let middle = |from: i32, to: i32, size: i32| from + (to - from - size) / 2;
    unsafe {
        register();
        let had_focus = input::GetFocus();
        let make = |name: &str, extra, style, area: RECT, parent, data: *mut State| {
            ui::CreateWindowExW(
                extra,
                wide(CLASS).as_ptr(),
                wide(name).as_ptr(),
                ui::WS_POPUP | style,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                parent,
                null_mut(),
                instance(),
                data.cast(),
            )
        };
        let shade = make(
            "",
            ui::WS_EX_LAYERED | ui::WS_EX_NOACTIVATE,
            0,
            behind,
            owner,
            null_mut(),
        );
        ui::SetLayeredWindowAttributes(shade, 0, DIM, ui::LWA_ALPHA);
        round_corners(shade);
        let (left, top) = (
            middle(behind.left, behind.right, width),
            middle(behind.top, behind.bottom, height),
        );
        let area = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        // The name is what a screen reader says when the window opens.
        let mut name = format!("{}. {}", ask.title, ask.words);
        for (title, words) in ask.points {
            name.push_str(&format!(" {title}. {words}"));
        }
        let data = &raw mut state;
        let hwnd = make(
            &name,
            ui::WS_EX_CONTROLPARENT,
            ui::WS_CLIPCHILDREN,
            area,
            // Its owner is the shade, so a click there cannot cover it.
            shade,
            data,
        );
        if hwnd.is_null() {
            ui::DestroyWindow(shade);
            return false;
        }
        round_corners(hwnd);
        let mut right = width - px(PADDING);
        let mut first = null_mut();
        for (id, label) in [(YES, Some(ask.yes)), (NO, ask.no)] {
            let Some(label) = label else { continue };
            let wide_as = ruler.text_width(label, (*data).bold) + px(2 * 20);
            first = ui::CreateWindowExW(
                0,
                wide("BUTTON").as_ptr(),
                wide(label).as_ptr(),
                ui::WS_CHILD | ui::WS_VISIBLE | ui::WS_TABSTOP | ui::BS_OWNERDRAW as u32,
                right - wide_as,
                height - px(BUTTON_HEIGHT + PADDING),
                wide_as,
                px(BUTTON_HEIGHT),
                hwnd,
                id as isize as ui::HMENU,
                instance(),
                null_mut(),
            );
            watch_mouse(first);
            right -= wide_as + px(metrics.gap);
        }
        input::EnableWindow(owner, 0);
        input::EnableWindow(shade, 0);
        ui::ShowWindow(shade, ui::SW_SHOWNOACTIVATE);
        ui::ShowWindow(hwnd, ui::SW_SHOW);
        input::SetFocus(first);
        let mut message: ui::MSG = zeroed();
        while (*data).answer.is_none() {
            if ui::GetMessageW(&mut message, null_mut(), 0, 0) <= 0 {
                // The program is ending: let its own loop hear that too.
                ui::PostQuitMessage(message.wParam as i32);
                break;
            }
            let ours = ui::GetAncestor(message.hwnd, ui::GA_ROOT) == hwnd;
            if ours && message.message == ui::WM_KEYDOWN {
                match message.wParam as u16 {
                    input::VK_ESCAPE => {
                        (*data).answer = Some(false);
                        continue;
                    }
                    input::VK_RETURN => {
                        ui::SendMessageW(input::GetFocus(), ui::BM_CLICK, 0, 0);
                        continue;
                    }
                    _ => {}
                }
            }
            if !ours || ui::IsDialogMessageW(hwnd, &message) == 0 {
                ui::TranslateMessage(&message);
                ui::DispatchMessageW(&message);
            }
        }
        // Before ours goes, or Windows brings another program to the front.
        input::EnableWindow(owner, 1);
        ui::DestroyWindow(hwnd);
        ui::DestroyWindow(shade);
        input::SetFocus(had_focus);
        (*data).answer == Some(true)
    }
}

impl State<'_> {
    /// Draws everything but the buttons and returns where they start.
    fn draw(&self, paint: &mut Canvas) -> i32 {
        let px = |value| Metrics::scale(value, self.dpi);
        let (theme, ask) = (self.theme, self.ask);
        let (left, right) = (px(PADDING), px(WIDTH - PADDING));
        let row = |left, top, height| RECT {
            left,
            top,
            right,
            bottom: top + height,
        };
        // One column of pictures and one of words, all the way down.
        let beside = left + px(LOGO + 16);
        let mut words = |text: &str, left: i32, top: i32, font, color: Rgb| {
            let height = paint.lines_height(text, right - left, font);
            paint.lines(text, row(left, top, height), font, color);
            top + height
        };
        let mut y = words(ask.title, beside, left, self.title, theme.text) + px(4);
        y = words(ask.words, beside, y, self.body, theme.text_muted).max(left + px(LOGO)) + px(20);
        let mut marks = Vec::new();
        for (index, (title, text)) in ask.points.iter().enumerate() {
            let line = y;
            y = words(title, beside, y + px(14), self.bold, theme.text) + px(2);
            y = words(text, beside, y, self.body, theme.text_muted) + px(14);
            marks.push((index, line, (line + y) / 2));
        }
        let logo = RECT {
            right: left + px(LOGO),
            ..row(left, left, px(LOGO))
        };
        paint.icon(self.icon, logo);
        for (index, line, middle) in marks {
            paint.fill(row(left, line, px(1)), theme.border);
            let (color, mark) = if ask.steps {
                ("sky", (index + 1).to_string())
            } else {
                ("sakura", "!".to_owned())
            };
            let center = (left + px(LOGO / 2), middle);
            paint.badge(center, color, &Mark::Text(mark), self.bold);
        }
        y + px(if ask.points.is_empty() { 0 } else { 10 })
    }

    fn button(&self, item: &controls::DRAWITEMSTRUCT) {
        let look = if item.CtlID == YES as u32 {
            Look::Primary
        } else {
            Look::Soft
        };
        let (behind, radius) = (self.theme.surface, BUTTON_HEIGHT / 2);
        let Some((mut face, color)) = button_face(item, look, radius, behind, self.theme, self.dpi)
        else {
            return;
        };
        let label = super::window_text(item.hwndItem);
        face.text(&label, face.all, self.bold, color, CENTER | LEFT);
        face.present(item.hDC, item.rcItem.left, item.rcItem.top);
    }
}

/// The part of a window that shows, without the shadow Windows counts in.
fn frame_of(hwnd: HWND) -> RECT {
    let what = dwm::DWMWA_EXTENDED_FRAME_BOUNDS as u32;
    unsafe {
        let mut area: RECT = zeroed();
        let size = size_of::<RECT>() as u32;
        if dwm::DwmGetWindowAttribute(hwnd, what, (&raw mut area).cast(), size) != 0 {
            ui::GetWindowRect(hwnd, &mut area);
        }
        area
    }
}

const CLASS: &str = "LyfeOS.Ask";

/// Fails when it is there already, which is fine.
fn register() {
    let name = wide(CLASS);
    unsafe {
        let class = ui::WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance(),
            hCursor: ui::LoadCursorW(null_mut(), ui::IDC_ARROW),
            // What the shade is made of. The question paints over all of it.
            hbrBackground: gdi::GetStockObject(gdi::BLACK_BRUSH),
            lpszClassName: name.as_ptr(),
            ..zeroed()
        };
        ui::RegisterClassW(&class);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == ui::WM_NCCREATE {
        let start = lparam as *const ui::CREATESTRUCTW;
        ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, (*start).lpCreateParams as isize);
    }
    let state = ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *mut State;
    if state.is_null() {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    }
    match message {
        ui::WM_ERASEBKGND => return 1,
        ui::WM_PAINT => {
            let mut paint: gdi::PAINTSTRUCT = zeroed();
            let hdc = gdi::BeginPaint(hwnd, &mut paint);
            let mut area: RECT = zeroed();
            ui::GetClientRect(hwnd, &mut area);
            let (theme, dpi) = ((*state).theme, (*state).dpi);
            if let Some(mut canvas) = Canvas::new(area.right, area.bottom, theme, dpi) {
                canvas.fill(area, theme.surface);
                (*state).draw(&mut canvas);
                canvas.present(hdc, 0, 0);
            }
            gdi::EndPaint(hwnd, &paint);
            return 0;
        }
        ui::WM_DRAWITEM => {
            (*state).button(&*(lparam as *const controls::DRAWITEMSTRUCT));
            return 1;
        }
        ui::WM_COMMAND if (wparam >> 16) as u32 == ui::BN_CLICKED => {
            (*state).answer = Some((wparam & 0xFFFF) as i32 == YES);
            return 0;
        }
        ui::WM_CLOSE => {
            (*state).answer = Some(false);
            return 0;
        }
        _ => {}
    }
    ui::DefWindowProcW(hwnd, message, wparam, lparam)
}
