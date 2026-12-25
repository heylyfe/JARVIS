#![allow(non_snake_case, non_camel_case_types, dead_code)]

use crate::editor::App;
use crate::theme::Theme;
use crate::vault::graph_view::{layout_graph, GraphLayout};
use std::ffi::c_void;

type Bool = i32;
type Handle = *mut c_void;
type HWND = Handle;
type HINSTANCE = Handle;
type HCURSOR = Handle;
type HBRUSH = Handle;
type HDC = Handle;
type HPEN = Handle;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type COLORREF = u32;

const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_PAINT: u32 = 0x000F;
const WM_KEYDOWN: u32 = 0x0100;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_NCDESTROY: u32 = 0x0081;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const GWLP_USERDATA: i32 = -21;
const SW_SHOW: i32 = 5;
const VK_ESCAPE: i32 = 0x1B;
const TRANSPARENT: i32 = 1;
const DT_CENTER: u32 = 0x0001;
const DT_WORDBREAK: u32 = 0x0010;
const DT_END_ELLIPSIS: u32 = 0x8000;
const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;

#[repr(C)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    fErase: Bool,
    rcPaint: RECT,
    fRestore: Bool,
    fIncUpdate: Bool,
    rgbReserved: [u8; 32],
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfnWndProc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: Handle,
    hCursor: HCURSOR,
    hbrBackground: HBRUSH,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
}

#[link(name = "kernel32")]
extern "system" {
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
    fn ShowWindow(hwnd: HWND, cmd: i32) -> Bool;
    fn UpdateWindow(hwnd: HWND) -> Bool;
    fn DestroyWindow(hwnd: HWND) -> Bool;
    fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> Bool;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    fn GetStockObject(index: i32) -> Handle;
    fn BeginPaint(hwnd: HWND, paint: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(hwnd: HWND, paint: *const PAINTSTRUCT) -> Bool;
    fn FillRect(dc: HDC, rect: *const RECT, brush: HBRUSH) -> i32;
    fn DrawTextW(dc: HDC, text: *const u16, count: i32, rect: *mut RECT, format: u32) -> i32;
    fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: Bool) -> Bool;
    fn SetForegroundWindow(hwnd: HWND) -> Bool;
    fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, kind: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateSolidBrush(color: COLORREF) -> HBRUSH;
    fn CreatePen(style: i32, width: i32, color: COLORREF) -> HPEN;
    fn SelectObject(dc: HDC, object: Handle) -> Handle;
    fn DeleteObject(object: Handle) -> Bool;
    fn MoveToEx(dc: HDC, x: i32, y: i32, point: *mut c_void) -> Bool;
    fn LineTo(dc: HDC, x: i32, y: i32) -> Bool;
    fn Ellipse(dc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> Bool;
    fn SetTextColor(dc: HDC, color: COLORREF) -> COLORREF;
    fn SetBkMode(dc: HDC, mode: i32) -> i32;
}

struct GraphState {
    app: *mut App,
    owner: HWND,
    layout: GraphLayout,
    theme_name: &'static str,
}

pub(super) unsafe fn show(
    owner: HWND,
    instance: HINSTANCE,
    app: *mut App,
    theme_name: &'static str,
) -> Result<(), String> {
    let graph = (*app)
        .vault
        .as_ref()
        .ok_or_else(|| "no vault is open".to_string())?
        .graph();
    let layout = layout_graph(&graph, 800.0, 600.0);
    let theme = Theme::by_name(theme_name);
    let background = CreateSolidBrush(super::colorref(theme.background()));
    let class_name = super::wide("LyfeOSNotepadGraphWindow");
    let mut class: WNDCLASSW = std::mem::zeroed();
    class.lpfnWndProc = Some(window_proc);
    class.hInstance = instance;
    class.hbrBackground = background;
    class.lpszClassName = class_name.as_ptr();
    class.hCursor = GetStockObject(32512);
    if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(format!("RegisterClassW failed: {}", GetLastError()));
    }
    let title = super::wide("Notepad — Vault graph (click a note to open)");
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        title.as_ptr(),
        WS_OVERLAPPEDWINDOW,
        0x8000_0000u32 as i32,
        0x8000_0000u32 as i32,
        800,
        600,
        owner,
        std::ptr::null_mut(),
        instance,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        return Err(format!("CreateWindowExW failed: {}", GetLastError()));
    }
    let state = Box::new(GraphState {
        app,
        owner,
        layout,
        theme_name,
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    resize(hwnd);
    ShowWindow(hwnd, SW_SHOW);
    UpdateWindow(hwnd);
    Ok(())
}

unsafe fn state_of(hwnd: HWND) -> Option<&'static mut GraphState> {
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
    if pointer == 0 {
        None
    } else {
        Some(&mut *(pointer as *mut GraphState))
    }
}

