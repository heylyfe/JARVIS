//! Thin Windows overlay: a per-user, topmost, click-through layered window at
//! the top centre of the monitor the user is working on.
//!
//! - Never takes focus: `WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`,
//!   `MA_NOACTIVATE`, `SWP_NOACTIVATE`.
//! - Click-through: `WS_EX_TRANSPARENT` + `HTTRANSPARENT`, except while Echo's
//!   pill shows a button: then the window region is the painted pill and its
//!   buttons, so only those catch clicks, still without focus.
//! - No taskbar or Alt+Tab entry: `WS_EX_TOOLWINDOW`.
//! - Per-monitor DPI v2 on the overlay's thread only; no admin, no hooks,
//!   no injection, no registry writes.
//! - Solid pixels painted by [`crate::paint`]; no DWM blur or acrylic.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::{copy_nonoverlapping, null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateRectRgn, DeleteDC,
    DeleteObject, DrawTextW, GetDC, GetMonitorInfoW, MonitorFromWindow, ReleaseDC,
    ScreenToClient, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, AC_SRC_ALPHA, AC_SRC_OVER,
    ANTIALIASED_QUALITY, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_EDITCONTROL, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_DONTCARE, FW_NORMAL, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY, OUT_DEFAULT_PRECIS, RGN_OR, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(test)]
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetForegroundWindow, GetMessageExtraInfo, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    LoadCursorW, PeekMessageW, RegisterClassExW, SetCursor, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, GWL_EXSTYLE, HTCLIENT,
    HTTRANSPARENT, HWND_TOPMOST, IDC_HAND,
    MA_NOACTIVATE, MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WM_HOTKEY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_NCHITTEST,
    WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::paint::{
    echo_button, paint, paint_echo, paint_echo_outline, pill_hit_rects, pill_notice_text, pill_text,
    Canvas, Colors, EchoRenderer, PillRenderer, TextRun, ECHO_PILL_HEIGHT, ECHO_PILL_WIDTH,
    TOP_MARGIN,
};
use crate::{centered_x, dpi_scale, paint_send_card, ButtonPresses, EchoFrame, PillFrame, ECHO_INPUT};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

thread_local! {
    /// The buttons shown now and the press in progress.
    static CLICKS: RefCell<ButtonPresses> = RefCell::new(ButtonPresses::default());
    /// The clickable rectangles last applied to the main window.
    static HIT: RefCell<Vec<[i32; 4]>> = const { RefCell::new(Vec::new()) };
}

/// The button at this point, in the window's own pixels.
fn on_button(x: i32, y: i32) -> Option<usize> {
    CLICKS.with_borrow(|clicks| clicks.button_at(x, y))
}

