//! Thin Windows front-end behind the [`Frontend`] trait.
//!
//! Status: **compile-checked only**. It is built for `x86_64-pc-windows-msvc`
//! in CI and cross-checked from Linux, but it has not run on physical
//! Windows hardware in this environment. Interactive behavior (focus, DPI,
//! Narrator, IME) is a validation item for the owner test.
//!
//! Scope is deliberately thin because the shared UI framework evaluation
//! (PR #24, `docs/design/UI-FRAMEWORK-EVALUATION.md`) has not selected a
//! framework. This shell:
//!
//! - opens files from the command line (Explorer "Open with") and via
//!   drag-and-drop, and restores the previous session after a crash;
//! - shows the active tab in Windows' multiline Edit control; what is typed
//!   there becomes core edits (`windows/typing.rs`), so undo, autosave,
//!   encodings and line endings stay in the tested headless core. Very large
//!   files show their first 64 KiB read-only;
//! - shows a status bar with the visible encoding indicator, line endings,
//!   line/column, language and modified flag from the core's status model;
//! - saves the active tab atomically with Ctrl+S, cycles tabs with
//!   Ctrl+Tab, and advances the background scan of large files on a timer;
//! - uses solid design-token colors (no glass, no blur, no animation).
//!
//! Hand-written FFI, following `apps/explorer`. Only the board
//! (`windows/board.rs`) is drawn with the shared look and `windows-sys`.

#![allow(non_snake_case, non_camel_case_types, dead_code)]
// Win32 type and constant names mirror the Microsoft documentation on
// purpose, so they stay auditable against the SDK docs.
#![allow(clippy::upper_case_acronyms)]

mod board;
pub mod cards;
mod find;
mod graph;
mod palette;
mod settings;
pub mod single;
mod typing;

use crate::editor::App;
use crate::frontend::{Frontend, FrontendError};
use crate::palette::CommandId;
use crate::settings::{NotepadSettings, SettingsPanel};
use crate::theme::Theme;
use ::settings::ResolvedTheme;
use std::ffi::c_void;
use std::path::PathBuf;

type Bool = i32;
type Handle = *mut c_void;
type HWND = Handle;
type HINSTANCE = Handle;
type HICON = Handle;
type HCURSOR = Handle;
type HBRUSH = Handle;
type HFONT = Handle;
type HDC = Handle;
type HDROP = Handle;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type COLORREF = u32;

const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_SETFOCUS: u32 = 0x0007;
const WM_CLOSE: u32 = 0x0010;
const WM_QUERYENDSESSION: u32 = 0x0011;
const WM_CHAR: u32 = 0x0102;
const EN_CHANGE: usize = 0x0300;
const WM_SETTEXT: u32 = 0x000C;
const WM_SETFONT: u32 = 0x0030;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETTINGCHANGE: u32 = 0x001A;
const WM_COMMAND: u32 = 0x0111;
const WM_KEYDOWN: u32 = 0x0100;
const WM_TIMER: u32 = 0x0113;
const WM_PAINT: u32 = 0x000F;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORLISTBOX: u32 = 0x0134;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_DROPFILES: u32 = 0x0233;
const WM_NCDESTROY: u32 = 0x0081;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_HSCROLL: u32 = 0x0010_0000;
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_AUTOHSCROLL: u32 = 0x0080;
/// Keeps a match visible while the Find window has the keyboard.
const ES_NOHIDESEL: u32 = 0x0100;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const GWLP_USERDATA: i32 = -21;
const GCL_HBRBACKGROUND: i32 = -12;
const VK_TAB: i32 = 0x09;
const VK_RETURN: i32 = 0x0D;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_A: i32 = 0x41;
const VK_N: i32 = 0x4E;
const VK_Y: i32 = 0x59;
const VK_Z: i32 = 0x5A;
const VK_ESCAPE: i32 = 0x1B;
const VK_UP: i32 = 0x26;
const VK_DOWN: i32 = 0x28;
const VK_F: i32 = 0x46;
const VK_H: i32 = 0x48;
const VK_W: i32 = 0x57;
const VK_F3: i32 = 0x72;
const VK_B: i32 = 0x42;
const VK_G: i32 = 0x47;
const VK_O: i32 = 0x4F;
const VK_P: i32 = 0x50;
const VK_T: i32 = 0x54;
const VK_R: i32 = 0x52;
const VK_S: i32 = 0x53;
const VK_V: i32 = 0x56;
const VK_OEM_COMMA: i32 = 0xBC;
const DEFAULT_GUI_FONT: i32 = 17;
const TIMER_ID: usize = 1;
const TIMER_MS: u32 = 400;
/// The blinking caret.
const WM_SYSTIMER: u32 = 0x0118;
const STATUS_HEIGHT: i32 = 24;

