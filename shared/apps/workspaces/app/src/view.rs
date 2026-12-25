//! Live pictures of other windows, drawn by Windows itself: on the cards of
//! parked windows, and in a small window that stays on top.
#![allow(unsafe_code)]

use design_tokens::ui::win32::{self, canvas, wide, AppClass, Brushes, IconKind};
use std::ptr::null;
use windows_sys::Win32::Foundation::{HWND, RECT, SIZE};
use windows_sys::Win32::Graphics::{Dwm as dwm, Gdi as gdi};
use windows_sys::Win32::UI::WindowsAndMessaging as ui;
use workspaces_app::{left_alone, parked::pick, programs};
use workspaces_core::{WindowId, WindowsDesktop};

const CLASS: &str = "LyfeOS.Workspaces.View";
/// As wide as this at first, in parts of the screen.
const PART: i32 = 4;

/// One live picture. It goes when this is dropped.
struct Picture {
    of: u64,
    id: isize,
}

impl Picture {
    fn new(on: HWND, of: u64) -> Option<Self> {
        let mut id = 0;
        let made = unsafe { dwm::DwmRegisterThumbnail(on, of as HWND, &mut id) } >= 0;
        made.then_some(Self { of, id })
    }

    /// Its size now, or nothing when Windows keeps no picture of it.
    fn size(&self) -> Option<SIZE> {
        let mut size = SIZE::default();
        let known = unsafe { dwm::DwmQueryThumbnailSourceSize(self.id, &mut size) } >= 0;
        (known && size.cx > 0 && size.cy > 0).then_some(size)
    }

    /// Shows it as large as fits in the middle of `room`, or hides it.
    fn place(&self, room: RECT, size: Option<SIZE>) {
        let mut to = room;
        if let Some(size) = size {
            let (wide, tall) = (room.right - room.left, room.bottom - room.top);
            let width = wide.min(tall * size.cx / size.cy).max(1);
            let height = tall.min(width * size.cy / size.cx).max(1);
            to.left += (wide - width) / 2;
            to.top += (tall - height) / 2;
            to.right = to.left + width;
            to.bottom = to.top + height;
        }
        let how = dwm::DWM_THUMBNAIL_PROPERTIES {
            dwFlags: dwm::DWM_TNP_VISIBLE | dwm::DWM_TNP_RECTDESTINATION,
            rcDestination: to,
            fVisible: i32::from(size.is_some()),
            ..Default::default()
        };
        unsafe { dwm::DwmUpdateThumbnailProperties(self.id, &how) };
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe { dwm::DwmUnregisterThumbnail(self.id) };
    }
}

/// The live pictures in one window.
pub struct Pictures {
    on: HWND,
    all: Vec<Picture>,
}

impl Pictures {
    pub fn new(on: HWND) -> Self {
        let all = Vec::new();
        Self { on, all }
    }

    /// Shows these windows in these places, and no others. A minimised window
    /// can have a picture of only its title bar, less than `least` high.
    pub fn show(&mut self, places: &[(u64, RECT)], least: i32) {
        self.all
            .retain(|picture| places.iter().any(|(of, _)| *of == picture.of));
        for (of, room) in places {
            if !self.all.iter().any(|picture| picture.of == *of) {
                self.all.extend(Picture::new(self.on, *of));
            }
            if let Some(picture) = self.all.iter().find(|picture| picture.of == *of) {
                picture.place(*room, picture.size().filter(|size| size.cy >= least));
            }
        }
    }
}

struct State {
    picture: Picture,
    brushes: Brushes,
}