fn point(lparam: LPARAM) -> (i32, i32) {
    (lparam as i16 as i32, (lparam >> 16) as i16 as i32)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_NCHITTEST => {
            // Click-through windows (the outline and buttonless pills) stay
            // transparent. The interactive pill takes clicks only inside its
            // visible region; this check repeats the region in case Windows
            // asks about a point outside it (for example over the tray).
            // SAFETY: reads the style and rect of the window being handled.
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
            if style & WS_EX_TRANSPARENT as isize != 0 {
                HTTRANSPARENT as LRESULT
            } else {
                let (x, y) = point(lparam);
                let mut window = RECT::default();
                let in_region = unsafe { GetWindowRect(hwnd, &mut window) } != 0
                    && HIT.with_borrow(|rects| {
                        let (x, y) = (x - window.left, y - window.top);
                        rects.iter().any(|[left, top, right, bottom]| {
                            (*left..*right).contains(&x) && (*top..*bottom).contains(&y)
                        })
                    });
                if in_region {
                    HTCLIENT as LRESULT
                } else {
                    HTTRANSPARENT as LRESULT
                }
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let (x, y) = point(lparam);
            // SAFETY: reads the mark of the message being handled.
            let own = unsafe { GetMessageExtraInfo() } == ECHO_INPUT;
            CLICKS.with_borrow_mut(|clicks| {
                if msg == WM_LBUTTONDOWN {
                    clicks.mouse_down(x, y, own);
                } else {
                    clicks.mouse_up(x, y, own);
                }
            });
            0
        }
        WM_SETCURSOR => {
            let mut cursor = POINT::default();
            // SAFETY: local out-param and our own window handle.
            let over_button = unsafe {
                GetCursorPos(&mut cursor) != 0
                    && ScreenToClient(hwnd, &mut cursor) != 0
                    && on_button(cursor.x, cursor.y).is_some()
            };
            if over_button {
                // SAFETY: a shared system cursor, never freed.
                unsafe { SetCursor(LoadCursorW(null_mut(), IDC_HAND)) };
                1
            } else {
                // SAFETY: forwarding the arguments Windows gave us.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        // SAFETY: forwarding the arguments Windows gave us.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Target {
    work_left: i32,
    work_right: i32,
    work_top: i32,
    work_bottom: i32,
    monitor_left: i32,
    monitor_top: i32,
    monitor_right: i32,
    monitor_bottom: i32,
    scale: f32,
}

/// The overlay window. Create and drive it from one thread with a message
/// loop (call [`Overlay::pump`] between frames).
pub struct Overlay {
    hwnd: HWND,
    outline_hwnd: HWND,
    colors: Colors,
    visible: bool,
    outline_visible: bool,
    last_target: Option<Target>,
    /// True while `WS_EX_TRANSPARENT` is cleared and the region catches clicks.
    interactive: bool,
    /// The region rectangle list last given to `SetWindowRgn`.
    hit_region: Vec<[i32; 4]>,
}

impl Overlay {
    pub fn new() -> io::Result<Self> {
        // SAFETY: plain Win32 calls with owned, NUL-terminated buffers that
        // outlive the calls; the class is registered once per process (a
        // second registration fails harmlessly and CreateWindow still works).
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let instance = GetModuleHandleW(null());
            let class = wide("LyfeOS.JarvisPill");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..zeroed()
            };
            RegisterClassExW(&wc);
            let hwnd = create_window(instance, &class, &wide("JARVIS"))?;
            Ok(Self {
                hwnd,
                outline_hwnd: null_mut(),
                colors: Colors::from_tokens(),
                visible: false,
                outline_visible: false,
                last_target: None,
                interactive: false,
                hit_region: Vec::new(),
            })
        }
    }

    /// Dispatch pending window messages without blocking. `WM_HOTKEY` stays in
    /// the queue: JARVIS's talk key is read by its own code on this thread.
    pub fn pump(&self) {
        // SAFETY: standard non-blocking message loop on this thread.
        unsafe {
            let mut msg: MSG = zeroed();
            for (first, last) in [(0, WM_HOTKEY - 1), (WM_HOTKEY + 1, u32::MAX)] {
                while PeekMessageW(&mut msg, null_mut(), first, last, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }

    fn pump_echo(&mut self) -> io::Result<bool> {
        Overlay::pump(self);
        let target = self.target();
        let changed = self.last_target != Some(target);
        self.last_target = Some(target);
        Ok(changed)
    }

    fn target(&self) -> Target {
        // SAFETY: out-params are locals sized as the API requires.
        unsafe {
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
                eprintln!(
                    "jarvis-pill: could not read the monitor work area ({}); using the primary screen",
                    io::Error::last_os_error()
                );
                let width = GetSystemMetrics(SM_CXSCREEN).max(0);
                let height = GetSystemMetrics(SM_CYSCREEN).max(0);
                info.rcMonitor = RECT { left: 0, top: 0, right: width, bottom: height };
                info.rcWork = RECT { left: 0, top: 0, right: width, bottom: height };
            }
            let (mut dx, mut dy) = (96u32, 96u32);
            if monitor.is_null() || GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0 {
                dx = 96;
            }
            Target {
                work_left: info.rcWork.left,
                work_right: info.rcWork.right,
                work_top: info.rcWork.top,
                work_bottom: info.rcWork.bottom,
                monitor_left: info.rcMonitor.left,
                monitor_top: info.rcMonitor.top,
                monitor_right: info.rcMonitor.right,
                monitor_bottom: info.rcMonitor.bottom,
                scale: dpi_scale(dx),
            }
        }
    }

    fn ensure_outline_window(&mut self) -> io::Result<HWND> {
        if self.outline_hwnd.is_null() {
            // SAFETY: the class was registered by `new` on this thread.
            unsafe {
                self.outline_hwnd = create_window(
                    GetModuleHandleW(null()),
                    &wide("LyfeOS.JarvisPill"),
                    &wide("Echo acting outline"),
                )?;
            }
        }
        Ok(self.outline_hwnd)
    }

    /// Turns the whole window click-through, or lets its region catch clicks.
    fn set_click_through(&mut self, through: bool) {
        if self.interactive == !through {
            return;
        }
        // SAFETY: our own window handle.
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let through_bit = WS_EX_TRANSPARENT as isize;
            let style = if through {
                style | through_bit
            } else {
                style & !through_bit
            };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style);
            // Apply the new extended style at once, so a visible Echo pill
            // picks up a button appearing or leaving without waiting for the
            // next move or resize.
            SetWindowPos(
                self.hwnd,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
        self.interactive = !through;
    }

    /// Lets the mouse reach the buttons and the painted pill only. Every
    /// transparent pixel stays click-through, and empty buttons keep the
    /// whole window click-through. A new button identity or no clickable
    /// rectangle cancels a press that is under way.
    fn set_interaction(&mut self, buttons: &[[i32; 4]], keys: &[String], hit: &[[i32; 4]]) {
        let active = !buttons.is_empty() && !hit.is_empty();
        let want: &[[i32; 4]] = if active { hit } else { &[] };
        CLICKS.with_borrow_mut(|clicks| {
            if active {
                clicks.set_buttons(buttons, keys);
            } else {
                clicks.clear();
            }
        });
        if self.hit_region.as_slice() == want && self.interactive == !want.is_empty() {
            return;
        }
        if want.is_empty() {
            self.clear_region();
            return;
        }
        // SAFETY: plain GDI calls on this thread with local handles. The
        // guard deletes the region if any step before SetWindowRgn fails.
        let Some(region) = (unsafe { build_region(want) }) else {
            eprintln!(
                "jarvis-pill: could not build the clickable region; the pill stays click-through"
            );
            self.clear_region();
            return;
        };
        let raw = region.into_raw();
        // SAFETY: our own window and a region handed to Windows only on
        // success; on failure we still own it and delete it below.
        let set = unsafe { SetWindowRgn(self.hwnd, raw, 1) };
        if set == 0 {
            let error = io::Error::last_os_error();
            // SAFETY: SetWindowRgn failed, so the region is still ours.
            unsafe { DeleteObject(raw) };
            eprintln!(
                "jarvis-pill: could not set the clickable region ({error}); the pill stays click-through"
            );
            self.clear_region();
            return;
        }
        self.set_click_through(false);
        self.hit_region = want.to_vec();
        HIT.replace(want.to_vec());
    }

    /// Goes back to a click-through window with no region and no press.
    fn clear_region(&mut self) {
        CLICKS.with_borrow_mut(|clicks| clicks.clear());
        self.set_click_through(true);
        // SAFETY: our own window; a null region removes the old shape, which
        // Windows then deletes.
        unsafe { SetWindowRgn(self.hwnd, null_mut(), 1) };
        self.hit_region.clear();
        HIT.replace(Vec::new());
    }

    fn hide_all(&mut self) {
        self.set_interaction(&[], &[], &[]);
        hide_window(self.hwnd, &mut self.visible);
        hide_window(self.outline_hwnd, &mut self.outline_visible);
    }
}

/// Owns one GDI region handle until Windows takes it. Drop deletes it, so
/// every early return releases the handle exactly once.
struct Region(*mut c_void);

impl Region {
    fn handle(&self) -> *mut c_void {
        self.0
    }

    /// Gives the handle to Windows without deleting it in Drop.
    fn into_raw(self) -> *mut c_void {
        let handle = self.0;
        std::mem::forget(self);
        handle
    }
}

impl Drop for Region {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: this guard still owns the region handle.
            unsafe { DeleteObject(self.0) };
        }
    }
}

/// A GDI region covering `rects`, relative to the window. Returns `None` when
/// GDI cannot make it; partial handles are released by the guards.
unsafe fn build_region(rects: &[[i32; 4]]) -> Option<Region> {
    // SAFETY: plain GDI calls with local handles; `Region` deletes them on
    // every return path. On success the caller owns the returned region.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return None;
        }
        let region = Region(region);
        for &[left, top, right, bottom] in rects {
            if left >= right || top >= bottom {
                continue;
            }
            let piece = CreateRectRgn(left, top, right, bottom);
            if piece.is_null() {
                return None;
            }
            let piece = Region(piece);
            if CombineRgn(region.handle(), region.handle(), piece.handle(), RGN_OR) == 0 {
                return None;
            }
        }
        Some(region)
    }
}