#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct HIGHCONTRASTW {
    cbSize: u32,
    dwFlags: u32,
    lpszDefaultScheme: *mut u16,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt: POINT,
    lPrivate: u32,
}

type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfnWndProc: WNDPROC,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: HICON,
    hCursor: HCURSOR,
    hbrBackground: HBRUSH,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(module: *const u16) -> HINSTANCE;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: Handle,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> Bool;
    fn TranslateMessage(msg: *const MSG) -> Bool;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(code: i32);
    fn ShowWindow(hwnd: HWND, cmd: i32) -> Bool;
    fn UpdateWindow(hwnd: HWND) -> Bool;
    fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> Bool;
    fn SetTimer(hwnd: HWND, id: usize, elapse: u32, proc: *const c_void) -> usize;
    fn KillTimer(hwnd: HWND, id: usize) -> Bool;
    fn GetKeyState(key: i32) -> i16;
    fn SendMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn GetStockObject(index: i32) -> Handle;
    fn DestroyWindow(hwnd: HWND) -> Bool;
    fn IsWindow(hwnd: HWND) -> Bool;
    fn SetForegroundWindow(hwnd: HWND) -> Bool;
    fn SetFocus(hwnd: HWND) -> HWND;
    fn GetFocus() -> HWND;
    fn GetParent(hwnd: HWND) -> HWND;
    fn GetWindowTextLengthW(hwnd: HWND) -> i32;
    fn GetWindowTextW(hwnd: HWND, buffer: *mut u16, length: i32) -> i32;
    fn SetClassLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: Bool) -> Bool;
    fn GetDC(hwnd: HWND) -> HDC;
    fn ReleaseDC(hwnd: HWND, dc: HDC) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, output: *mut c_void, init: u32) -> Bool;
    fn MoveWindow(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, repaint: Bool) -> Bool;
}

#[link(name = "shell32")]
extern "system" {
    fn DragAcceptFiles(hwnd: HWND, accept: Bool);
    fn DragQueryFileW(drop: HDROP, index: u32, buffer: *mut u16, len: u32) -> u32;
    fn DragFinish(drop: HDROP);
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: COLORREF) -> HBRUSH;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strikeout: u32,
        charset: u32,
        output_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> HFONT;
    fn DeleteObject(object: Handle) -> Bool;
    fn GetDeviceCaps(dc: HDC, index: i32) -> i32;
    fn SetTextColor(dc: HDC, color: COLORREF) -> COLORREF;
    fn SetBkColor(dc: HDC, color: COLORREF) -> COLORREF;
    fn FillRect(dc: HDC, rect: *const RECT, brush: HBRUSH) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: HKEY,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        data_size: *mut u32,
    ) -> i32;
}

type HKEY = Handle;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn colorref(rgb: design_tokens::Rgb) -> COLORREF {
    (rgb.r as u32) | ((rgb.g as u32) << 8) | ((rgb.b as u32) << 16)
}

/// UI state shared with the window procedure while `run` executes.
struct UiState {
    app: *mut App,
    instance: HINSTANCE,
    edit: HWND,
    shown: typing::Shown,
    status: HWND,
    palette: palette::PalettePanel,
    find: find::FindPanel,
    title: String,
    settings_window: HWND,
    board: HWND,
    settings: NotepadSettings,
    theme_name: &'static str,
    syntax_theme_name: &'static str,
    font: HFONT,
    font_family: String,
    font_size: i64,
    brush: HBRUSH,
    edit_brush: HBRUSH,
    edit_wrap: bool,
    ticking: bool,
}

/// The thin Win32 front-end.
pub struct Win32Frontend;

impl Win32Frontend {
    pub fn new() -> Self {
        Self
    }
}

impl Default for Win32Frontend {
    fn default() -> Self {
        Self::new()
    }
}