unsafe fn resize(hwnd: HWND) {
    let Some(state) = state_of(hwnd) else {
        return;
    };
    let mut rect: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rect);
    if let Some(vault) = (*state.app).vault.as_ref() {
        state.layout = layout_graph(
            &vault.graph(),
            (rect.right - rect.left).max(1) as f64,
            (rect.bottom - rect.top).max(1) as f64,
        );
    }
    InvalidateRect(hwnd, std::ptr::null(), 1);
}

unsafe fn paint(hwnd: HWND) {
    let Some(state) = state_of(hwnd) else {
        return;
    };
    let mut paint: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    if dc.is_null() {
        return;
    }
    let theme = Theme::by_name(state.theme_name);
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    let background = CreateSolidBrush(super::colorref(theme.background()));
    FillRect(dc, &client, background);
    DeleteObject(background);

    let edge_pen = CreatePen(0, 1, super::colorref(theme.muted()));
    let old_pen = SelectObject(dc, edge_pen);
    for edge in &state.layout.edges {
        let from = &state.layout.nodes[edge.from];
        let to = &state.layout.nodes[edge.to];
        MoveToEx(dc, from.x as i32, from.y as i32, std::ptr::null_mut());
        LineTo(dc, to.x as i32, to.y as i32);
    }
    SelectObject(dc, old_pen);
    DeleteObject(edge_pen);

    let node_pen = CreatePen(0, 2, super::colorref(theme.accent()));
    let node_brush = CreateSolidBrush(super::colorref(theme.color("surface")));
    let old_pen = SelectObject(dc, node_pen);
    let old_brush = SelectObject(dc, node_brush);
    SetTextColor(dc, super::colorref(theme.foreground()));
    SetBkMode(dc, TRANSPARENT);
    for node in &state.layout.nodes {
        let x = node.x as i32;
        let y = node.y as i32;
        let radius = node.radius as i32;
        Ellipse(dc, x - radius, y - radius, x + radius, y + radius);
        let title = super::wide(&node.title);
        let mut text_rect = RECT {
            left: x - radius - 40,
            top: y + radius + 4,
            right: x + radius + 40,
            bottom: y + radius + 34,
        };
        DrawTextW(
            dc,
            title.as_ptr(),
            -1,
            &mut text_rect,
            DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS,
        );
    }
    SelectObject(dc, old_pen);
    SelectObject(dc, old_brush);
    DeleteObject(node_pen);
    DeleteObject(node_brush);
    EndPaint(hwnd, &paint);
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SIZE => {
            resize(hwnd);
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = state_of(hwnd) {
                let x = (lparam & 0xFFFF) as u16 as i16 as f64;
                let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as f64;
                if let Some(index) = state.layout.hit_test(x, y) {
                    let rel_path = state.layout.nodes[index].rel_path.clone();
                    match (*state.app).open_vault_note(&rel_path) {
                        Ok(_) => {
                            super::refresh(state.owner);
                            SetForegroundWindow(state.owner);
                        }
                        Err(error) => {
                            let text = super::wide(&format!("Open failed: {error}"));
                            let caption = super::wide("Notepad");
                            MessageBoxW(hwnd, text.as_ptr(), caption.as_ptr(), 0x10);
                        }
                    }
                }
            }
            0
        }
        WM_KEYDOWN if wparam == VK_ESCAPE as usize => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => 0,
        WM_NCDESTROY => {
            let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if pointer != 0 {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(pointer as *mut GraphState));
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