fn create_window(instance: *mut c_void, class: &[u16], title: &[u16]) -> io::Result<HWND> {
    // SAFETY: all strings are NUL-terminated and outlive the call.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    if hwnd.is_null() {
        Err(io::Error::last_os_error())
    } else {
        // The pill stays out of the pictures an AI model looks at. Windows
        // older than 10 version 2004 refuses this, and the pill is then in them.
        // SAFETY: our own window handle.
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) };
        Ok(hwnd)
    }
}

fn show_window(hwnd: HWND, visible: &mut bool) {
    if hwnd.is_null() || *visible {
        return;
    }
    // SAFETY: our own window handle, shown without activation.
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
    *visible = true;
}

fn hide_window(hwnd: HWND, visible: &mut bool) {
    if hwnd.is_null() || !*visible {
        return;
    }
    // SAFETY: our own window handle.
    unsafe { ShowWindow(hwnd, SW_HIDE) };
    *visible = false;
}

fn update_layered(
    hwnd: HWND,
    canvas: &Canvas,
    x: i32,
    y: i32,
    texts: Option<(&[TextRun], f32, f32)>,
) -> io::Result<()> {
    let (w, h) = (canvas.width as i32, canvas.height as i32);
    if w <= 0 || h <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layered canvas is empty",
        ));
    }
    // SAFETY: the DIB is w*h*4 bytes, exactly the canvas length; every GDI
    // object made here is released before returning.
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("GetDC failed: {}", io::Error::last_os_error()),
            ));
        }
        let mem = CreateCompatibleDC(screen);
        if mem.is_null() {
            let error = io::Error::last_os_error();
            ReleaseDC(null_mut(), screen);
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("CreateCompatibleDC failed: {error}"),
            ));
        }
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut bits: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let result = (|| -> io::Result<()> {
            if bitmap.is_null() || bits.is_null() {
                return Err(io::Error::last_os_error());
            }
            copy_nonoverlapping(canvas.pixels.as_ptr(), bits as *mut u8, canvas.pixels.len());
            let old = SelectObject(mem, bitmap);
            let draw_result = match texts {
                Some((texts, scale, opacity)) => texts
                    .iter()
                    .try_for_each(|run| draw_text(mem, run, scale, false).map(drop))
                    .map(|()| finish_echo_pixels(bits as *mut u8, canvas, opacity)),
                None => Ok(()),
            };
            let update_result = if draw_result.is_ok() {
                let pos = POINT { x, y };
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                if UpdateLayeredWindow(hwnd, screen, &pos, &size, mem, &src, 0, &blend, ULW_ALPHA)
                    == 0
                {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            } else {
                Ok(())
            };
            SelectObject(mem, old);
            DeleteObject(bitmap);
            draw_result?;
            update_result
        })();
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
        result
    }
}