impl Frontend for Win32Frontend {
    fn run(&mut self, app: &mut App) -> Result<(), FrontendError> {
        // SAFETY: single-threaded UI; the window procedure runs on this
        // thread inside the message loop below, and `app` outlives it.
        unsafe { run_window(app) }
    }
}

unsafe fn run_window(app: &mut App) -> Result<(), FrontendError> {
    let instance = GetModuleHandleW(std::ptr::null());
    if instance.is_null() {
        return Err(FrontendError::Message("GetModuleHandleW failed".into()));
    }
    let settings = match SettingsPanel::open_default() {
        Ok(panel) => {
            panel.apply_current(app);
            panel.values().clone()
        }
        Err(error) => {
            eprintln!("Notepad settings could not be loaded: {error}");
            NotepadSettings::default()
        }
    };
    let system = system_theme();
    let theme_name = settings.ui_theme(system).name();
    let syntax_theme_name = settings.syntax_theme(system).name();
    let background = CreateSolidBrush(colorref(Theme::by_name(theme_name).background()));
    let edit_background =
        CreateSolidBrush(colorref(Theme::by_name(syntax_theme_name).background()));
    let class_name = wide(single::CLASS);
    let mut class: WNDCLASSW = std::mem::zeroed();
    class.lpfnWndProc = Some(window_proc);
    class.hInstance = instance;
    class.hbrBackground = background;
    class.lpszClassName = class_name.as_ptr();
    class.hCursor = GetStockObject(32512);
    // Notepad keeps the old class struct, so Windows shrinks the big logo for the title bar.
    class.hIcon =
        design_tokens::ui::win32::window_icons(design_tokens::ui::IconKind::Notepad).0 as _;
    if RegisterClassW(&class) == 0 {
        return Err(FrontendError::Message(format!(
            "RegisterClassW failed: {}",
            GetLastError()
        )));
    }
    let title = wide("Notepad");
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        title.as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_VISIBLE,
        0x8000_0000u32 as i32,
        0x8000_0000u32 as i32,
        900,
        600,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        instance,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        DeleteObject(background);
        DeleteObject(edit_background);
        return Err(FrontendError::Message(format!(
            "CreateWindowExW failed: {}",
            GetLastError()
        )));
    }
    let edit_wrap = app
        .active_tab()
        .map(|tab| tab.wrap)
        .unwrap_or(settings.wrap);
    let edit = create_edit(hwnd, instance, edit_wrap);
    let status = create_status(hwnd, instance);
    let palette = palette::PalettePanel::new(hwnd, instance);
    let state = Box::new(UiState {
        app: app as *mut App,
        instance,
        edit,
        shown: Default::default(),
        status,
        palette,
        find: find::FindPanel::new(),
        title: String::new(),
        settings_window: std::ptr::null_mut(),
        board: std::ptr::null_mut(),
        settings,
        theme_name,
        syntax_theme_name,
        font: std::ptr::null_mut(),
        font_family: String::new(),
        font_size: 0,
        brush: background,
        edit_brush: edit_background,
        edit_wrap,
        ticking: false,
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    if let Some(state) = state_of(hwnd) {
        ensure_font(hwnd, state);
        let font = ui_font();
        SendMessageW(state.status, WM_SETFONT, font as WPARAM, 0);
        layout(hwnd, state);
    }
    DragAcceptFiles(hwnd, 1);
    refresh(hwnd);
    ShowWindow(hwnd, SW_SHOW);
    UpdateWindow(hwnd);
    SetFocus(edit);

    let mut msg: MSG = std::mem::zeroed();
    loop {
        let result = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
        if result == -1 {
            return Err(FrontendError::Message(format!(
                "GetMessageW failed: {}",
                GetLastError()
            )));
        }
        if result == 0 {
            break;
        }
        // The caret may move without a word from the Edit control.
        if !matches!(msg.message, WM_TIMER | WM_SYSTIMER | WM_PAINT) {
            tick(hwnd);
        }
        if state_of(hwnd).is_some_and(|state| find::is_dialog_message(state, &msg)) {
            continue;
        }
        let (palette_visible, settings_window, in_text) = state_of(hwnd)
            .map(|state| {
                (
                    state.palette.visible,
                    state.settings_window,
                    msg.hwnd == state.edit,
                )
            })
            .unwrap_or((false, std::ptr::null_mut(), false));
        if state_of(hwnd).is_some_and(|state| board::takes(state.board, &msg)) {
            continue;
        }
        // The Edit control would insert Ctrl+Backspace as a character.
        if in_text && msg.message == WM_CHAR && msg.wParam == 0x7F {
            continue;
        }
        let palette_key = msg.message == WM_KEYDOWN
            && palette_visible
            && matches!(
                msg.wParam,
                value if value == VK_RETURN as usize
                    || value == VK_ESCAPE as usize
                    || value == VK_UP as usize
                    || value == VK_DOWN as usize
            );
        let command_key = msg.message == WM_KEYDOWN
            && GetKeyState(VK_CONTROL) < 0
            // AltGr is Ctrl+Alt, and types characters on many keyboards.
            && GetKeyState(VK_MENU) >= 0
            && (msg.wParam == VK_S as usize
                || msg.wParam == VK_TAB as usize
                || (msg.wParam == VK_B as usize && GetKeyState(VK_SHIFT) < 0)
                || msg.wParam == VK_G as usize
                || msg.wParam == VK_O as usize
                || msg.wParam == VK_P as usize
                || msg.wParam == VK_T as usize
                || msg.wParam == VK_R as usize
                || msg.wParam == VK_F as usize
                || msg.wParam == VK_H as usize
                || msg.wParam == VK_W as usize
                || msg.wParam == VK_OEM_COMMA as usize
                || (in_text
                    && (msg.wParam == VK_A as usize
                        || msg.wParam == VK_N as usize
                        || msg.wParam == VK_Y as usize
                        || msg.wParam == VK_Z as usize
                        || (msg.wParam == VK_V as usize && !typing::clipboard_has_text()))));
        let settings_key = msg.message == WM_KEYDOWN
            && !settings_window.is_null()
            && IsWindow(settings_window) != 0
            && (msg.hwnd == settings_window || GetParent(msg.hwnd) == settings_window)
            && (msg.wParam == VK_RETURN as usize || msg.wParam == VK_ESCAPE as usize);
        let find_key = in_text && msg.message == WM_KEYDOWN && msg.wParam == VK_F3 as usize;
        if command_key || palette_key || find_key {
            msg.hwnd = hwnd;
            DispatchMessageW(&msg);
            continue;
        }
        if settings_key {
            msg.hwnd = settings_window;
            DispatchMessageW(&msg);
            continue;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Ok(())
}

unsafe fn create_edit(parent: HWND, instance: HINSTANCE, wrap: bool) -> HWND {
    let class = wide("Edit");
    let name = wide("");
    let wrapping = if wrap { 0 } else { WS_HSCROLL | ES_AUTOHSCROLL };
    let edit = CreateWindowExW(
        0,
        class.as_ptr(),
        name.as_ptr(),
        WS_CHILD
            | WS_VISIBLE
            | WS_VSCROLL
            | wrapping
            | ES_MULTILINE
            | ES_AUTOVSCROLL
            | ES_NOHIDESEL,
        0,
        0,
        100,
        100,
        parent,
        std::ptr::null_mut(),
        instance,
        std::ptr::null_mut(),
    );
    typing::prepare_control(edit);
    edit
}

unsafe fn create_status(parent: HWND, instance: HINSTANCE) -> HWND {
    let class = wide("Static");
    let name = wide("");
    CreateWindowExW(
        0,
        class.as_ptr(),
        name.as_ptr(),
        WS_CHILD | WS_VISIBLE,
        0,
        0,
        100,
        STATUS_HEIGHT,
        parent,
        std::ptr::null_mut(),
        instance,
        std::ptr::null_mut(),
    )
}

unsafe fn state_of(hwnd: HWND) -> Option<&'static mut UiState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if ptr == 0 {
        None
    } else {
        Some(&mut *(ptr as *mut UiState))
    }
}

/// Runs the timer until there is nothing left to do, so that an open Notepad
/// that nobody touches sleeps. An already running timer keeps its pace.
unsafe fn tick(hwnd: HWND) {
    if let Some(state) = state_of(hwnd).filter(|state| !state.ticking) {
        state.ticking = SetTimer(hwnd, TIMER_ID, TIMER_MS, std::ptr::null()) != 0;
    }
}

unsafe fn refresh(hwnd: HWND) {
    tick(hwnd);
    let Some(state) = state_of(hwnd) else {
        return;
    };
    if !typing::sync(state) {
        return;
    }
    let app = &mut *state.app;
    let Some(id) = app.active_tab_id() else {
        return;
    };
    let wrap = app.active_tab().map(|tab| tab.wrap).unwrap_or(false);
    if wrap != state.edit_wrap {
        let focused = GetFocus() == state.edit;
        DestroyWindow(state.edit);
        state.edit = create_edit(hwnd, state.instance, wrap);
        state.shown.reset();
        if focused {
            SetFocus(state.edit);
        }
        state.edit_wrap = wrap;
        state.font_family.clear();
        layout(hwnd, state);
    }
    ensure_font(hwnd, state);
    typing::render(state, id);
    let status = match app.status_line(id) {
        Ok(s) => s,
        Err(_) => return,
    };
    let notice = status
        .message
        .as_ref()
        .map(|message| format!(" | {message}"))
        .unwrap_or_else(|| " | Ctrl+Shift+P: all commands".to_string());
    let tabs = app.tabs();
    let title = if tabs.len() > 1 {
        let index = tabs.iter().position(|tab| tab.id == id).unwrap_or(0);
        format!(
            "{} ({} of {}) - Notepad",
            status.title,
            index + 1,
            tabs.len()
        )
    } else {
        format!("{} - Notepad", status.title)
    };
    if title != state.title {
        SendMessageW(hwnd, WM_SETTEXT, 0, wide(&title).as_ptr() as LPARAM);
        state.title = title;
    }
    let line = format!(
        "{} | {} | {} | line {}, col {} | {} | wrap {} | zoom {}%{}{}{}{}",
        status.title,
        status.encoding_indicator,
        status.line_ending,
        status.line,
        status.col,
        status.language,
        if wrap { "on" } else { "off" },
        (status.zoom * 100.0).round() as i32,
        if status.dirty { " [modified]" } else { "" },
        if status.scan_complete {
            String::new()
        } else {
            format!(
                " [scanning {}/{}]",
                status.scanned_chars,
                status.total_chars.unwrap_or(0)
            )
        },
        typing::read_only_note(state),
        notice
    );
    let wide_status = wide(&line);
    SendMessageW(state.status, WM_SETTEXT, 0, wide_status.as_ptr() as LPARAM);
}

unsafe fn layout(hwnd: HWND, state: &UiState) {
    let mut rect: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rect);
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let palette_height = palette::layout(state, width, height - STATUS_HEIGHT);
    MoveWindow(
        state.edit,
        0,
        palette_height,
        width,
        (height - palette_height - STATUS_HEIGHT).max(1),
        1,
    );
    MoveWindow(
        state.status,
        0,
        height - STATUS_HEIGHT,
        width,
        STATUS_HEIGHT,
        1,
    );
}