/// Keeps this window in view until it closes.
pub fn run(window: u64) -> Result<(), String> {
    let source = pick(&WindowsDesktop::new(), &left_alone(), WindowId(window))?;
    let _class = AppClass::register(CLASS, IconKind::Workspaces, Some(view_proc))?;
    let mut area = RECT::default();
    let (frame, title) = (source.frame, wide(&source.title));
    let how = ui::WS_EX_TOPMOST | ui::WS_EX_TOOLWINDOW | ui::WS_EX_NOACTIVATE;
    // Windows' own small title bar moves and closes it, and its edges size it.
    let style = ui::WS_POPUP | ui::WS_CAPTION | ui::WS_SYSMENU | ui::WS_THICKFRAME;
    let hwnd = unsafe {
        ui::SystemParametersInfoW(ui::SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0);
        let width = (area.right - area.left) / PART;
        let ratio = f64::from(frame.height().max(1)) / f64::from(frame.width().max(1));
        let height = (f64::from(width) * ratio) as i32;
        let gap = width / 30;
        let mut outer = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height.min((area.bottom - area.top) / 2),
        };
        ui::AdjustWindowRectEx(&mut outer, style, 0, how);
        let (width, height) = (outer.right - outer.left, outer.bottom - outer.top);
        let class = wide(CLASS);
        let left = area.right - width - gap;
        let none = std::ptr::null_mut();
        ui::CreateWindowExW(
            how,
            class.as_ptr(),
            title.as_ptr(),
            style,
            left,
            area.top + gap,
            width,
            height,
            none,
            none,
            none,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err("Windows could not make the window".into());
    }
    let picture = Picture::new(hwnd, window).ok_or("Windows has no picture of that window")?;
    let state = Box::new(State {
        picture,
        brushes: Brushes::new(),
    });
    canvas::blend_title_bar(hwnd, &state.brushes.theme());
    unsafe {
        ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, Box::into_raw(state) as isize);
        ui::SetTimer(hwnd, 1, 1000, None);
        ui::ShowWindow(hwnd, ui::SW_SHOWNOACTIVATE);
        fit(hwnd);
    }
    win32::message_loop()
}

unsafe fn state_of<'a>(hwnd: HWND) -> Option<&'a mut State> {
    (ui::GetWindowLongPtrW(hwnd, ui::GWLP_USERDATA) as *mut State).as_mut()
}

unsafe fn fit(hwnd: HWND) {
    let mut room = RECT::default();
    ui::GetClientRect(hwnd, &mut room);
    if let Some(state) = state_of(hwnd) {
        state.picture.place(room, state.picture.size());
    }
}

unsafe extern "system" fn view_proc(
    hwnd: HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let Some(state) = state_of(hwnd) else {
        return ui::DefWindowProcW(hwnd, message, wparam, lparam);
    };
    let source = state.picture.of as HWND;
    match message {
        ui::WM_MOUSEACTIVATE => return ui::MA_NOACTIVATE as isize,
        ui::WM_LBUTTONUP => {
            let _ = programs::bring_forward(source as i64);
        }
        ui::WM_SIZE => {
            fit(hwnd);
            gdi::InvalidateRect(hwnd, null(), 1);
        }
        ui::WM_TIMER => {
            if ui::IsWindow(source) == 0 {
                ui::DestroyWindow(hwnd);
                return 0;
            }
            // Never over a game, a video or slides.
            let hide = programs::screen_is_taken();
            if hide == (ui::IsWindowVisible(hwnd) != 0) {
                let how = if hide {
                    ui::SW_HIDE
                } else {
                    ui::SW_SHOWNOACTIVATE
                };
                ui::ShowWindow(hwnd, how);
            }
            fit(hwnd);
        }
        ui::WM_ERASEBKGND => {
            let mut room = RECT::default();
            ui::GetClientRect(hwnd, &mut room);
            gdi::FillRect(wparam as gdi::HDC, &room, state.brushes.background());
            return 1;
        }
        ui::WM_SETTINGCHANGE => {
            state.brushes.refresh();
            canvas::blend_title_bar(hwnd, &state.brushes.theme());
            gdi::InvalidateRect(hwnd, null(), 1);
        }
        ui::WM_NCDESTROY => {
            let state = ui::SetWindowLongPtrW(hwnd, ui::GWLP_USERDATA, 0) as *mut State;
            drop(Box::from_raw(state));
            ui::PostQuitMessage(0);
        }
        _ => return ui::DefWindowProcW(hwnd, message, wparam, lparam),
    }
    0
}