fn finish_echo_pixels(bits: *mut u8, canvas: &Canvas, opacity: f32) {
    let opacity = opacity.clamp(0.0, 1.0);
    unsafe {
        let pixels = std::slice::from_raw_parts_mut(bits, canvas.pixels.len());
        for (pixel, source) in pixels
            .chunks_exact_mut(4)
            .zip(canvas.pixels.chunks_exact(4))
        {
            if source[3] == 0 {
                pixel.fill(0);
                continue;
            }
            pixel[3] = source[3];
            for channel in pixel {
                *channel = (*channel as f32 * opacity).round() as u8;
            }
        }
    }
}

fn echo_texts(frame: &EchoFrame, scale: f32, colors: &Colors, canvas: &Canvas) -> Vec<TextRun> {
    let pill_width = ECHO_PILL_WIDTH * scale;
    let left = (canvas.width as f32 - pill_width) / 2.0;
    let top = TOP_MARGIN * scale;
    let text_left = (left + 40.0 * scale) as i32;
    let button = echo_button(scale);
    let text_right = match frame.state.button() {
        Some(_) => button[0] - (8.0 * scale) as i32,
        None => (left + pill_width - 12.0 * scale) as i32,
    };
    let run = |text: &str, rect, height, color| TextRun {
        text: text.to_string(),
        rect,
        height,
        color,
        center: true,
    };
    let row = |from: f32, to: f32| {
        [
            text_left,
            (top + from * scale) as i32,
            text_right,
            (top + to * scale) as i32,
        ]
    };
    let label_bottom = match frame.detail {
        Some(_) => 31.0,
        None => ECHO_PILL_HEIGHT - 3.0,
    };
    let mut texts = vec![run(frame.label, row(3.0, label_bottom), 14.0, colors.glyph)];
    if let Some(words) = frame.state.button() {
        texts.push(run(words, button, 14.0, colors.surface));
    }
    if let Some(detail) = frame.detail {
        let rect = row(31.0, ECHO_PILL_HEIGHT - 3.0);
        texts.push(run(detail, rect, 11.0, colors.glyph));
    }
    texts
}