/// The shared LyfeOS UI font (Yu Gothic UI, body size) for status bar,
/// palette and settings controls, created once at the screen DPI and kept
/// for the life of the process. Falls back to the stock GUI font.
pub(crate) unsafe fn ui_font() -> Handle {
    static FONT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let font = *FONT.get_or_init(|| {
        let dc = GetDC(std::ptr::null_mut());
        let dpi = if dc.is_null() {
            96
        } else {
            let dpi = GetDeviceCaps(dc, 90).max(96) as u32;
            ReleaseDC(std::ptr::null_mut(), dc);
            dpi
        };
        let metrics = design_tokens::ui::Metrics::standard();
        let face = wide(design_tokens::ui::fonts::UI);
        CreateFontW(
            -design_tokens::ui::Metrics::scale(metrics.font_body, dpi),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        ) as usize
    });
    if font == 0 {
        GetStockObject(DEFAULT_GUI_FONT)
    } else {
        font as Handle
    }
}

unsafe fn ensure_font(hwnd: HWND, state: &mut UiState) {
    let zoom = (*state.app).active_tab().map(|tab| tab.zoom).unwrap_or(1.0);
    let size = ((state.settings.font_size as f32 * zoom).round() as i64).clamp(8, 288);
    if !state.font.is_null()
        && state.font_family == state.settings.font_family
        && state.font_size == size
    {
        return;
    }
    let dc = GetDC(hwnd);
    let dpi = if dc.is_null() {
        96
    } else {
        GetDeviceCaps(dc, 90).max(96)
    };
    if !dc.is_null() {
        ReleaseDC(hwnd, dc);
    }
    let height = -(((size * dpi as i64 + 36) / 72) as i32);
    let family = wide(&state.settings.font_family);
    let font = CreateFontW(
        height,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        family.as_ptr(),
    );
    if font.is_null() {
        return;
    }
    SendMessageW(state.edit, WM_SETFONT, font as WPARAM, 1);
    if !state.font.is_null() {
        DeleteObject(state.font);
    }
    state.font = font;
    state.font_family = state.settings.font_family.clone();
    state.font_size = size;
}

