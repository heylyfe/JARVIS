use design_tokens::ui::win32::canvas::{Canvas, LEFT};
use design_tokens::ui::win32::panel::Mark;
use design_tokens::ui::win32::smooth::inset;
use design_tokens::ui::win32::{self, wide};
use design_tokens::ui::Metrics;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, RECT};
use windows_sys::Win32::Graphics::{Dwm as dwm, Gdi as gdi};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::HiDpi;
use windows_sys::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;
use workspaces_app::chats::{now, since, ChatStore, Listed};
use workspaces_app::programs;

const CLASS: &str = "LyfeOS.Workspaces.NeedsYou";
const SIZE: (i32, i32) = (360, 96);
const GAP: i32 = 12;
/// More would cover the screen. The next one comes when one is gone.
const MOST: usize = 3;
/// The card was clicked: 1 when that was on its cross.
const WM_CLICKED: u32 = ui::WM_APP + 1;

struct Card {
    hwnd: HWND,
    listed: Listed,
}

impl Drop for Card {
    fn drop(&mut self) {
        unsafe { ui::DestroyWindow(self.hwnd) };
    }
}

pub fn run() -> Result<(), String> {
    let store = ChatStore::for_user()?;
    unsafe {
        let lock = CreateMutexW(null(), 0, wide(CLASS).as_ptr());
        if lock.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        HiDpi::SetProcessDpiAwarenessContext(HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = wide(CLASS);
        ui::RegisterClassExW(&ui::WNDCLASSEXW {
            cbSize: size_of::<ui::WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(card_proc),
            hCursor: ui::LoadCursorW(null_mut(), ui::IDC_HAND),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        });
        ui::SetTimer(null_mut(), 0, 1000, None);
        let mut cards: Vec<Card> = Vec::new();
        // Cards that were closed, until their chat asks for something else.
        let mut closed: Vec<(String, u64)> = Vec::new();
        let mut message = zeroed();
        let mut look = true;
        loop {
            if look && !show(&store, &mut cards, &closed) {
                return Ok(());
            }
            if ui::GetMessageW(&mut message, null_mut(), 0, 0) <= 0 {
                return Ok(());
            }
            look = message.hwnd.is_null() && message.message == ui::WM_TIMER;
            if message.message == WM_CLICKED {
                let index = cards.iter().position(|card| card.hwnd == message.hwnd);
                if let Some(index) = index {
                    let chat = &cards[index].listed.chat;
                    if message.wParam == 0 {
                        let _ = programs::go_to(chat, true);
                    }
                    closed.push((chat.key(), chat.changed));
                    look = true;
                }
                continue;
            }
            ui::DispatchMessageW(&message);
        }
    }
}

/// Makes the cards fit the chats. Whether any chat still needs you.
fn show(store: &ChatStore, cards: &mut Vec<Card>, closed: &[(String, u64)]) -> bool {
    let mut waiting = store.load(now(), programs::runs);
    waiting.retain(Listed::needs_you);
    if waiting.is_empty() || !store.cards() {
        return false;
    }
    // The one that waits longest is at the bottom.
    waiting.reverse();
    let front = unsafe { ui::GetForegroundWindow() } as i64;
    waiting.retain(|one| {
        let seen = one.chat.window == front && front != 0;
        !seen && !closed.contains(&(one.chat.key(), one.chat.changed))
    });
    waiting.truncate(MOST);
    // Not over a game, a video or slides, and not on a locked screen.
    let mut state = 0;
    let known = unsafe { SHQueryUserNotificationState(&mut state) } >= 0;
    if known && state != QUNS_ACCEPTS_NOTIFICATIONS {
        waiting.clear();
    }
    let same = |a: &Listed, b: &Listed| a.chat.key() == b.chat.key();
    cards.retain(|card| waiting.iter().any(|one| same(one, &card.listed)));
    for (place, listed) in waiting.into_iter().enumerate() {
        match cards.iter_mut().find(|card| same(&card.listed, &listed)) {
            Some(card) => {
                card.listed = listed;
                put(card, place);
            }
            None => {
                let hwnd = make(&listed);
                if !hwnd.is_null() {
                    let card = Card { hwnd, listed };
                    put(&card, place);
                    unsafe {
                        ui::ShowWindow(hwnd, ui::SW_SHOWNOACTIVATE);
                        let whole = ui::OBJID_WINDOW;
                        NotifyWinEvent(ui::EVENT_SYSTEM_ALERT, hwnd, whole, 0);
                    }
                    cards.push(card);
                }
            }
        }
    }
    true
}

fn words(listed: &Listed) -> String {
    format!("{} needs you", listed.chat.agent.name())
}

fn make(listed: &Listed) -> HWND {
    let title = wide(&format!("{}: {}", words(listed), listed.chat.label()));
    let class = wide(CLASS);
    let how = ui::WS_EX_TOPMOST | ui::WS_EX_TOOLWINDOW | ui::WS_EX_NOACTIVATE;
    unsafe {
        let (class, title, none) = (class.as_ptr(), title.as_ptr(), null_mut());
        let hwnd = ui::CreateWindowExW(
            how,
            class,
            title,
            ui::WS_POPUP,
            0,
            0,
            1,
            1,
            none,
            none,
            none,
            null(),
        );
        let round = dwm::DWMWCP_ROUND;
        let which = dwm::DWMWA_WINDOW_CORNER_PREFERENCE as u32;
        dwm::DwmSetWindowAttribute(hwnd, which, (&raw const round).cast(), 4);
        hwnd
    }
}

/// Moves a card to its place above the taskbar and paints it.
fn put(card: &Card, place: usize) {
    unsafe {
        let dpi = HiDpi::GetDpiForSystem().max(96);
        let px = |value| Metrics::scale(value, dpi);
        let mut area = RECT::default();
        ui::SystemParametersInfoW(ui::SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0);
        let (width, height) = (px(SIZE.0), px(SIZE.1));
        let left = area.right - width - px(GAP);
        let top = area.bottom - (height + px(GAP)) * (place as i32 + 1);
        let how = ui::SWP_NOACTIVATE;
        let above = ui::HWND_TOPMOST;
        ui::SetWindowPos(card.hwnd, above, left, top, width, height, how);
        let hdc = gdi::GetDC(card.hwnd);
        paint(hdc, (width, height), dpi, &card.listed);
        gdi::ReleaseDC(card.hwnd, hdc);
        gdi::ValidateRect(card.hwnd, null());
    }
}

fn paint(hdc: gdi::HDC, (width, height): (i32, i32), dpi: u32, listed: &Listed) {
    let theme = win32::system_theme();
    let Some(mut canvas) = Canvas::new(width, height, theme, dpi) else {
        return;
    };
    let metrics = Metrics::standard();
    let strong = win32::create_font(dpi, 15, true);
    let body = win32::create_font(dpi, metrics.font_body, false);
    let small = win32::create_font(dpi, metrics.font_small, false);
    let px = |value| Metrics::scale(value, dpi);
    let all = canvas.all;
    canvas.boxed(all, 0, px(1), theme.surface_raised, theme.border);
    canvas.badge(
        (px(32), height / 2),
        "sakura",
        &Mark::Text("!".into()),
        strong,
    );
    let line = |top: i32, right: i32| RECT {
        left: px(64),
        top: px(top),
        right: width - px(right),
        bottom: px(top + 22),
    };
    let chat = &listed.chat;
    canvas.text(&words(listed), line(14, 44), strong, theme.text, LEFT);
    canvas.text(&chat.about, line(37, 16), body, theme.text, LEFT);
    let ago = since(now().saturating_sub(chat.changed));
    let more = match chat.project() {
        "" => ago,
        project => format!("{project}, {ago}"),
    };
    canvas.text(&more, line(60, 16), small, theme.text_muted, LEFT);
    let cross = inset(cross_of(width, dpi), px(11));
    let (left, top) = (cross.left as f32, cross.top as f32);
    let (right, bottom) = (cross.right as f32, cross.bottom as f32);
    let thick = 1.5 * px(1) as f32;
    canvas.stroke((left, top), (right, bottom), thick, theme.text_muted);
    canvas.stroke((right, top), (left, bottom), thick, theme.text_muted);
    canvas.present(hdc, 0, 0);
    for font in [strong, body, small] {
        unsafe { gdi::DeleteObject(font) };
    }
}

fn cross_of(width: i32, dpi: u32) -> RECT {
    let (side, edge) = (Metrics::scale(32, dpi), Metrics::scale(6, dpi));
    RECT {
        left: width - side - edge,
        top: edge,
        right: width - edge,
        bottom: edge + side,
    }
}

unsafe extern "system" fn card_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match message {
        ui::WM_MOUSEACTIVATE => ui::MA_NOACTIVATE as isize,
        ui::WM_LBUTTONUP => {
            let mut card = RECT::default();
            ui::GetClientRect(hwnd, &mut card);
            let cross = cross_of(card.right, HiDpi::GetDpiForSystem().max(96));
            let x = i32::from((lparam & 0xffff) as i16);
            let y = i32::from(((lparam >> 16) & 0xffff) as i16);
            let on = x >= cross.left && y <= cross.bottom;
            ui::PostMessageW(hwnd, WM_CLICKED, usize::from(on), 0);
            0
        }
        _ => ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
}