/// Draws the words, or only tells how high they get.
///
/// # Safety
/// `mem` is a device context of this thread.
unsafe fn draw_text(mem: *mut c_void, run: &TextRun, scale: f32, measure: bool) -> io::Result<i32> {
    let face = wide("Segoe UI");
    let font = CreateFontW(
        -((run.height * scale).round() as i32),
        0,
        0,
        0,
        FW_NORMAL as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        ANTIALIASED_QUALITY as u32,
        (DEFAULT_PITCH | FF_DONTCARE) as u32,
        face.as_ptr(),
    );
    if font.is_null() {
        return Err(io::Error::last_os_error());
    }
    let old = SelectObject(mem, font);
    let units = wide(&run.text);
    SetBkMode(mem, TRANSPARENT as i32);
    let color = run.color;
    SetTextColor(
        mem,
        u32::from(color.r) | (u32::from(color.g) << 8) | (u32::from(color.b) << 16),
    );
    let [left, top, right, bottom] = run.rect;
    let mut rect = RECT {
        left,
        top,
        right,
        bottom,
    };
    let style = match run.center {
        true => DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        // DT_EDITCONTROL breaks a word that is wider than the line.
        false => DT_LEFT | DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX,
    };
    let style = if measure { style | DT_CALCRECT } else { style };
    let written = DrawTextW(
        mem,
        units.as_ptr(),
        units.len() as i32 - 1,
        &mut rect,
        style,
    );
    SelectObject(mem, old);
    DeleteObject(font);
    if written == 0 && !run.text.is_empty() {
        Err(io::Error::other("DrawTextW failed"))
    } else {
        Ok(rect.bottom - rect.top)
    }
}

/// How high `text` gets in lines of this width.
fn text_height(text: &str, height: f32, width: i32, scale: f32, colors: &Colors) -> i32 {
    let run = TextRun {
        text: text.to_string(),
        rect: [0, 0, width, 0],
        height,
        color: colors.glyph,
        center: false,
    };
    // SAFETY: a screen context of this thread, released before returning.
    let measured = unsafe {
        let screen = GetDC(null_mut());
        let measured = draw_text(screen, &run, scale, true);
        ReleaseDC(null_mut(), screen);
        measured
    };
    // Without a measure it must not look as if there were no text.
    measured.unwrap_or((height * scale * 1.4).ceil() as i32)
}

impl PillRenderer for Overlay {
    type Error = io::Error;

    fn show(&mut self, frame: &PillFrame) -> io::Result<()> {
        self.set_interaction(&[], &[], &[]);
        let target = self.target();
        self.last_target = Some(target);
        let mut runs = Vec::new();
        if let Some(name) = pill_text(frame, target.scale, &self.colors) {
            runs.push(name);
        }
        if let Some(notice) = pill_notice_text(frame, target.scale, &self.colors) {
            runs.push(notice);
        }
        let mut opaque = frame.clone();
        if !runs.is_empty() {
            opaque.shape.opacity = 1.0;
        }
        let canvas = paint(&opaque, target.scale, &self.colors);
        let w = canvas.width as i32;
        let x = centered_x(target.work_left, target.work_right, w);
        let texts = (!runs.is_empty()).then(|| (runs.as_slice(), target.scale, frame.shape.opacity));
        update_layered(self.hwnd, &canvas, x, target.work_top, texts)?;
        show_window(self.hwnd, &mut self.visible);
        Ok(())
    }

    fn hide(&mut self) -> io::Result<()> {
        self.hide_all();
        Ok(())
    }
}

impl EchoRenderer for Overlay {
    type Error = io::Error;