unsafe fn apply_settings(hwnd: HWND, settings: NotepadSettings) {
    let Some(state) = state_of(hwnd) else {
        return;
    };
    let system = system_theme();
    let theme = settings.ui_theme(system);
    let syntax = settings.syntax_theme(system);
    let brush = CreateSolidBrush(colorref(theme.background()));
    let edit_brush = CreateSolidBrush(colorref(syntax.background()));
    SetClassLongPtrW(hwnd, GCL_HBRBACKGROUND, brush as isize);
    let old_brush = std::mem::replace(&mut state.brush, brush);
    let old_edit_brush = std::mem::replace(&mut state.edit_brush, edit_brush);
    state.settings = settings;
    state.theme_name = theme.name();
    state.syntax_theme_name = syntax.name();
    state.font_family.clear();
    if !old_brush.is_null() {
        DeleteObject(old_brush);
    }
    if !old_edit_brush.is_null() {
        DeleteObject(old_edit_brush);
    }
    InvalidateRect(hwnd, std::ptr::null(), 1);
    refresh(hwnd);
}

unsafe fn show_settings(hwnd: HWND, state: &mut UiState) {
    match settings::show(hwnd, state.instance, state.app) {
        Ok(dialog) => state.settings_window = dialog,
        Err(error) => error_box(hwnd, &format!("Settings failed: {error}")),
    }
}