    fn show(&mut self, frame: &EchoFrame) -> io::Result<()> {
        let target = self.target();
        self.last_target = Some(target);
        if frame.show_pill && frame.opacity > 0.0 {
            let (canvas, texts, buttons) = match &frame.card {
                Some(card) => {
                    let room = (target.work_bottom - target.work_top).max(1) as u32;
                    let layout =
                        card.layout(target.scale, room, &self.colors, |text, height, width| {
                            text_height(text, height, width, target.scale, &self.colors)
                        });
                    let canvas = paint_send_card(&layout, target.scale, &self.colors);
                    (canvas, layout.texts, layout.buttons.to_vec())
                }
                None => {
                    let opaque = EchoFrame {
                        opacity: 1.0,
                        ..frame.clone()
                    };
                    let canvas = paint_echo(&opaque, target.scale, &self.colors);
                    let texts = echo_texts(frame, target.scale, &self.colors, &canvas);
                    let button = frame.state.button().map(|_| echo_button(target.scale));
                    (canvas, texts, button.into_iter().collect())
                }
            };
            let hit = pill_hit_rects(frame.show_pill, &canvas, &buttons, frame.opacity);
            let w = canvas.width as i32;
            let x = centered_x(target.work_left, target.work_right, w);
            update_layered(
                self.hwnd,
                &canvas,
                x,
                target.work_top,
                Some((&texts, target.scale, frame.opacity)),
            )?;
            self.set_interaction(&buttons, &frame.button_keys(), &hit);
            show_window(self.hwnd, &mut self.visible);
        } else {
            self.set_interaction(&[], &[], &[]);
            hide_window(self.hwnd, &mut self.visible);
        }
        if frame.outline.is_some_and(|outline| outline.opacity > 0.0) {
            let hwnd = self.ensure_outline_window()?;
            let width = target.monitor_right - target.monitor_left;
            let height = target.monitor_bottom - target.monitor_top;
            let canvas = paint_echo_outline(
                frame,
                width.max(0) as u32,
                height.max(0) as u32,
                &self.colors,
            );
            update_layered(hwnd, &canvas, target.monitor_left, target.monitor_top, None)?;
            show_window(hwnd, &mut self.outline_visible);
        } else {
            hide_window(self.outline_hwnd, &mut self.outline_visible);
        }
        Ok(())
    }

    fn hide(&mut self) -> io::Result<()> {
        self.hide_all();
        Ok(())
    }

    fn pump(&mut self) -> io::Result<bool> {
        self.pump_echo()
    }

    fn pressed(&mut self) -> Option<usize> {
        CLICKS.with_borrow_mut(|clicks| clicks.take_pressed())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        CLICKS.with_borrow_mut(|clicks| clicks.clear());
        HIT.replace(Vec::new());
        // SAFETY: our own window handles, destroyed once. Windows destroys
        // each window's region with the window.
        unsafe {
            if !self.outline_hwnd.is_null() {
                DestroyWindow(self.outline_hwnd);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

    #[test]
    fn pump_leaves_the_talk_key_for_its_owner() {
        let overlay = Overlay::new().expect("a hidden overlay window");
        // SAFETY: posts to and reads from this test's own thread.
        unsafe {
            assert_ne!(PostMessageW(null_mut(), WM_HOTKEY, 7, 0), 0);
            assert_ne!(PostMessageW(overlay.hwnd, WM_APP, 0, 0), 0);
            overlay.pump();
            let mut msg: MSG = zeroed();
            assert_eq!(
                PeekMessageW(&mut msg, null_mut(), WM_APP, WM_APP, PM_REMOVE),
                0,
                "the window's own messages are handled"
            );
            assert_ne!(
                PeekMessageW(&mut msg, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE),
                0,
                "the talk key's message was thrown away"
            );
            assert_eq!(msg.wParam, 7);
        }
    }

    #[test]
    fn region_guards_release_their_gdi_objects() {
        // GDI handles are process-wide; measure after dropping whole batches
        // so a window message or font from another test does not matter.
        // SAFETY: reads the GDI object count of this process only.
        let before = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        for _ in 0..100 {
            // SAFETY: plain GDI calls in a test process.
            let region = unsafe { build_region(&[[0, 0, 10, 10], [10, 10, 20, 20]]) }
                .expect("region");
            assert!(!region.handle().is_null());
            drop(region);
        }
        // SAFETY: reads the GDI object count of this process only.
        let after = unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        if before > 0 {
            assert!(
                after <= before + 4,
                "GDI objects grew from {before} to {after} after dropping 100 regions"
            );
        }
    }
}