unsafe fn show_graph(hwnd: HWND, state: &mut UiState) {
    let app = &mut *state.app;
    if app.vault.is_none() {
        if let Err(error) = app.open_default_vault() {
            error_box(hwnd, &format!("Open vault failed: {error}"));
            return;
        }
    }
    if let Err(error) = graph::show(hwnd, state.instance, app, state.theme_name) {
        error_box(hwnd, &format!("Graph view failed: {error}"));
    }
}

unsafe fn show_board(hwnd: HWND, state: &mut UiState) {
    match board::show(hwnd, state) {
        Ok(board) => state.board = board,
        Err(error) => error_box(hwnd, &format!("The board did not open: {error}")),
    }
}

fn system_theme() -> Option<ResolvedTheme> {
    unsafe {
        let mut contrast: HIGHCONTRASTW = std::mem::zeroed();
        contrast.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        if SystemParametersInfoW(
            0x0042,
            contrast.cbSize,
            &mut contrast as *mut HIGHCONTRASTW as *mut c_void,
            0,
        ) != 0
            && contrast.dwFlags & 1 != 0
        {
            return Some(ResolvedTheme::HighContrast);
        }
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let name = wide("AppsUseLightTheme");
        let key = (0x8000_0001u32 as i32 as isize) as HKEY;
        let status = RegGetValueW(
            key,
            subkey.as_ptr(),
            name.as_ptr(),
            0x10,
            std::ptr::null_mut(),
            &mut value as *mut u32 as *mut c_void,
            &mut size,
        );
        if status == 0 {
            Some(if value == 0 {
                ResolvedTheme::Dark
            } else {
                ResolvedTheme::Light
            })
        } else {
            None
        }
    }
}

unsafe fn error_box(hwnd: HWND, message: &str) {
    let text = wide(message);
    let caption = wide("Notepad");
    MessageBoxW(hwnd, text.as_ptr(), caption.as_ptr(), 0x10);
}

/// Ctrl plus this key runs a command that asks the user something.
unsafe fn window_command(key: WPARAM) -> Option<CommandId> {
    match key as i32 {
        VK_F => Some(CommandId::Find),
        VK_H => Some(CommandId::Replace),
        VK_W => Some(CommandId::CloseTab),
        VK_O if GetKeyState(VK_SHIFT) < 0 => Some(CommandId::OpenFile),
        _ => None,
    }
}

unsafe fn run_command(hwnd: HWND, state: &mut UiState, command: CommandId) {
    match command {
        CommandId::Find => find::show(hwnd, state, false),
        CommandId::Replace => find::show(hwnd, state, true),
        CommandId::CloseTab => typing::close_tab(hwnd, state),
        CommandId::OpenFile => typing::open(hwnd, state),
        _ => {}
    }
    refresh(hwnd);
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == find::message() {
        if let Some(state) = state_of(hwnd) {
            find::handle_message(hwnd, state);
        }
        return 0;
    }
    match msg {
        WM_SIZE => {
            if let Some(state) = state_of(hwnd) {
                layout(hwnd, state);
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_ID {
                if let Some(state) = state_of(hwnd).filter(|state| !state.shown.typing_now()) {
                    let synced = typing::sync(state);
                    let app = &mut *state.app;
                    if let Some(id) = app.active_tab_id() {
                        let _ = app.scan_step(id);
                    }
                    let tabs: Vec<_> = app.tabs().iter().map(|tab| tab.id).collect();
                    for id in tabs {
                        let _ = app.maybe_autosave(id);
                    }
                    refresh(hwnd);
                    if synced && !app.has_timed_work() {
                        KillTimer(hwnd, TIMER_ID);
                        state.ticking = false;
                    }
                }
            }
            0
        }
        WM_COMMAND => {
            if let Some(state) = state_of(hwnd) {
                if lparam as HWND == state.edit {
                    if (wparam >> 16) == EN_CHANGE {
                        state.shown.changed();
                        tick(hwnd);
                    }
                    return 0;
                }
                typing::sync(state);
                if palette::handle_command(hwnd, state, wparam, lparam) {
                    return 0;
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETFOCUS => {
            if let Some(state) = state_of(hwnd) {
                palette::focus(state);
            }
            0
        }
        WM_CLOSE => {
            if state_of(hwnd).is_none_or(|state| typing::keep_unsaved(hwnd, state, true)) {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_QUERYENDSESSION => {
            if let Some(state) = state_of(hwnd) {
                typing::keep_unsaved(hwnd, state, false);
            }
            1
        }
        WM_KEYDOWN => {
            if let Some(state) = state_of(hwnd) {
                if !typing::sync(state) {
                    error_box(
                        hwnd,
                        "The last change could not be applied. Copy your text somewhere safe.",
                    );
                    return 0;
                }
                if palette::handle_key(hwnd, state, wparam) {
                    return 0;
                }
            }
            let ctrl = GetKeyState(VK_CONTROL) < 0;
            let shift = GetKeyState(VK_SHIFT) < 0;
            if ctrl && wparam == VK_S as usize {
                if let Some(state) = state_of(hwnd) {
                    typing::save(hwnd, state, shift);
                    refresh(hwnd);
                }
                0
            } else if ctrl && wparam == VK_A as usize {
                if let Some(state) = state_of(hwnd) {
                    typing::select_all(state.edit);
                }
                0
            } else if ctrl && wparam == VK_N as usize {
                if let Some(state) = state_of(hwnd) {
                    (*state.app).new_tab();
                    refresh(hwnd);
                }
                0
            } else if ctrl && (wparam == VK_Z as usize || wparam == VK_Y as usize) {
                if let Some(state) = state_of(hwnd) {
                    let app = &mut *state.app;
                    if let Some(id) = app.active_tab_id() {
                        let result = if wparam == VK_Y as usize || shift {
                            app.redo(id)
                        } else {
                            app.undo(id)
                        };
                        if let Err(error) = result {
                            error_box(hwnd, &format!("Undo failed: {error}"));
                        }
                        refresh(hwnd);
                    }
                }
                0
            } else if ctrl && wparam == VK_TAB as usize {
                if let Some(state) = state_of(hwnd) {
                    (*state.app).cycle_tab();
                    refresh(hwnd);
                }
                0
            } else if ctrl && shift && wparam == VK_P as usize {
                if let Some(state) = state_of(hwnd) {
                    palette::show(hwnd, state, crate::palette::PaletteMode::Commands);
                }
                0
            } else if ctrl && shift && wparam == VK_T as usize {
                if let Some(state) = state_of(hwnd) {
                    palette::show(hwnd, state, crate::palette::PaletteMode::Tasks);
                }
                0
            } else if ctrl && wparam == VK_R as usize {
                if let Some(state) = state_of(hwnd) {
                    palette::show(hwnd, state, crate::palette::PaletteMode::Recent);
                }
                0
            } else if wparam == VK_F3 as usize {
                if let Some(state) = state_of(hwnd) {
                    find::next(hwnd, state);
                }
                0
            } else if let Some(command) = window_command(wparam).filter(|_| ctrl) {
                if let Some(state) = state_of(hwnd) {
                    run_command(hwnd, state, command);
                }
                0
            } else if ctrl && wparam == VK_O as usize {
                if let Some(state) = state_of(hwnd) {
                    palette::show(hwnd, state, crate::palette::PaletteMode::VaultNotes);
                }
                0
            } else if ctrl && wparam == VK_OEM_COMMA as usize {
                if let Some(state) = state_of(hwnd) {
                    show_settings(hwnd, state);
                }
                0
            } else if ctrl && shift && wparam == VK_B as usize {
                if let Some(state) = state_of(hwnd) {
                    show_board(hwnd, state);
                }
                0
            } else if ctrl && wparam == VK_G as usize {
                if let Some(state) = state_of(hwnd) {
                    show_graph(hwnd, state);
                }
                0
            } else if ctrl && wparam == VK_V as usize {
                if let Some(state) = state_of(hwnd) {
                    let app = &mut *state.app;
                    match crate::clipboard::read_clipboard_image() {
                        Ok(Some(image)) => match app.paste_image(&image) {
                            Ok(_) => refresh(hwnd),
                            Err(error) => {
                                error_box(hwnd, &format!("Image paste failed: {error}"));
                            }
                        },
                        Ok(None) => {}
                        Err(error) => {
                            error_box(hwnd, &format!("Clipboard image read failed: {error}"));
                        }
                    }
                }
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_SETTINGCHANGE => {
            let settings = state_of(hwnd).map(|state| state.settings.clone());
            if let Some(settings) = settings {
                apply_settings(hwnd, settings);
            }
            0
        }
        WM_ERASEBKGND => {
            if let Some(state) = state_of(hwnd) {
                let mut rect: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut rect);
                FillRect(wparam as HDC, &rect, state.brush);
            }
            1
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
            let Some(state) = state_of(hwnd) else {
                return 0;
            };
            let syntax = lparam as HWND == state.edit;
            let theme = Theme::by_name(if syntax {
                state.syntax_theme_name
            } else {
                state.theme_name
            });
            SetTextColor(wparam as HDC, colorref(theme.foreground()));
            SetBkColor(wparam as HDC, colorref(theme.background()));
            if syntax {
                state.edit_brush as LRESULT
            } else {
                state.brush as LRESULT
            }
        }
        single::WM_COPYDATA => {
            let Some((state, files)) = state_of(hwnd).zip(single::asked(lparam)) else {
                return 0;
            };
            typing::sync(state);
            let app = &mut *state.app;
            for file in files {
                // No message box: the other Notepad waits for the answer.
                if let Err(error) = app.open_file(&file) {
                    app.notify(format!("{} could not be opened: {error}", file.display()));
                }
            }
            refresh(hwnd);
            single::bring_forward(hwnd);
            1
        }
        WM_DROPFILES => {
            let drop = wparam as HDROP;
            let count = DragQueryFileW(drop, 0xFFFF_FFFF, std::ptr::null_mut(), 0);
            let mut files: Vec<PathBuf> = Vec::new();
            for i in 0..count {
                let len = DragQueryFileW(drop, i, std::ptr::null_mut(), 0);
                let mut buffer: Vec<u16> = vec![0; len as usize + 1];
                DragQueryFileW(drop, i, buffer.as_mut_ptr(), len + 1);
                let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
                let path = String::from_utf16_lossy(&buffer[..end]);
                files.push(PathBuf::from(path));
            }
            DragFinish(drop);
            if let Some(state) = state_of(hwnd) {
                typing::sync(state);
                let app = &mut *state.app;
                for file in files {
                    if let Err(error) = app.open_file(&file) {
                        error_box(hwnd, &format!("Open failed: {error}"));
                    }
                }
                refresh(hwnd);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if ptr != 0 {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let state = Box::from_raw(ptr as *mut UiState);
                KillTimer(hwnd, TIMER_ID);
                if !state.font.is_null() {
                    DeleteObject(state.font);
                }
                if !state.brush.is_null() {
                    DeleteObject(state.brush);
                }
                if !state.edit_brush.is_null() {
                    DeleteObject(state.edit_brush);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
